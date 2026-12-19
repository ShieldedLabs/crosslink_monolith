//! The BLAKE3 trace and reduction only. The embedding VM supplies its
//! transcript, binding of memory claims, commitment and opening.
pub use super::circuit::{TRIPLES, Triple, wires};
pub use super::sumcheck::Reduction;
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
