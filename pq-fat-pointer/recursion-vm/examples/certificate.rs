//! Prove a chain of the certificates in files: `certificate FILE...`. Each holds what the node's
//! `proof_input::prover_input` returns, and the file of the same name ending in `.expected` holds its
//! `proof_input::statement`. The chain is checked against the list of the latter alone.

use pq_statement::compact::{Batch, decode};
use recursion_vm::{Chain, List, line, prove_quorum, verify_chain};
use std::path::PathBuf;
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let mut chain: Option<Chain> = None;
    let mut list = List::default();
    for path in std::env::args().skip(1).map(PathBuf::from) {
        let batch = Batch::parse(&std::fs::read(&path)?).map_err(anyhow::Error::msg)?;
        let st = batch.check().map_err(anyhow::Error::msg)?;
        let expected = std::fs::read(path.with_extension("expected"))?;
        let expected = decode(&expected).map_err(anyhow::Error::msg)?;
        anyhow::ensure!(st == expected, "read as another certificate");
        let now = Instant::now();
        let quorum = prove_quorum(&batch)?;
        let next = Chain::extend(chain.as_ref(), &st, &quorum)?;
        let seconds = now.elapsed().as_secs_f64();
        list.push(line(&expected)?)?;
        verify_chain(list.commitment(), &next.proof)?;
        println!(
            "{}: as expected, proven and verified: height={} seats={} signers={} chain_bytes={} seconds={seconds:.2}",
            path.display(),
            st.context.vote.height,
            st.context.seats,
            batch.rows.iter().filter(|r| r.signature.is_some()).count(),
            next.proof.len(),
        );
        chain = Some(next);
    }
    Ok(())
}
