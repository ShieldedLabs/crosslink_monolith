//! Local CPU proving, recursive composition and verification. Never selects a remote
//! prover. The guest executable is trusted build input, never supplied by a peer.
#![forbid(unsafe_code)]
use anyhow::{ensure, Result};
use bincode::Options;
use pq_statement::{Image, Journal, Statement};
use risc0_zkvm::Receipt;
use serde::de::DeserializeOwned;

#[cfg(feature = "prover")]
mod proving;
#[cfg(feature = "prover")]
pub use proving::Backend;

pub const MAX_BYTES: u64 = 8 << 20;

pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    ensure!(bytes.len() as u64 <= MAX_BYTES, "oversized input");
    Ok(bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .with_limit(MAX_BYTES)
        .reject_trailing_bytes()
        .deserialize(bytes)?)
}

/// Verify one unconditional succinct proof against a trusted program ID and public statement.
pub fn verify(image: Image, expected: &Statement, proof: &Receipt) -> Result<()> {
    expected.context.check().map_err(anyhow::Error::msg)?;
    ensure!(
        proof.journal.bytes == bincode::serialize(&Journal::Certificate(image, expected.clone()))?,
        "receipt does not prove the requested fat pointer"
    );
    proof.inner.succinct()?;
    proof.verify(image)?;
    Ok(())
}
