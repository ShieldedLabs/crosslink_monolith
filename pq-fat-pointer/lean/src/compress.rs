//! Advice for the checked single-block BLAKE3 computation in guest/compress.py.
//! The guest range checks each lookup and reconstructs the words from its results.

use crate::Hints;

static POWERS: [u64; 65536] = {
    let mut table = [1; 65536];
    let mut i = 1;
    while i < 65536 {
        let x = table[i - 1];
        table[i] = (x << 1) ^ (0x1b * (x >> 63));
        i += 1;
    }
    table
};

#[inline]
fn power(x: u32) -> u64 {
    POWERS[x as usize]
}

pub fn u32check(h: &mut Hints, x: u32) {
    h.push("b3", [power(x & 0xffff), power(x >> 16)]);
}

pub fn check_word(h: &mut Hints, x: u32) {
    if crate::packed::active() {
        h.push("bytes", x.to_le_bytes().map(|b| power(b.into())));
        return;
    }
    h.push("small", (0..32).map(|i| u64::from((x >> i) & 1)));
}

fn add<const SMALL: bool>(h: &mut Hints, a: u32, b: u32, c: u32) -> u32 {
    let sum = u64::from(a) + u64::from(b) + u64::from(c);
    let low = sum as u32;
    if SMALL {
        check_word(h, low);
        h.push("carry", [power((sum >> 32) as u32)]);
        return low;
    }
    h.push(
        "b3",
        [
            power(low & 0xffff),
            power(low >> 16),
            power((sum >> 32) as u32),
        ],
    );
    low
}

fn rotate<const SMALL: bool>(h: &mut Hints, x: u32, r: u32) -> u32 {
    if SMALL && crate::packed::active() {
        check_word(h, x.rotate_right(r));
    } else if SMALL {
        check_word(h, x);
    } else if r == 16 {
        u32check(h, x);
    } else {
        h.push(
            "b3",
            [
                power(x & ((1 << r) - 1)),
                power((x >> r) & 0xffff),
                power(x >> (r + 16)),
            ],
        );
    }
    x.rotate_right(r)
}

/// The caller supplies the already-padded block, as in the guest.
pub fn b3<const SMALL: bool>(
    h: &mut Hints,
    key: [u32; 8],
    mut block: [u32; 16],
    counter: u64,
    n: u32,
    flags: u32,
) -> [u32; 8] {
    let mut s = [
        key[0],
        key[1],
        key[2],
        key[3],
        key[4],
        key[5],
        key[6],
        key[7],
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        counter as u32,
        (counter >> 32) as u32,
        n,
        flags,
    ];
    for i in 0..16 {
        let check = if SMALL { check_word } else { u32check };
        check(h, s[i]);
        check(h, block[i]);
    }
    for _ in 0..7 {
        for pass in 0..2 {
            for a in 0..4 {
                let b = 4 + (a + pass) % 4;
                let c = 8 + (a + pass * 2) % 4;
                let d = 12 + (a + pass * 3) % 4;
                let i = pass * 8 + a * 2;
                s[a] = add::<SMALL>(h, s[a], s[b], block[i]);
                s[d] = rotate::<SMALL>(h, s[d] ^ s[a], 16);
                s[c] = add::<SMALL>(h, s[c], s[d], 0);
                s[b] = rotate::<SMALL>(h, s[b] ^ s[c], 12);
                s[a] = add::<SMALL>(h, s[a], s[b], block[i + 1]);
                s[d] = rotate::<SMALL>(h, s[d] ^ s[a], 8);
                s[c] = add::<SMALL>(h, s[c], s[d], 0);
                s[b] = rotate::<SMALL>(h, s[b] ^ s[c], 7);
            }
        }
        block = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8].map(|i| block[i]);
    }
    core::array::from_fn(|i| s[i] ^ s[i + 8])
}

#[cfg(test)]
mod tests {
    use super::*;
    use isa::Program;
    use lean_vm_core::cpu::execute;
    use primitives::field::F192;
    use std::fmt::Write;
    use zkdsl_compiler::{compile, parse};

    /// A separate guest pins all eight output words against blake3's XOF.
    /// Exercise full and partial blocks, both counter limbs and high input bits.
    #[test]
    fn guest_matches_keyed_blake3() {
        let mut source = String::from(include_str!("../guest/compress.py"));
        source.push_str("\n\ndef main():\n    tabs = b3_tables()\n");
        let key = core::array::from_fn(|i| u32::MAX - 0x3456789 * i as u32);
        let key_bytes = key.map(u32::to_le_bytes);
        let key_ref = key_bytes.as_flattened().try_into().unwrap();
        writeln!(source, "    key = {key:?}").unwrap();
        let mut h = Hints::default();
        for (size, counter) in [(16, 0), (32, 1), (48, 1 << 49), (64, (1u64 << 58) - 2)] {
            let block = core::array::from_fn(|i| {
                if i * 4 < size {
                    0xfedc_ba98u32.wrapping_mul(i as u32 + 1)
                } else {
                    0
                }
            });
            let mut expected = [0; 32];
            let mut reader = blake3::Hasher::new_keyed(key_ref)
                .update(&block.map(u32::to_le_bytes).as_flattened()[..size])
                .finalize_xof();
            reader.set_position(counter * 64);
            reader.fill(&mut expected);
            let digest = b3::<false>(&mut h, key, block, counter, size as u32, 27);
            assert_eq!(digest.map(u32::to_le_bytes).as_flattened(), &expected);
            writeln!(source, "    block = {block:?}").unwrap();
            writeln!(
                source,
                "    out = b3(tabs, key, block, {}, {}, {size}, 27, 0)",
                counter as u32,
                counter >> 32
            )
            .unwrap();
            for (i, word) in digest.into_iter().enumerate() {
                writeln!(source, "    assert out[{i}] == {word}").unwrap();
            }
        }
        source.push_str("    return\n");
        let program = Program::from(compile(&parse(&source).unwrap()));
        let public = [F192::ZERO; 2];
        let run = execute(&program, &h.streams, public).unwrap();
        assert!(run.unconstrained_reads.is_empty());

        // Change a valid carry to another in-range carry. The sum must reject it.
        let (_, words) = h.streams.iter_mut().find(|(name, _)| name == "b3").unwrap();
        let carry = &mut words.iter_mut().find(|w| w.len() == 3).unwrap()[2];
        *carry = if *carry == F192::ONE {
            F192::new(2, 0, 0)
        } else {
            F192::ONE
        };
        assert!(execute(&program, &h.streams, public).is_err());
    }
}
