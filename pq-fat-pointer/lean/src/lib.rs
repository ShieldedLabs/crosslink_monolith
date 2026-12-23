//! Crosslink BLINCS-128 aggregation on leanVM.
mod hints;
use hints::Hints;
mod blincs;
mod calls;
mod cells;
mod child;
mod claim_pool;
mod compress;
mod deferred;
mod guest;
mod placeholders;
mod proof;
mod tree;
mod wots;
pub use wots::digits as wots_digits;
mod error {
    #[derive(Debug)]
    pub enum AggregateError {
        InvalidChild,
    }
}
use anyhow::{Result, anyhow, ensure};
use deferred::{
    DeferredBytecodeClaim as Deferred, aggregate_deferred_claims, bytecode_sums, bytecode_vars,
};
use dispatch::TieredProver;
use fiat_shamir_prover::merkle::hash_to_scalars;
use guest::{fiat_shamir_iv_scalars, unified_guest};
use lean_vm_core::cpu::{from_scalar, public_input_bytes, to_scalar};
use pq_statement::Hash;
use primitives::field::F192;
use std::sync::Mutex;
use std::time::Instant;
pub use tree::*;
use verifier::{MAX_LOG_INV_RATE, MIN_LOG_INV_RATE};
pub const GROUP: usize = 113;
pub const GROUPS: usize = 561usize.div_ceil(GROUP);

#[derive(Clone, Copy, Debug)]
struct Claim {
    identity: Hash,
    end: usize,
    kind: u64,
    digest: Hash,
}
impl Claim {
    fn public(self, defer: &Deferred) -> [F192; 2] {
        let fields = [
            fiat_shamir_iv_scalars(),
            hash_to_scalars(&self.identity),
            [F192::new(self.kind, 0, 0), cells::count(self.end)],
            hash_to_scalars(&self.digest),
        ];
        let mut data = cells::cell_bytes(fields.into_iter().flatten());
        data.extend(cells::word_bytes(defer.to_words()));
        hash_to_scalars(&keccak256::hash(&data))
    }
    fn verify(self, proof: &[u8]) -> Result<(Deferred, verifier::Summary)> {
        ensure!(proof.len() <= 1 << 20, "oversized proof");
        let (d, p) = proof::decode(proof, bytecode_vars())
            .ok_or_else(|| anyhow!("missing deferred claim"))?;
        let pi = public_input_bytes(&self.public(&d));
        let summary = verifier::verify_execution(unified_guest().bytecode(), &pi, p)
            .map_err(|e| anyhow!("invalid leanVM proof: {e:?}"))?;
        ensure!(
            Deferred::recompute(d.bytecode_point.clone()) == d,
            "invalid deferred bytecode evaluation"
        );
        Ok((d, summary))
    }
}
pub fn init() {
    TieredProver::set_low_memory(false);
    TieredProver::init();
    let _ = unified_guest();
}

