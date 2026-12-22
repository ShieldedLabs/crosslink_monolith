//! A stake-weighted quorum of BLINCS signatures proven with the Epoch prover.
//!
//! The circuit is written in Lean (`lean/Quorum`) and exported to `circuits/quorum.iwk`; this
//! crate computes its public statement and private witness and drives Epoch's prover and verifier.

#[path = "../../pq-fat-pointer/blincs/reference/src/lib.rs"]
pub mod blincs;

use blincs::{CHAINS, PK_BYTES, SIG_BYTES};
use epoch_joinsplit::{
    composition::{RecoveryCircuit, RecoveryKey},
    r1cs::{KernelCircuit, WitnessGenerator},
};

pub const SEATS: usize = 4;

/// BLAKE3 of each exported circuit. A verifier accepts proofs for these circuits only.
pub const KERNEL_BLAKE3: &str = "e638c948d6d63d9b8a2e02f58f58625c314475e2f19e7926bcbcced499fff234";
pub const STEP_KERNEL_BLAKE3: &str = "7d8425978a31ee951aa5dbd7ade522ba21f6bd778e28392d2931dfe280a73433";

const IDENTITY_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 identity v1";
const ROSTER_LEAF_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 roster leaf v1";
const ROSTER_NODE_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 roster node v1";
const SEAT_NODE_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 seat node v1";
const HEADER_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 header v1";
const COMMITMENT_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 commitment v1";
const TREE_LEAF_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 tree leaf v1";
const TREE_NODE_CONTEXT: &str = "crosslink_zkp_epoch 2026-12-18 tree node v1";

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

/// `R` over any number of seats, for a certificate that commits to BLINCS signatures at a roster
/// size this circuit does not prove: leaves as in [seat_root], padded with zero leaves to a power
/// of two. At [SEATS] seats it equals [seat_root].
pub fn seat_root_of(signatures: &[Option<&[u8]>]) -> [u8; 32] {
    let mut level: Vec<[u8; 32]> = signatures
        .iter()
        .map(|sig| sig.map_or([0; 32], |sig| *blake3::hash(sig).as_bytes()))
        .collect();
    level.resize(level.len().next_power_of_two(), [0; 32]);
    while level.len() > 1 {
        level = level.chunks_exact(2).map(|pair| derive(SEAT_NODE_CONTEXT, &[&pair[0], &pair[1]])).collect();
    }
    level.first().copied().unwrap_or([0; 32])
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

pub const TREE_DEPTH: usize = 32;

/// The leaf a certificate adds to the certificate tree.
pub fn tree_leaf(commitment: &[u8; 32], roster: &[u8; 32]) -> [u8; 32] {
    derive(TREE_LEAF_CONTEXT, &[commitment, roster])
}

/// The root that `siblings`, bottom first, give a leaf at `index`.
pub fn tree_root(leaf: &[u8; 32], index: u64, siblings: &[[u8; 32]; TREE_DEPTH]) -> [u8; 32] {
    let mut cur = *leaf;
    for (h, sib) in siblings.iter().enumerate() {
        let (l, r) = if index >> h & 1 == 1 { (sib, &cur) } else { (&cur, sib) };
        cur = derive(TREE_NODE_CONTEXT, &[l, r]);
    }
    cur
}

/// The certificate tree: a Merkle tree of depth 32 whose leaves are zero until written, written
/// in order. Its state is `count` and `root()`; the frontier is what the next append needs.
#[derive(Clone)]
pub struct CertificateTree {
    pub count: u64,
    frontier: [[u8; 32]; TREE_DEPTH],
    empty: [[u8; 32]; TREE_DEPTH],
}

impl Default for CertificateTree {
    fn default() -> Self {
        let mut empty = [[0u8; 32]; TREE_DEPTH];
        for h in 1..TREE_DEPTH {
            empty[h] = derive(TREE_NODE_CONTEXT, &[&empty[h - 1], &empty[h - 1]]);
        }
        Self { count: 0, frontier: [[0; 32]; TREE_DEPTH], empty }
    }
}

impl CertificateTree {
    /// The siblings of the next leaf to be written, bottom first.
    pub fn siblings(&self) -> [[u8; 32]; TREE_DEPTH] {
        std::array::from_fn(|h| {
            if self.count >> h & 1 == 1 { self.frontier[h] } else { self.empty[h] }
        })
    }

    pub fn root(&self) -> [u8; 32] {
        tree_root(&[0; 32], self.count, &self.siblings())
    }

    pub fn append(&mut self, leaf: &[u8; 32]) {
        assert!(self.count < (1 << TREE_DEPTH) - 1, "the certificate tree is full");
        let mut cur = *leaf;
        for h in 0..TREE_DEPTH {
            if self.count >> h & 1 == 0 {
                self.frontier[h] = cur;
                break;
            }
            cur = derive(TREE_NODE_CONTEXT, &[&self.frontier[h], &cur]);
        }
        self.count += 1;
    }

    /// Appends a certificate's leaf. Returns the step's public input and its private siblings.
    pub fn step(&mut self, certificate: Statement) -> (Step, [[u8; 32]; TREE_DEPTH]) {
        let (count, before, siblings) = (self.count, self.root(), self.siblings());
        self.append(&tree_leaf(&certificate.commitment, &certificate.roster));
        (Step { certificate, count, before, after: self.root() }, siblings)
    }
}

/// The public input of the step circuit: a certificate, and the tree before and after its leaf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub certificate: Statement,
    pub count: u64,
    pub before: [u8; 32],
    pub after: [u8; 32],
}

