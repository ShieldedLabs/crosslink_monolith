//! Native flat proofs and reusable recursive verification for Crosslink.
//! Call one prover at a time per process. leanVM uses a shared thread pool.
pub mod flat;
pub mod spans;
mod gkr;
pub mod reduction;
pub use flat::recursion::MergePlan;

#[cfg(test)]
fn select_test_guest() {
    crosslink_lean::use_batch().unwrap();
}