struct Job {
    claim: Claim,
    hints: Hints,
    children: Vec<(Claim, Vec<u8>)>,
}
impl Job {
    fn run(mut self, execute_only: bool) -> Result<Vec<u8>> {
        static LOCK: Mutex<()> = Mutex::new(());
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let start = Instant::now();
        let guest = unified_guest();
        let kbc = guest.prog.len().trailing_zeros() as usize;
        self.hints
            .cells("fiat_shamir_iv", fiat_shamir_iv_scalars().to_vec());
        self.hints
            .cells("identity", hash_to_scalars(&self.claim.identity).to_vec());
        self.hints.cells("end", vec![cells::count(self.claim.end)]);
        self.hints.push("kind", [self.claim.kind]);
        self.hints
            .cells("children", vec![cells::count(self.children.len())]);
        let defer = if self.children.is_empty() {
            let d = Deferred::leaf();
            self.hints.cells("leaf_defer", vec![d.bytecode_value]);
            d
        } else {
            let mut public_inputs = vec![];
            let mut points = vec![];
            for (claim, p) in &self.children {
                let (carried, summary) = claim.verify(p)?;
                public_inputs.push(claim.public(&carried));
                self.hints.cells("child_defer", carried.to_words());
                self.hints.extend(
                    child::gen_verify(kbc, &summary).map_err(|e| anyhow!("child hints: {e:?}"))?,
                );
                points.push(
                    summary
                        .bytecode_point
                        .iter()
                        .copied()
                        .map(from_scalar)
                        .collect::<Vec<_>>(),
                );
                points.push(carried.bytecode_point);
            }
            let sums = bytecode_sums(&points);
            let claims = points
                .into_iter()
                .zip(&sums)
                .map(|(point, sum)| Deferred::from_sums(point, sum))
                .collect::<Vec<_>>();
            let (batch, d) = aggregate_deferred_claims(&public_inputs, &claims, sums);
            self.hints.extend(batch);
            d
        };
        let pi = self.claim.public(&defer);
        if execute_only {
            let trace = lean_vm_core::cpu::execute(guest, &self.hints.streams, pi)
                .map_err(|e| anyhow!("execution: {e}"))?;
            ensure!(
                trace.unconstrained_reads.is_empty(),
                "unset memory {:?}",
                trace.unconstrained_reads
            );
            eprintln!(
                "execute cycles={} mem={} elapsed={:.3}s",
                trace.cycles,
                trace.mem_used,
                start.elapsed().as_secs_f64()
            );
            return Ok(vec![]);
        }
        let (raw, stats) =
            TieredProver::prove(guest, &self.hints.witness(), pi.map(|x| to_scalar(&x)), 1)
                .map_err(anyhow::Error::msg)?;
        if std::env::var_os("DBG_PROF").is_some() {
            eprintln!("tables={:?} mem={}", stats.table_heights, stats.memory_used);
        }
        let bytes = proof::encode(&defer, &raw);
        let elapsed = start.elapsed();
        let time = Instant::now();
        self.claim.verify(&bytes)?;
        eprintln!(
            "kind={} children={} cycles={} committed={} bytes={} prove_s={:.4} verify_ms={:.3}",
            self.claim.kind,
            self.children.len(),
            stats.cycles,
            stats.total_committed,
            bytes.len(),
            elapsed.as_secs_f64(),
            time.elapsed().as_secs_f64() * 1e3
        );
        Ok(bytes)
    }
}

#[test]
fn compression_proof() -> Result<()> {
    let mut h = Hints::default();
    for i in 0..561 {
        calls::query(&mut h, [13; 8], [19; 16], i, 64, 27);
    }
    let (claim, group) = calls::groups(&mut h, [3; 32], 2).remove(0);
    calls::job(claim, &group).run(std::env::var_os("PROVE").is_none())?;
    Ok(())
}

mod keccak_bench;
pub use keccak_bench::benchmark;
mod native;
pub use native::native;
mod batch;
pub use batch::{
    EngineAdvice, engine_advice, engine_public, finalizer_calls, join_batch, roster_key,
    signature_calls, use_batch,
};
mod packed;
pub use packed::use_packed;

/// Constants and Merkle witnesses for the standalone flat opening guest.
/// Use one fixed rate without compiling the CPU verifier for all rates.
pub fn opening_constants_for(rate: usize) -> std::collections::BTreeMap<String, String> {
    assert!(batch::active());
    assert!((MIN_LOG_INV_RATE..=MAX_LOG_INV_RATE).contains(&rate));
    placeholders::with_rates(18, rate..=rate)
}

pub fn opening_witness(
    rate: usize,
    mu: usize,
    lanes: usize,
    read: &verifier::Read,
) -> Vec<(&'static str, Vec<F192>)> {
    let (cfg, _, depths) = child::whir_levels(mu, rate).expect("checked WHIR shape");
    child::merkle_hints(
        cfg.queries,
        &depths,
        (1 << verifier::INITIAL_FOLDING_FACTOR) - lanes,
        &read.openings,
    )
}
