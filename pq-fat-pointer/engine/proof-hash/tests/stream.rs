#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use crosslink_proof_hash::{Hash, LEAF, NODE, Prefix};
use std::mem::MaybeUninit;

/// This must actually execute the streaming kernel. The normal standard
/// tests cover public dispatch, the unprocessed tail, and NEON fallback.
#[test]
#[ignore = "run explicitly on an SME2 Mac"]
fn streaming_fixed_images_match_blake3() {
    assert!(
        crosslink_sme::available(),
        "missing SME2 or SVL != 64 bytes"
    );
    for width in (64usize..=512).step_by(64) {
        for skip in 0..=8 - width / 64 {
            let prefix = Prefix::zero_leaf(skip);
            for n in [
                0, 1, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 256, 271,
            ] {
                let input: Vec<u8> = (0..3 + width * n)
                    .map(|i| (i.wrapping_mul(101) ^ (i >> 6) ^ (i >> 11)) as u8)
                    .collect();
                let rows = &input[3..];
                let sentinel = [0xadu8; 32];
                let mut dst = vec![MaybeUninit::<Hash>::new(sentinel); n + 2];
                let done = crosslink_sme::stream::hash_prefix(
                    prefix.chaining_value(),
                    prefix.starts_chunk(),
                    width,
                    rows,
                    &mut dst[1..1 + n],
                );
                assert_eq!(done, if n * width >= 8192 { n / 16 * 16 } else { 0 });
                for (i, result) in dst.iter().enumerate() {
                    let want = if (1..=done).contains(&i) {
                        let mut h = blake3::Hasher::new_keyed(&LEAF);
                        h.update(&vec![0u8; skip * 64]);
                        h.update(&rows[(i - 1) * width..i * width]);
                        *h.finalize().as_bytes()
                    } else {
                        sentinel
                    };
                    // SAFETY: this includes the sentinel rows, initialized above.
                    assert_eq!(
                        unsafe { result.assume_init() },
                        want,
                        "width={width} skip={skip} n={n} i={i}"
                    );
                }
            }
        }
    }
    let words = vec![0x5eu8; 256 * 64];
    let mut digests = vec![MaybeUninit::new([0u8; 32]); 256];
    assert_eq!(
        crosslink_sme::stream::hash_prefix(
            crosslink_proof_hash::words(&NODE),
            true,
            64,
            &words,
            &mut digests,
        ),
        256
    );
    let expected = blake3::keyed_hash(&NODE, &words[..64]);
    for result in digests {
        // SAFETY: all digests were initialized when allocated.
        assert_eq!(&unsafe { result.assume_init() }, expected.as_bytes());
    }
}
