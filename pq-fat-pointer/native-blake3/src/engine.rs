//! The BLAKE3 trace and reduction only. The embedding VM supplies its
//! transcript, binding of memory claims, commitment and opening.
pub use super::circuit::{TRIPLES, Triple, wires};
pub use super::sumcheck::{BlockRows, Reduction};
use super::*;
pub fn transpose(weights: &[Triple]) -> (Vec<F>, F) {
    super::circuit::transpose(weights)
}
pub const FOLDED: usize = USED_BITS;
/// Earliest row boundary available without another pass through the witness.
pub const MIN_FOLD_LOG: usize = sumcheck::DENSE_LOG;

impl BlockRows {
    /// Evaluate the 64 bit slices of each lane at the six word coordinates.
    /// Each saved row already folds the low call coordinates. Unused words
    /// in the third strip and wholly padded lanes contribute zero.
    pub fn strip_slices(&self, per_strip: usize, word_point: &[F; 6]) -> Vec<[F; 64]> {
        assert!(self.blocks.len() <= per_strip);
        let words = eq_table_serial(word_point);
        (0..3 * per_strip)
            .into_par_iter()
            .map(|i| {
                let mut slices = [F::ZERO; 64];
                if let Some(row) = self.blocks.get(i % per_strip) {
                    let start = (i / per_strip) * 4096;
                    for (word, &w) in row[start..].as_chunks::<64>().0.iter().zip(&words) {
                        for (slice, &bit) in slices.iter_mut().zip(word) {
                            *slice += w * bit;
                        }
                    }
                }
                slices
            })
            .collect()
    }
}

pub struct Trace {
    rows: Vec<[u64; WORDS]>,
    active: usize,
}
impl Trace {
    pub fn new(calls: &[Call], call_log: usize) -> Result<Self> {
        ensure!((10..=13).contains(&call_log), "invalid BLAKE3 trace size");
        Ok(Self {
            rows: build_rows(calls, call_log)?,
            active: calls.len(),
        })
    }
    pub fn words(&self) -> &[u64] {
        self.rows.as_flattened()
    }
    pub fn reduce(&self, challenge: impl FnMut(&[F]) -> F) -> Result<(Reduction, Vec<F>)> {
        let (r, _) = sumcheck::prove(challenge, &self.rows, self.active)?;
        let folded = fold_rows(&self.rows[..self.active], &r.point);
        r.finish(&folded)?;
        Ok((r, folded))
    }
}

/// The first 186 words hold all I/O and carry bits. Store three aligned
/// 64-word strips per block. This leaves six unused words instead of 70.
pub use super::circuit::try_witness;

pub fn reduce_blocks(
    strips: &[[u64; 64]],
    active: usize,
    block_log: usize,
    challenge: impl FnMut(&[F]) -> F,
) -> Result<(Reduction, Vec<Vec<F>>)> {
    let (r, rows) = reduce_blocks_and_fold(strips, active, block_log, challenge)?;
    Ok((r, rows.blocks))
}

/// Return the final row from the same sumcheck pass as the block evaluations.
pub fn reduce_blocks_and_fold(
    strips: &[[u64; 64]],
    active: usize,
    block_log: usize,
    challenge: impl FnMut(&[F]) -> F,
) -> Result<(Reduction, BlockRows)> {
    reduce_strips_at(strips, active, block_log, block_log, challenge)
}

/// Preserve the physical block stride while returning row evaluations
/// at a finer power-of-two boundary. Completely padded rows are omitted.
pub fn reduce_strips_at(
    strips: &[[u64; 64]],
    active: usize,
    block_log: usize,
    row_log: usize,
    challenge: impl FnMut(&[F]) -> F,
) -> Result<(Reduction, BlockRows)> {
    ensure!((1..=1 << 20).contains(&active), "bad call count");
    let log = active.next_power_of_two().ilog2() as usize;
    ensure!((10..=log).contains(&block_log), "invalid block log");
    ensure!(
        (MIN_FOLD_LOG..=block_log).contains(&row_log),
        "invalid row log"
    );
    let stride = active.next_multiple_of(1 << block_log);
    ensure!(strips.len() == 3 * stride, "invalid strip length");
    let ((r, _), blocks) = sumcheck::prove_inner(
        challenge,
        |i, j| strips[i + (j / 64) * stride][j % 64],
        active,
        log,
        Some(row_log),
    )?;
    Ok((r, blocks))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_unavailable_row_boundaries_before_sampling() {
        for log in [MIN_FOLD_LOG - 1, 11] {
            let Err(e) = reduce_strips_at(&[], 1025, 10, log, |_| panic!("sampled")) else {
                panic!("accepted an unavailable row boundary")
            };
            assert_eq!(e.to_string(), "invalid row log");
        }
    }

    #[test]
    fn strip_slices_match_direct_bit_evaluations_with_padding() -> Result<()> {
        const ACTIVE: usize = 1025;
        const STRIDE: usize = 2048;
        let mut data = vec![[0; 64]; 3 * STRIDE];
        for i in 0..ACTIVE {
            let mut call: Call =
                std::array::from_fn(|j| ((i * 36 + j) as u32).wrapping_mul(0xc7ce_0159));
            call[24..28].copy_from_slice(&[i as u32, 0, 64, 27]);
            let hash = compress(call[..28].try_into().unwrap());
            call[28..].copy_from_slice(&hash);
            let row = try_witness(&call).unwrap();
            for s in 0..3 {
                data[s * STRIDE + i].copy_from_slice(&row[s * 64..][..64]);
            }
        }
        let mut reference = None;
        for log in MIN_FOLD_LOG..=10 {
            let mut ps = fiat_shamir_prover::ProverState::from_label(b"strip padding");
            let (r, rows) = reduce_strips_at(&data, ACTIVE, 10, log, |m| {
                ps.add_scalars(m);
                ps.sample()
            })?;
            assert_eq!(rows.blocks.len(), ACTIVE.div_ceil(1 << log));
            let words = std::array::from_fn(|_| ps.sample());
            let slices = rows.strip_slices(STRIDE >> log, &words);
            let weights = eq_table_serial(&[&words[..], &r.point[..log]].concat());
            assert_eq!(slices.len(), data.len() >> log);
            for (lane, got) in data.chunks_exact(1 << log).zip(&slices) {
                let mut expected = [F::ZERO; 64];
                for (&word, &w) in lane.as_flattened().iter().zip(&weights) {
                    let mut mask = word;
                    while mask != 0 {
                        expected[mask.trailing_zeros() as usize] += w;
                        mask &= mask - 1;
                    }
                }
                assert_eq!(*got, expected);
            }
            let output = (ps.into_proof(), rows.folded);
            assert_eq!(&output, reference.get_or_insert_with(|| output.clone()));
        }
        Ok(())
    }
}
