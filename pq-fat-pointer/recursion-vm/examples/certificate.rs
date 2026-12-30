//! Prove a chain of the certificates in files, each what the node's `proof_input::prover_input` returns:
//! `certificate FILE...`.

use pq_statement::compact::Batch;
use recursion_vm::{Chain, List, line, prove_quorum, verify_chain};
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let mut chain: Option<Chain> = None;
    let mut list = List::default();
    for path in std::env::args().skip(1) {
        let batch = Batch::parse(&std::fs::read(&path)?).map_err(anyhow::Error::msg)?;
        let st = batch.check().map_err(anyhow::Error::msg)?;
        let now = Instant::now();
        let quorum = prove_quorum(&batch)?;
        let next = Chain::extend(chain.as_ref(), &st, &quorum)?;
        list.push(line(&st)?)?;
        verify_chain(list.commitment(), &next.proof)?;
        println!(
            "{path}: height={} seats={} signers={} chain_bytes={} seconds={:.2}",
            st.context.vote.height,
            st.context.seats,
            batch.rows.iter().filter(|r| r.signature.is_some()).count(),
            next.proof.len(),
            now.elapsed().as_secs_f64(),
        );
        chain = Some(next);
    }
    Ok(())
}