/// The private input of the step circuit: the siblings, then the quorum circuit's `witness`.
pub fn step_witness(siblings: &[[u8; 32]; TREE_DEPTH], quorum: &[u8]) -> Vec<u8> {
    [siblings.as_flattened(), quorum].concat()
}

/// A public input as the words a circuit reads, the unit word first.
pub trait Public {
    fn words(&self) -> Vec<u64>;
}

impl Public for Statement {
    fn words(&self) -> Vec<u64> {
        Statement::words(self)
    }
}

impl Public for Step {
    fn words(&self) -> Vec<u64> {
        let mut out = self.certificate.words();
        out.push(self.count);
        for part in [&self.before, &self.after] {
            out.extend(part.chunks_exact(8).map(|w| u64::from_le_bytes(w.try_into().unwrap())));
        }
        out.push(0);
        out
    }
}

impl Public for Vec<u64> {
    fn words(&self) -> Vec<u64> {
        self.clone()
    }
}

fn load(path: &str, pinned: &str) -> Result<KernelCircuit, String> {
    let kernel = KernelCircuit::load(path)?;
    if kernel_digest(&kernel) != pinned {
        return Err(format!("{path} is not the pinned circuit: {}", kernel_digest(&kernel)));
    }
    Ok(kernel)
}

/// An exported circuit as constraints only: fills a witness and checks every constraint.
pub struct Constraints(KernelCircuit);

impl Constraints {
    pub fn quorum(path: &str) -> Result<Self, String> {
        load(path, KERNEL_BLAKE3).map(Self)
    }

    pub fn step(path: &str) -> Result<Self, String> {
        load(path, STEP_KERNEL_BLAKE3).map(Self)
    }

    pub fn check(&self, public: &impl Public, witness: &[u8]) -> Result<(), String> {
        let public = public.words();
        let mut filled = vec![0u64; self.0.layout().num_words()];
        self.0.fill(&public, witness, &mut filled)?;
        self.0.layout().check_satisfies(&public, &filled)
    }
}

/// An exported circuit prepared for proving and verifying.
pub struct Circuit(RecoveryCircuit);

impl Circuit {
    pub fn quorum(path: &str) -> Result<Self, String> {
        RecoveryCircuit::compile_kernel(load(path, KERNEL_BLAKE3)?).map(Self)
    }

    pub fn step(path: &str) -> Result<Self, String> {
        RecoveryCircuit::compile_kernel(load(path, STEP_KERNEL_BLAKE3)?).map(Self)
    }

    /// Proves in the current Rayon pool.
    pub fn prove(&self, public: &impl Public, witness: &[u8]) -> Result<Vec<u8>, String> {
        let key = RecoveryKey::new(&self.0, &[])?;
        Ok(key.prove_with_timings(&public.words(), witness)?.0)
    }

    pub fn verify(&self, public: &impl Public, proof: &[u8]) -> Result<(), String> {
        RecoveryKey::new(&self.0, &[])?.verify(&public.words(), proof)
    }
}

/// Checks a chain of step proofs from the empty tree and returns the count and root it ends at.
/// The work is one verification a step: no step proves the one before it.
pub fn verify_chain(circuit: &Circuit, chain: &[(Step, Vec<u8>)]) -> Result<(u64, [u8; 32]), String> {
    let mut root = CertificateTree::default().root();
    for (i, (step, proof)) in chain.iter().enumerate() {
        if step.count != i as u64 || step.before != root {
            return Err(format!("step {i} does not follow the step before it"));
        }
        circuit.verify(step, proof).map_err(|e| format!("step {i}: {e}"))?;
        root = step.after;
    }
    Ok((chain.len() as u64, root))
}
