//! A stake-weighted quorum of BLINCS signatures proven with the Epoch prover.
//!
//! The circuit is written in Lean (`lean/Quorum`) and exported to `circuits/quorum.iwk`; this
//! crate computes its public statement and private witness and drives Epoch's prover and verifier.

pub mod blincs;

use blincs::{CHAINS, PK_BYTES, SIG_BYTES};
use epoch_joinsplit::{
    composition::{RecoveryCircuit, RecoveryKey},
    r1cs::{KernelCircuit, WitnessGenerator},
};

pub const SEATS: usize = 4;

/// BLAKE3 of the exported circuit. A verifier accepts proofs for this circuit only.
pub const KERNEL_BLAKE3: &str = "e638c948d6d63d9b8a2e02f58f58625c314475e2f19e7926bcbcced499fff234";

const IDENTITY_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 identity v1";
const ROSTER_LEAF_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 roster leaf v1";
const ROSTER_NODE_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 roster node v1";
const SEAT_NODE_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 seat node v1";
const HEADER_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 header v1";
const COMMITMENT_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 commitment v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seat {
    pub pk: [u8; PK_BYTES],
    pub stake: u64,
}

pub type Roster = [Seat; SEATS];

fn derive(context: &str, parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_derive_key(context);
    for part in parts {
        hasher.update(part);
    }
    *hasher.finalize().as_bytes()
}

fn root4(context: &str, leaves: &[[u8; 32]; SEATS]) -> [u8; 32] {
    let left = derive(context, &[&leaves[0], &leaves[1]]);
    let right = derive(context, &[&leaves[2], &leaves[3]]);
    derive(context, &[&left, &right])
}

/// `T`: what the certificate is about.
pub fn identity_digest(namespace: &[u8; 32], value_id: &[u8; 32], height: u64, round: u32) -> [u8; 32] {
    derive(
        IDENTITY_CONTEXT,
        &[namespace, value_id, &height.to_le_bytes(), &round.to_le_bytes()],
    )
}

/// The 32 bytes a seat signs: BLAKE3 keyed by `T` over its public key.
pub fn seat_message(identity: &[u8; 32], pk: &[u8; PK_BYTES]) -> [u8; 32] {
    *blake3::keyed_hash(identity, pk).as_bytes()
}

pub fn roster_commitment(roster: &Roster) -> [u8; 32] {
    let leaves = roster.map(|s| derive(ROSTER_LEAF_CONTEXT, &[&s.pk, &s.stake.to_le_bytes()]));
    root4(ROSTER_NODE_CONTEXT, &leaves)
}

/// `R`: the Merkle root over the seats, a counted seat's leaf being the hash of its signature.
pub fn seat_root(bitmap: u8, signatures: &[Vec<u8>; SEATS]) -> [u8; 32] {
    let leaves = std::array::from_fn(|j| {
        if bitmap >> j & 1 == 1 {
            *blake3::hash(&signatures[j]).as_bytes()
        } else {
            [0; 32]
        }
    });
    root4(SEAT_NODE_CONTEXT, &leaves)
}

/// `C`, from `T`, the bitmap and `R`. A certificate stored without signatures keeps bitmap and `R`.
pub fn commitment(identity: &[u8; 32], bitmap: u8, seat_root: &[u8; 32]) -> [u8; 32] {
    let header = derive(HEADER_CONTEXT, &[identity, &u64::from(bitmap).to_le_bytes()]);
    derive(COMMITMENT_CONTEXT, &[&header, seat_root])
}

pub fn is_quorum(roster: &Roster, bitmap: u8) -> bool {
    let total: u128 = roster.iter().map(|s| u128::from(s.stake)).sum();
    let counted: u128 = (0..SEATS)
        .filter(|j| bitmap >> j & 1 == 1)
        .map(|j| u128::from(roster[j].stake))
        .sum();
    3 * counted > 2 * total
}

/// The public input of the circuit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Statement {
    pub roster: [u8; 32],
    pub identity: [u8; 32],
    pub bitmap: u8,
    pub commitment: [u8; 32],
}

