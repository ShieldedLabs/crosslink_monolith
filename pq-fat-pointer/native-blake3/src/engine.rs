//! The BLAKE3 trace and reduction only. The embedding VM supplies its
//! transcript, binding of memory claims, commitment and opening.
pub use super::circuit::{TRIPLES, Triple, wires};
pub use super::sumcheck::{BlockRows, Reduction};
use super::*;
pub fn transpose(weights: &[Triple]) -> (Vec<F>, F) {
    super::circuit::transpose(weights)
}
pub const FOLDED: usize = USED_BITS;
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
    ensure!((1..=1 << 20).contains(&active), "bad call count");
    let log = active.next_power_of_two().ilog2() as usize;
    ensure!((10..=log).contains(&block_log), "invalid block log");
    let stride = active.next_multiple_of(1 << block_log);
    ensure!(strips.len() == 3 * stride, "invalid strip length");
    let ((r, _), blocks) = sumcheck::prove_inner(
        challenge,
        |i, j| strips[i + (j / 64) * stride][j % 64],
        active,
        log,
        Some(block_log),
    )?;
    Ok((r, blocks))
}
