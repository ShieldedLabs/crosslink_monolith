//! WOTS-MT advice. The guest reconstructs all four ranks and checks each
//! thermometer digit before using it to control the 89 chain steps.
use crate::calls::SignatureTrace;

const BINOMIAL: [[u64; 24]; 64] = {
    let mut c = [[0; 24]; 64];
    c[0][0] = 1;
    let mut n = 1;
    while n < 64 {
        c[n][0] = 1;
        let mut k = 1;
        while k < 24 {
            c[n][k] = c[n - 1][k - 1] + c[n - 1][k];
            k += 1;
        }
        n += 1;
    }
    c
};

fn place(out: &mut [u8; 64], mut available: usize, digit: u8, mut k: usize, mut rank: u64) {
    let mut j = 64;
    while k > 0 && j > 0 {
        j -= 1;
        if out[j] == 4 {
            available -= 1;
            let term = BINOMIAL[available][k];
            if term <= rank {
                rank -= term;
                out[j] = digit;
                k -= 1;
            }
        }
    }
    debug_assert_eq!((rank, k), (0, 0));
}

pub fn digits(digest: u128) -> [u8; 64] {
    let mut out = [4; 64];
    place(&mut out, 64, 0, 23, (digest & ((1 << 57) - 1)) as u64);
    place(
        &mut out,
        41,
        1,
        14,
        ((digest >> 57) & ((1 << 35) - 1)) as u64,
    );
    place(
        &mut out,
        27,
        2,
        12,
        ((digest >> 92) & ((1 << 24) - 1)) as u64,
    );
    place(&mut out, 15, 3, 9, (digest >> 116) as u64);
    out
}

pub fn wots(
    h: &mut impl SignatureTrace,
    key: [u32; 8],
    node: [u32; 4],
    base: u64,
    pk_base: u64,
    sig: &[u8],
) -> [u32; 4] {
    let digest = node
        .into_iter()
        .rev()
        .fold(0u128, |n, w| (n << 32) | u128::from(w));
    let ds = digits(digest);
    if let Some(h) = h.advice() {
        if h.keccak || crate::batch::active() {
            let mut digits = Vec::with_capacity(18);
            for (start, width) in [(0, 57usize), (57, 7), (64, 28), (92, 24), (116, 12)] {
                let rank = (digest >> start) & ((1u128 << width) - 1);
                for j in 0..width.div_ceil(8) {
                    digits.push(crate::cells::count(((rank >> (8 * j)) & 255u128) as usize));
                }
            }
            h.cells("ranks", digits);
        } else {
            h.push("wbits", (0..128).map(|i| ((digest >> i) & 1) as u64));
        }
        if h.keccak || crate::batch::active() {
            h.cells(
                "kdigits",
                ds.map(|d| crate::cells::count(d as usize)).to_vec(),
            );
        } else {
            h.push(
                "wdigits",
                ds.into_iter()
                    .flat_map(|d| (0..4).map(move |i| u64::from(i < d))),
            );
        }
    }
    let mut nodes = [[0u32; 4]; 64];
    for (c, d) in ds.into_iter().enumerate() {
        let mut x: [u32; 4] = core::array::from_fn(|j| {
            u32::from_le_bytes(sig[16 * c + 4 * j..][..4].try_into().unwrap())
        });
        if let Some(h) = h.advice()
            && !crate::batch::active()
        {
            h.push("wsig", x.map(u64::from));
        }
        for step in 4 - u64::from(d)..4 {
            let mut block = [0; 16];
            block[..4].copy_from_slice(&x);
            let counter = base | ((c as u64) << 2) | step;
            x.copy_from_slice(&h.hash_block(key, block, counter, 16)[..4]);
        }
        nodes[c] = x;
    }

    for (level, groups) in [16, 4, 1].into_iter().enumerate() {
        for group in 0..groups {
            let block = core::array::from_fn(|i| nodes[4 * group + i / 4][i % 4]);
            let counter = pk_base | ((level as u64) << 4) | group as u64;
            nodes[group].copy_from_slice(&h.hash_block(key, block, counter, 64)[..4]);
        }
    }
    nodes[0]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Hints;

    #[test]
    fn verify_first_layer_in_vm() {
        use lean_vm_core::cpu::execute;
        use primitives::field::F192;

        // Layer 0 of blincs/tests/reference_vector.rs. The input digest,
        // addresses and expected public key come from the reference trace.
        let sig = include_bytes!("../../blincs/tests/vote.sig");
        let key = core::array::from_fn(|i| {
            u32::from_le_bytes(core::array::from_fn(|j| 0xa0 + (4 * i + j) as u8))
        });
        let node = [3229446798, 82372969, 680966133, 580842130];
        let base = 809532928 | (37752517u64 << 32);
        let pk_base = 1276125056 | (41943985u64 << 32);
        let mut h = Hints {
            direct: true,
            ..Hints::default()
        };
        let expected = [665242355, 3575277858, 1746028641, 4276652195];
        assert_eq!(
            wots(&mut h, key, node, base, pk_base, &sig[3104..4128]),
            expected
        );
        let source = format!(
            r"from snark_lib import *
{}
{}

def main():
    tabs = b3_tables()
    key = {key:?}
    node = {node:?}
    out = wots(tabs, key, node, {}, {}, {}, {})
    expected = {expected:?}
    for i in unroll(0, 4):
        assert out[i] == expected[i]
    return
",
            include_str!("../guest/compress.py"),
            include_str!("../guest/wots.py")
                .replace("query(", "b3(")
                .replace(", 27)", ", 27, 0)"),
            base as u32,
            base >> 32,
            pk_base as u32,
            pk_base >> 32
        );
        let program = isa::Program::from(zkdsl_compiler::compile(
            &zkdsl_compiler::parse(&source).unwrap(),
        ));
        let run = |h: &Hints| execute(&program, &h.streams, [F192::ZERO; 2]);
        assert!(run(&h).unwrap().unconstrained_reads.is_empty());

        // Exchanging two thermometer codes preserves every digit count but
        // changes the combinadic rank. The guest must reject the witness.
        let codes = &mut h
            .streams
            .iter_mut()
            .find(|(k, _)| k == "wdigits")
            .unwrap()
            .1[0];
        let other = codes
            .as_chunks::<4>()
            .0
            .iter()
            .position(|chunk| chunk != &codes[..4])
            .unwrap();
        for j in 0..4 {
            codes.swap(j, 4 * other + j);
        }
        assert!(run(&h).is_err());
    }

    #[test]
    fn unranking_round_trips_at_slice_boundaries() {
        for bit in 0..128 {
            for mut digest in [1u128 << bit, (1u128 << bit) - 1, !(1u128 << bit), u128::MAX] {
                let ds = digits(digest);
                for (digit, (count, bits)) in [(23, 57), (14, 35), (12, 24), (9, 12)]
                    .into_iter()
                    .enumerate()
                {
                    // Sum ordinary exponents in the same order as the guest.
                    let mut rank = 0u128;
                    let mut picked = 0;
                    for (pos, &d) in ds.iter().filter(|&&d| d as usize >= digit).enumerate() {
                        if d as usize == digit {
                            picked += 1;
                            rank += u128::from(BINOMIAL[pos][picked]);
                        }
                    }
                    assert_eq!(picked, count);
                    assert_eq!(rank, digest & ((1 << bits) - 1));
                    digest >>= bits;
                }
                assert_eq!(ds.iter().map(|d| u16::from(*d)).sum::<u16>(), 89);
            }
        }
    }
}
