//! `zebrad certificate-proofs`: the process that proves and verifies certificates for a node, which
//! starts it from its own executable ([`zebra_state::new_network::proof_program`]).

use std::{io, path::PathBuf};

use crosslink_engine::flat::{recursion::v5 as merged, v5 as flat, Workspace};
use pq_statement::compact::{decode, encode, Batch};
use zebra_state::new_network::{
    proof_program::{serve, ProofEngine},
    proof_sync::Statement,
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

/// Compact v5 flat proofs of one certificate, and one layer of merging.
#[derive(Default)]
struct Engine {
    workspace: Workspace,
}

fn check(statements: &[pq_statement::Statement], proof: &[u8]) -> Result<(), String> {
    match statements {
        [statement] if flat::verify(&encode(statement), proof) => Ok(()),
        [_] => Err("the proof does not verify".to_owned()),
        _ => merged::Plan::new(statements)
            .and_then(|plan| plan.verify(statements, proof))
            .map_err(|error| format!("{error:#}")),
    }
}

fn decoded(statements: &[Statement]) -> Result<Vec<pq_statement::Statement>, String> {
    statements.iter().map(|statement| decode(statement).map_err(str::to_owned)).collect()
}

impl ProofEngine for Engine {
    fn prove(&mut self, prover_input: &[u8]) -> Result<(Statement, Vec<u8>), String> {
        let batch = Batch::parse(prover_input)?;
        let (statement, proof) = flat::prove(&batch, Some(&mut self.workspace)).map_err(|error| format!("{error:#}"))?;
        // A fault while proving must not leave this process as a proof.
        check(std::slice::from_ref(&statement), &proof)?;
        Ok((encode(&statement), proof))
    }

    fn merge(&mut self, statements: &[Statement], proofs: &[&[u8]]) -> Result<Vec<u8>, String> {
        let statements = decoded(statements)?;
        let proof = merged::Plan::new(&statements)
            .and_then(|plan| plan.prove(&statements, proofs))
            .map_err(|error| format!("{error:#}"))?;
        check(&statements, &proof)?;
        Ok(proof)
    }

    fn verify(&mut self, statements: &[Statement], proof: &[u8]) -> Result<(), String> {
        check(&decoded(statements)?, proof)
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
    let served = std::thread::spawn(|| serve(io::stdin().lock(), io::stdout().lock(), &mut Engine::default())).join();
    match served {
        Ok(Ok(())) => 0,
        // The node hung up inside a request, or the engine panicked and has said so.
        Ok(Err(_)) | Err(_) => 1,
    }
}
