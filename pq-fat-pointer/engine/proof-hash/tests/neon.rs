#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use crosslink_proof_hash::{Hash, LEAF, NODE, Prefix};
use std::mem::MaybeUninit;

#[test]
fn neon_four_row_kernel_matches_keyed_blake3() {
    let supported = std::arch::is_aarch64_feature_detected!("sha3");
    let mut seed = 0x1245_78ab_2317_u64;
    let input: Vec<_> = (0..512 * 271 + 16)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as u8
        })
        .collect();
    let sentinel = [0xad; 32];
    for width in (64usize..=512).step_by(64) {
        for skip in 0..=8 - width / 64 {
            let zeros = vec![0u8; 64 * skip];
            for n in [
                0, 1, 3, 4, 5, 7, 8, 9, 15, 16, 17, 63, 64, 65, 128, 256, 271,
            ] {
                for offset in [0, 3, 15] {
                    let rows = &input[offset..][..n * width];
                    let key = if width == 64 && skip == 0 {
                        &NODE
                    } else {
                        &LEAF
                    };
                    let prefix = Prefix::new(key, zeros.as_chunks::<64>().0);
                    let mut out = vec![MaybeUninit::<Hash>::new(sentinel); n + 2];
                    let done = crosslink_sme::neon::hash_prefix(
                        prefix.chaining_value(),
                        prefix.starts_chunk(),
                        width,
                        rows,
                        &mut out[1..][..n],
                    );
                    assert_eq!(done, if supported { n / 4 * 4 } else { 0 });
                    for (i, word) in out.iter().enumerate() {
                        let expected = if (1..=done).contains(&i) {
                            let mut h = blake3::Hasher::new_keyed(key);
                            h.update(&zeros);
                            h.update(&rows[(i - 1) * width..i * width]);
                            *h.finalize().as_bytes()
                        } else {
                            sentinel
                        };
                        // SAFETY: every slot was initialized with the sentinel.
                        assert_eq!(
                            unsafe { word.assume_init() },
                            expected,
                            "width={width} skip={skip} n={n} offset={offset} i={i}"
                        );
                    }
                }
            }
        }
    }
}
