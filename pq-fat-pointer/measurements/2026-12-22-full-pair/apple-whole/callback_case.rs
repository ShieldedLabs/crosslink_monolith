// Appended to ntt/tests.rs only in the disposable measurement checkout.
#[test]
fn apple_split_merkle_callback_coverage() {
    use crate::merkle::MerkleBuilder;
    use crate::ntt::{AdditiveNttF64, Keep};
    use primitives::field::F64;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let tile: usize = std::env::var("EXPECTED_SPLIT_TILE")
        .unwrap()
        .parse()
        .unwrap();
    assert!(matches!(tile, 128 | 256));
    for log_d in [12usize, 13, 15, 17] {
        let ntt = AdditiveNttF64::standard(log_d);
        let total = 1usize << log_d;
        let n = total / 2;
        let msg: Vec<_> = (0..49 * n)
            .map(|x| {
                let w = (x as u64)
                    .wrapping_mul(0x9e3779b97f4a7c15)
                    .rotate_left((x & 63) as u32);
                F64(w ^ (x as u64).rotate_right(13))
            })
            .collect();
        let mut want = vec![F64::ZERO; total * 56];
        for (k, chunk) in msg.chunks_exact(n).enumerate() {
            for (i, &v) in chunk.iter().enumerate() {
                want[56 * i + 55 - k] = v;
            }
        }
        ntt.encode_interleaved_in_place(&mut want, 56, 1);
        let reference = MerkleBuilder::new(total, 49, 49, 64);
        let compact: Vec<_> = want
            .chunks_exact(56)
            .flat_map(|image| image[7..].iter().copied())
            .collect();
        for (i, chunk) in compact.chunks_exact(256 * 49).enumerate() {
            reference.absorb(256 * i, chunk);
        }
        let root = reference.finish().root();
        for keep in [Keep::Whole, Keep::BeforeDeep] {
            let tree = MerkleBuilder::new(total, 56, 49, 64);
            let counter = AtomicUsize::new(0);
            let kept = ntt.encode_split49(&msg, 1, keep, &|first, values| {
                assert_eq!(first % tile, 0);
                assert_eq!(values.len(), 56 * tile);
                assert_eq!(values, &want[56 * first..56 * (first + tile)]);
                tree.absorb(first, values);
                counter.fetch_add(1, Ordering::Relaxed);
            });
            assert_eq!(counter.load(Ordering::Relaxed), total / tile);
            assert_eq!(root, tree.finish().root());
            let q = [
                0,
                1,
                7,
                8,
                127,
                127,
                128,
                255,
                255,
                256,
                511,
                512,
                n - 1,
                n,
                total - 1,
            ];
            let opened = ntt.rows(&kept, &msg, &q);
            assert_eq!(opened.len(), 56 * q.len());
            for (r, i) in opened.chunks_exact(56).zip(q) {
                assert_eq!(r, &want[56 * i..56 * (i + 1)]);
            }
            println!(
                "callback tile={tile} log_d={log_d} {keep:?} rows, root and repeated openings OK"
            );
        }
    }
}
