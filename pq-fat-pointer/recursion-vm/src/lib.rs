//! One proof for a whole chain of certificates, on leanVM.
//!
//! [`prove_quorum`] shows that finalizers with more than two thirds of a roster's stake signed one
//! certificate. [`Chain::extend`] checks that proof and the chain's proof so far, and adds the
//! certificate's [`line`] to a [`List`]. The proof of a chain is as large as that of one certificate.
//! Whoever holds the certificates computes the same list and checks it with [`verify_chain`].
#![forbid(unsafe_code)]

mod cells;
mod chain;
mod child;
mod circuit;
mod claim_pool;
mod deferred;
mod guest;
mod hints;
mod placeholders;
mod proof;
mod quorum;
mod signature;
#[cfg(test)]
mod tests;

pub use certificate_list::{List, line_of as line};
pub use chain::{Chain, verify_chain};
pub use quorum::{MAX_STAKE, prove_quorum, verify_quorum};

use anyhow::{Context, Result, anyhow, ensure};
use deferred::{
    DeferredBytecodeClaim as Deferred, aggregate_deferred_claims, bytecode_sums, bytecode_vars,
};
use dispatch::TieredProver;
use fiat_shamir_prover::merkle::hash_to_scalars;
use guest::{fiat_shamir_iv_scalars, unified_guest};
use hints::Hints;
use lean_vm_core::cpu::{from_scalar, public_input_bytes, to_scalar};
use pq_statement::Hash;
use primitives::field::F192;
use std::sync::Mutex;

/// What a node of the proof tree states, apart from the program and its deferred claim.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Claim {
    kind: Kind,
    /// The vote's digest. Zero for a chain.
    vote: Hash,
    /// One past the last real seat, as an index into the roster tree. Zero for a chain.
    end: usize,
    digest: Hash,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Quorum = 2,
    Chain = 3,
}

impl Claim {
    fn public(self, defer: &Deferred) -> [F192; 2] {
        self.public_of(fiat_shamir_iv_scalars(), defer)
    }

    /// The public input under the program whose Fiat-Shamir IV this is.
    fn public_of(self, iv: [F192; 2], defer: &Deferred) -> [F192; 2] {
        let fields = [
            iv,
            hash_to_scalars(&self.vote),
            [F192::new(self.kind as u64, 0, 0), cells::count(self.end)],
            hash_to_scalars(&self.digest),
        ];
        let mut data = cells::cell_bytes(fields.into_iter().flatten());
        data.extend(cells::word_bytes(defer.to_words()));
        hash_to_scalars(&keccak256::hash(&data))
    }

    fn verify(self, proof: &[u8]) -> Result<Child> {
        ensure!(proof.len() <= 1 << 20, "oversized proof");
        let (carried, proof) =
            proof::decode(proof, bytecode_vars()).context("missing deferred claim")?;
        let public = public_input_bytes(&self.public(&carried));
        let summary = verifier::verify_execution(unified_guest().bytecode(), &public, proof)
            .map_err(|e| anyhow!("invalid leanVM proof: {e:?}"))?;
        ensure!(
            Deferred::recompute(carried.bytecode_point.clone()) == carried,
            "invalid deferred bytecode evaluation"
        );
        Ok(Child {
            claim: self,
            carried,
            summary,
        })
    }
}

/// A verified proof, as the witness of the node above it.
struct Child {
    claim: Claim,
    carried: Deferred,
    summary: verifier::Summary,
}

/// Compile the guest and start the prover's threads, which the first proof or check does otherwise.
pub fn init() {
    TieredProver::set_low_memory(false);
    TieredProver::init();
    unified_guest();
}

/// One node of the proof tree, ready to prove.
struct Job {
    claim: Claim,
    hints: Hints,
    children: Vec<Child>,
}

impl Job {
    /// The guest's whole private input, and the claim on the bytecode the node defers.
    fn witness(&self) -> Result<(Hints, Deferred)> {
        let mut hints = self.hints.clone();
        hints.cells("fiat_shamir_iv", fiat_shamir_iv_scalars().to_vec());
        hints.cells("identity", hash_to_scalars(&self.claim.vote).to_vec());
        hints.cells("end", vec![cells::count(self.claim.end)]);
        hints.push("kind", [self.claim.kind as u64]);
        hints.cells("children", vec![cells::count(self.children.len())]);
        if self.children.is_empty() {
            let defer = Deferred::leaf();
            hints.cells("leaf_defer", vec![defer.bytecode_value]);
            return Ok((hints, defer));
        }
        let kbc = unified_guest().prog.len().trailing_zeros() as usize;
        let mut public_inputs = vec![];
        let mut points = vec![];
        for child in &self.children {
            public_inputs.push(child.claim.public(&child.carried));
            hints.cells("child_defer", child.carried.to_words());
            hints.extend(child::gen_verify(kbc, &child.summary)?);
            let fresh = child.summary.bytecode_point.iter().copied();
            points.push(fresh.map(from_scalar).collect::<Vec<_>>());
            points.push(child.carried.bytecode_point.clone());
        }
        let sums = bytecode_sums(&points);
        let claims = points
            .into_iter()
            .zip(&sums)
            .map(|(point, sum)| Deferred::from_sums(point, sum))
            .collect::<Vec<_>>();
        let (batch, defer) = aggregate_deferred_claims(&public_inputs, &claims, sums);
        hints.extend(batch);
        Ok((hints, defer))
    }

    fn prove(self) -> Result<Vec<u8>> {
        // The prover's scratch memory is one global pool.
        static LOCK: Mutex<()> = Mutex::new(());
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (hints, defer) = self.witness()?;
        let public = self.claim.public(&defer).map(|x| to_scalar(&x));
        let rate = placeholders::LOG_INV_RATE;
        let (raw, _) = TieredProver::prove(unified_guest(), &hints.witness(), public, rate)
            .map_err(anyhow::Error::msg)?;
        let proof = proof::encode(&defer, &raw);
        self.claim.verify(&proof)?;
        Ok(proof)
    }
}

/// A key of the public roster's hash tree.
fn roster_key(tag: &str) -> [u32; 8] {
    let context = format!("crosslink_zkp_epoch 2026-12-18 roster {tag} v1");
    let mut call = [0; 28];
    call[..8].copy_from_slice(&BLAKE3_IV);
    let mut block = [0; 64];
    block[..context.len()].copy_from_slice(context.as_bytes());
    call[8..24].copy_from_slice(&signature::words::<16>(&block));
    call[26] = context.len() as u32;
    // CHUNK_START, CHUNK_END, ROOT and DERIVE_KEY_CONTEXT.
    call[27] = 43;
    native_blake3::compress(&call)
}

const BLAKE3_IV: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];
