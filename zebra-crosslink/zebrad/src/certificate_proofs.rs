//! `zebrad certificate-proofs`: the process that proves and verifies certificates for a node, which
//! starts it from its own executable ([`zebra_state::new_network::proof_program`]).

use std::{io, path::PathBuf};

use certificate_list::List;
use pq_statement::compact::{decode, encode, Batch};
use recursion_vm::{prove_quorum, verify_chain};
use zebra_state::new_network::{
    proof_program::{serve, ProofEngine},
    proof_sync::{Line, Statement},
};

/// The executable that answers the subcommand: this one.
pub(crate) fn program() -> Option<PathBuf> {
    #[cfg(cosmo)]
    {
        use abscissa_core::path::ExePath;
        Some(crate::application::cosmo_paths::CosmoPaths::default().exe().as_path().to_path_buf())
    }
    // The running file even after an upgrade has replaced it on disk.
    #[cfg(all(target_os = "linux", not(cosmo)))]
    {
        Some(PathBuf::from("/proc/self/exe"))
    }
    #[cfg(not(any(target_os = "linux", cosmo)))]
    {
        std::env::current_exe().ok()
    }
}

struct Engine;

impl ProofEngine for Engine {
    fn prove(&mut self, prover_input: &[u8]) -> Result<(Statement, Vec<u8>), String> {
        let batch = Batch::parse(prover_input)?;
        let proof = prove_quorum(&batch).map_err(|error| format!("{error:#}"))?;
        Ok((encode(&batch.statement()?), proof))
    }

    fn extend(&mut self, list: &List, proof: &[u8], statement: &Statement, certificate: &[u8]) -> Result<Vec<u8>, String> {
        let before = (list.len() > 0).then(|| recursion_vm::Chain { list: list.clone(), proof: proof.to_vec() });
        let chain = recursion_vm::Chain::extend(before.as_ref(), &decode(statement)?, certificate).map_err(|error| format!("{error:#}"))?;
        // A fault while proving must not leave this process as a proof.
        self.verify(&chain.list.commitment(), &chain.proof)?;
        Ok(chain.proof)
    }

    fn verify(&mut self, commitment: &Line, proof: &[u8]) -> Result<(), String> {
        verify_chain(*commitment, proof).map_err(|error| format!("{error:#}"))
    }
}

/// Lets the node, and everything else on the machine, go first. On Windows the node does this, by
/// starting the process with a lower priority.
#[cfg(unix)]
#[allow(unsafe_code)]
fn yield_to_others() {
    // SAFETY: it changes this process's priority and touches no memory.
    unsafe { libc::nice(10) };
    // When memory runs out, Linux is to stop this process before the node.
    #[cfg(target_os = "linux")]
    let _ = std::fs::write("/proc/self/oom_score_adj", "1000");
}

/// Answers requests on stdin until it closes, and returns the process's exit code.
pub fn run() -> i32 {
    #[cfg(unix)]
    yield_to_others();
    // The main thread has 1 MiB on Windows, which may be too little for the engine. This is also
    // the stack of the threads its pools start.
    if std::env::var_os("RUST_MIN_STACK").is_none() {
        std::env::set_var("RUST_MIN_STACK", (8 << 20).to_string());
    }
    let served = std::thread::spawn(|| serve(io::stdin().lock(), io::stdout().lock(), &mut Engine)).join();
    match served {
        Ok(Ok(())) => 0,
        // The node hung up inside a request, or the engine panicked and has said so.
        Ok(Err(_)) | Err(_) => 1,
    }
}
