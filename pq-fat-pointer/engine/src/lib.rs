//! Native flat proofs and reusable recursive verification for Crosslink.
//! Call one prover at a time per process. leanVM uses a shared thread pool.
mod checked_eq;
pub mod flat;
mod gkr;
pub mod reduction;
pub mod spans;
pub use flat::recursion::MergePlan;

#[cfg(test)]
fn select_test_guest() {
    crosslink_lean::use_batch().unwrap();
}
