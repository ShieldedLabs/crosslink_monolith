//! Run a CPU benchmark on distinct single-block keyed XOF calls.
use native_blake3::{CALLS, Call, prove, verify};
use std::time::Instant;
fn main() -> anyhow::Result<()> {
    let calls: Vec<Call> = (0..CALLS)
        .map(|i| {
            let mut row: Call =
                std::array::from_fn(|k| ((i * 31 + k) as u32).wrapping_mul(0x633e_fab7));
            let key: [u8; 32] = std::array::from_fn(|j| row[j / 4].to_le_bytes()[j % 4]);
            let block: [u8; 64] = std::array::from_fn(|j| row[8 + j / 4].to_le_bytes()[j % 4]);
            let mut digest = [0u8; 32];
            let mut reader = blake3::Hasher::new_keyed(&key)
                .update(&block)
                .finalize_xof();
            reader.set_position((i as u64) * 64);
            reader.fill(&mut digest);
            row[24..28].copy_from_slice(&[i as u32, 0, 64, 27]);
            for (word, bytes) in row[28..].iter_mut().zip(digest.as_chunks::<4>().0) {
                *word = u32::from_le_bytes(*bytes);
            }
            row
        })
        .collect();
    let runs = std::env::args()
        .nth(1)
        .map(|s| s.parse::<usize>())
        .transpose()?
        .unwrap_or(3);
    for _ in 0..runs {
        let start = Instant::now();
        let proof = prove(&calls)?;
        let proved = start.elapsed();
        let start = Instant::now();
        verify(&calls, &proof)?;
        println!(
            "calls={} prove={proved:?} proof_bytes={} verify={:?}",
            calls.len(),
            proof.len(),
            start.elapsed()
        );
    }
    Ok(())
}