impl Statement {
    pub fn new(roster: &Roster, identity: &[u8; 32], bitmap: u8, signatures: &[Vec<u8>; SEATS]) -> Self {
        Self {
            roster: roster_commitment(roster),
            identity: *identity,
            bitmap,
            commitment: commitment(identity, bitmap, &seat_root(bitmap, signatures)),
        }
    }

    /// The unit word, then the 13 words the root frame reads.
    pub fn words(&self) -> Vec<u64> {
        let bitmap = u64::from(self.bitmap).to_le_bytes();
        let parts: [&[u8]; 4] = [&self.roster, &self.identity, &bitmap, &self.commitment];
        let mut out = vec![1];
        for part in parts {
            out.extend(part.chunks_exact(8).map(|w| u64::from_le_bytes(w.try_into().unwrap())));
        }
        out
    }
}

/// The private input: for each seat its key, stake, 6,656 signature bytes and the digits its
/// three WOTS signatures open with. A seat outside the bitmap carries any 6,656 bytes.
pub fn witness(roster: &Roster, identity: &[u8; 32], signatures: &[Vec<u8>; SEATS]) -> Vec<u8> {
    let mut out = Vec::with_capacity(SEATS * (PK_BYTES + 8 + SIG_BYTES + 3 * CHAINS / 2));
    for (seat, sig) in roster.iter().zip(signatures) {
        out.extend_from_slice(&seat.pk);
        out.extend_from_slice(&seat.stake.to_le_bytes());
        out.extend_from_slice(sig);
        let msg = seat_message(identity, &seat.pk);
        let trace = blincs::trace(seat.pk[..32].try_into().unwrap(), &msg, sig);
        for digits in &trace.digits {
            for pair in digits.chunks_exact(2) {
                // Four thermometer bits a chain: bit k - 1 is set when the digit is at least k.
                let nibble = |d: u8| (1u8 << d) - 1;
                out.push(nibble(pair[0]) | nibble(pair[1]) << 4);
            }
        }
    }
    out
}

/// Byte offsets inside one seat's part of the witness, for tests that corrupt it.
pub const SEAT_WITNESS_BYTES: usize = PK_BYTES + 8 + SIG_BYTES + 3 * CHAINS / 2;

pub fn kernel_digest(kernel: &KernelCircuit) -> String {
    blake3::Hash::from_bytes(*kernel.digest()).to_hex().to_string()
}

/// The exported circuit as constraints only: fills a witness and checks every constraint.
pub struct Constraints(KernelCircuit);

impl Constraints {
    pub fn load(path: &str) -> Result<Self, String> {
        let kernel = KernelCircuit::load(path)?;
        if kernel_digest(&kernel) != KERNEL_BLAKE3 {
            return Err(format!("not the pinned quorum circuit: {}", kernel_digest(&kernel)));
        }
        Ok(Self(kernel))
    }

    pub fn check(&self, statement: &Statement, witness: &[u8]) -> Result<(), String> {
        let public = statement.words();
        let mut filled = vec![0u64; self.0.layout().num_words()];
        self.0.fill(&public, witness, &mut filled)?;
        self.0.layout().check_satisfies(&public, &filled)
    }
}

/// The exported circuit prepared for proving and verifying.
pub struct Circuit(RecoveryCircuit);

impl Circuit {
    pub fn load(path: &str) -> Result<Self, String> {
        let kernel = KernelCircuit::load(path)?;
        if kernel_digest(&kernel) != KERNEL_BLAKE3 {
            return Err(format!("not the pinned quorum circuit: {}", kernel_digest(&kernel)));
        }
        RecoveryCircuit::compile_kernel(kernel).map(Self)
    }

    /// Proves in the current Rayon pool.
    pub fn prove(&self, statement: &Statement, witness: &[u8]) -> Result<Vec<u8>, String> {
        let key = RecoveryKey::new(&self.0, &[])?;
        Ok(key.prove_with_timings(&statement.words(), witness)?.0)
    }

    pub fn verify(&self, statement: &Statement, proof: &[u8]) -> Result<(), String> {
        RecoveryKey::new(&self.0, &[])?.verify(&statement.words(), proof)
    }
}
