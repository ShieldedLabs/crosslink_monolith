//! Native flat proofs and reusable recursive verification for Crosslink.
//! Call one prover at a time per process.
mod checked_eq;
pub mod flat;
mod gkr;
#[doc(hidden)]
pub mod pcs;
pub mod reduction;
pub mod spans;
pub mod signature_trace;
