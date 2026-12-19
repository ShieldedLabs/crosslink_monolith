//! Validator-only entry point. Build with --no-default-features --bin pq-verify.
use anyhow::{ensure, Result};
use hex::FromHex;
use pq_fat_pointer::{decode, verify, MAX_BYTES};
use pq_statement::Statement;
use risc0_zkvm::{Digest, Receipt};
use std::{env, fs::File, io::Read, time::Instant};

fn read(path: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn main() -> Result<()> {
    let args = env::args().collect::<Vec<_>>();
    ensure!(
        args.len() == 4,
        "usage: pq-verify TRUSTED_IMAGE_ID PUBLIC RECEIPT"
    );
    let id = Digest::from_hex(&args[1])?;
    let public: Statement = decode(&read(&args[2])?)?;
    let bytes = read(&args[3])?;
    let start = Instant::now();
    let receipt: Receipt = decode(&bytes)?;
    verify(id.into(), &public, &receipt)?;
    let elapsed = start.elapsed();
    println!(
        "verified seats={} receipt_bytes={} seal_bytes={} decode_verify_ms={:.3}",
        public.context.seats,
        bytes.len(),
        receipt.inner.succinct()?.seal.len() * 4,
        elapsed.as_secs_f64() * 1e3
    );
    Ok(())
}
