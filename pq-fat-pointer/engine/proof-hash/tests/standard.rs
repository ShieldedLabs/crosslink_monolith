use crosslink_proof_hash::{Hash, LEAF, NODE, Prefix, parents};
use std::mem::MaybeUninit;

#[test]
fn simd_including_tails_matches_keyed_hash() {
    for n in [1, 2, 3, 4, 7, 8, 9, 15, 16, 17, 31, 32, 33, 64, 67, 129] {
        for width in [8, 56, 64, 128, 192, 256, 320, 384, 448, 512, 576, 1120] {
            let rows: Vec<_> = (0..n * width).map(|j| (j * 53 + j / 127) as u8).collect();
            let mut dst = vec![MaybeUninit::<Hash>::new([0u8; 32]); n];
            let bound = if width % 64 == 0 && width <= 512 {
                8 - width / 64
            } else {
                0
            };
            for skip in 0..=bound {
                Prefix::zero_leaf(skip).leaves(&rows, width, &mut dst);
                for (data, actual) in rows.chunks_exact(width).zip(&dst) {
                    let mut reference = blake3::Hasher::new_keyed(&LEAF);
                    reference.update(&vec![0; 64 * skip]).update(data);
                    // SAFETY: all dst slots were initialized on allocation.
                    assert_eq!(
                        unsafe { actual.assume_init_ref() },
                        reference.finalize().as_bytes()
                    );
                }
            }
            if width == 64 {
                parents(&rows, &mut dst);
                for (pair, actual) in rows.chunks_exact(width).zip(dst) {
                    // SAFETY: all dst slots were initialized on allocation.
                    assert_eq!(
                        unsafe { actual.assume_init_ref() },
                        blake3::keyed_hash(&NODE, pair).as_bytes()
                    );
                }
            }
        }
    }
}
