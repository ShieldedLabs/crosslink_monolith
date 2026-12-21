mod trace;

// Appended to the checked launch.rs by cases.sh inside a disposable copy
// of engine/metal. There are no FFI calls or device requirements here.
use blake3::{IncrementCounter, platform::Platform};

fn bytes(salt: usize, n: usize) -> Vec<u8> {
    (0..n)
        .map(|i| (salt + 73 * i + i * i + 31 * (i / 7) + 17 * (i / 251)) as u8)
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

fn check<const BYTES: usize>(k: usize, parent: bool) {
    let n = BYTES / 64;
    let salt = 53 * k + 97 * n;
    let offset = if parent { 0 } else { ((k + 2 * n) % 5) * 4 };
    let first = if parent { 0 } else { k + n };
    let key: [u8; 32] = bytes(salt + 1, 32).try_into().unwrap();
    let pre = bytes(salt + 2, k * 64);
    let data = bytes(salt + 3, offset + 3 * BYTES);
    let mut cv: [u32; 8] =
        std::array::from_fn(|i| u32::from_le_bytes(key[4 * i..4 * i + 4].try_into().unwrap()));
    let platform = Platform::detect();
    for (i, block) in pre.chunks_exact(64).enumerate() {
        platform.compress_in_place(
            &mut cv,
            block.try_into().unwrap(),
            64,
            0,
            16 | u8::from(i == 0),
        );
    }
    let t = Tree {
        ctx: Context,
        leaf: Leaf {
            bytes: BYTES,
            cv,
            start: k == 0,
        },
        buffers: [11, 12],
    };
    let c = if parent {
        t.parents(cv, 6)
    } else {
        t.leaves(&10, offset, first, 3)
    };
    trace::compare(&t.leaf, offset, first, parent, &c);
    let kind = if parent { "parent" } else { "leaf" };
    let cv_bytes = c.cv.map(u32::to_le_bytes);
    assert_eq!(c.input_offset as usize, offset);
    assert_eq!(c.output_offset as usize, first * 32);
    assert_eq!(c.threads, 3);
    assert_eq!(c.params.count, 3);
    assert_eq!(c.params.blocks as usize, n);
    assert_eq!(c.params.start, u32::from(k == 0));
    assert_eq!(c.cv, cv);
    assert_eq!(
        (c.input, c.output),
        if parent { (11, 12) } else { (10, 11) }
    );
    for tid in 0..3 {
        let begin = c.input_offset as usize + tid * BYTES;
        let row: &[u8; BYTES] = data[begin..begin + BYTES].try_into().unwrap();
        let full = blake3::keyed_hash(&key, &[pre.as_slice(), row].concat());
        let mut output = [0; 32];
        platform.hash_many::<BYTES>(
            &[row],
            &c.cv,
            0,
            IncrementCounter::No,
            16,
            c.params.start as u8,
            2 | 8,
            &mut output,
        );
        assert_eq!(output, *full.as_bytes());
        println!(
            "{kind}\t{n}\t{k}\t{tid}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            c.input,
            c.input_offset,
            c.output,
            c.output_offset,
            c.params.blocks,
            c.params.start,
            c.params.count,
            c.threads,
            hex(cv_bytes.as_flattened()),
            hex(&output)
        );
    }
}

fn main() {
    for n in 1..=8 {
        for k in 0..=16 - n {
            match n {
                1 => check::<64>(k, false),
                2 => check::<128>(k, false),
                3 => check::<192>(k, false),
                4 => check::<256>(k, false),
                5 => check::<320>(k, false),
                6 => check::<384>(k, false),
                7 => check::<448>(k, false),
                8 => check::<512>(k, false),
                _ => unreachable!(),
            }
        }
    }
    check::<64>(0, true);
}
