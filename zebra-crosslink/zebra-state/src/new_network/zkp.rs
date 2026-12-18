//! Hash-based TFC certificates, and the recursive proof that stands in for their signatures: the
//! zebrad port of the toy in `crosslink_zkp` (its `README.md` and `ZEBRAD_PORT.md`).
//!
//! Seat `j` of a height's voting roster signs `m_j = h2(T, pk_j)`, where `T` is the field digest of
//! the height's vote namespace and the 44 precommit bytes every signer shares (TFC id, BFT height,
//! round with the commit bit), and `pk_j` is the seat's hash-based public key. A certificate
//! ([ZkCertificate]) names its signers by a bitmap over the roster's seats and commits to their
//! signatures by `R`, the Merkle root over the seats; its commitment is `C = h2(h2(T, bitmap), R)`
//! and its leaf in a certificate tree is `h2(C, rc)`, `rc` the padded roster's commitment.
//!
//! A TFC is certified twice, by two authors who may pick different quorums: by its child TFC's
//! parent link, and by the fat pointer of each PoW block that names it. So there are two trees,
//! each with its own running proof by the same step circuit ([Tree]):
//! - The TFC tree. Leaf `i` is the certificate of BFT height `i + 1` as height `i + 2`'s parent
//!   link names it, which is also the certificate a peer serves for that height.
//! - The PoW tree. Leaf 0 is a fixed marker certificate ([pow_marker_leaf]), so that neither
//!   tree's proof passes as the other's. Then one leaf per final PoW block whose fat pointer
//!   differs from its parent block's ([adds_pow_leaf]), in block order. Only final blocks are
//!   proven, so the tree never rewinds.
//!
//! A proof of the first `n` leaves of a tree, checked once, lets a node take certificates without
//! signatures: it recomputes each leaf from what it has validated and compares it with the leaf
//! the proof covers, by position in the TFC tree ([certificate_is_valid]), and, for a PoW block's
//! pointer, also by membership in the PoW tree ([pow_pointer_is_valid]).
//!
//! Every certificate is proven by one fixed circuit, so the seat count is fixed for the network:
//! its `active_roster_max_n`, with empty seats past the roster's members.
//!
//! Each seat also signs the precommit with BLINCS-128, which the Epoch quorum circuit of
//! `crosslink_zkp_epoch` proves (`crosslink_zkp/EPOCH_PORT.md`). The certificate commits to those
//! signatures by `r_b`, their BLAKE3 Merkle root, and may carry one Epoch aggregate proof in their
//! place. Aggregates exist only at the circuit's four seats.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};

use crosslink_zkp::cert::{commitment_of, roster_commitment, seat_leaves, seat_message, seat_root, tree_leaf};
use crosslink_zkp::circuit::{self, Ivc, StepWitness};
use crosslink_zkp::hash::{f_from_bytes, f_from_hash, f_to_bytes, sha, F};
use crosslink_zkp::lms::{self, SecretKey, Signature};
use crosslink_zkp::tree::CertTree;
pub use crosslink_zkp_epoch::{self as epoch, blincs};
use zcash_primitives::bft::{
    BftHeight64, FatPointerToTFC, PubKeyID, VoteNamespace, ZkCertificate, ZkEntry, ZK_BLINCS_SIGNATURE_BYTES, ZK_SEATS_MAX,
    ZK_SIGNATURE_BYTES,
};

use super::bft::VotingRoster;

/// A proof of the first `n` leaves of one [Tree], with the `n` leaves it covers.
pub const PACKET_TYPE_ZKP_PROOF: u8 = 0x47;
/// Most leaves one proof message may carry.
pub const PROOF_LEAVES_MAX: u64 = 1 << 16;
/// Most bytes of compressed proof one message may carry.
pub const PROOF_BYTES_MAX: usize = 1 << 20;

/// One-time keys a stand-in key holds: `2^KEY_HEIGHT`.
const KEY_HEIGHT: usize = 6;

static ENABLED: AtomicBool = AtomicBool::new(false);
static SEATS: AtomicUsize = AtomicUsize::new(0);

/// Lets this node take hash-based certificates, proven by a circuit of `seats` seats.
pub fn enable(seats: usize) {
    assert!((1..=ZK_SEATS_MAX).contains(&seats));
    SEATS.store(seats, Ordering::SeqCst);
    ENABLED.store(true, Ordering::SeqCst);
}

/// The circuit's seat count, if this node takes hash-based certificates.
pub fn seats() -> Option<usize> {
    ENABLED.load(Ordering::SeqCst).then(|| SEATS.load(Ordering::SeqCst))
}

static KEYS: LazyLock<Mutex<HashMap<[u8; 32], Arc<SecretKey>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The hash-based key that signs for the finalizer `pub_key`.
///
/// @Temporary: Derived from the public key alone, so anyone can sign for anyone, until finalizers
/// bond their hash-based public key (the first 32 bytes of `FinalizerAddress`) and tenderlink signs
/// precommits with it. Nothing outside regtest takes these certificates; see [enable].
pub fn signing_key(pub_key: &PubKeyID) -> Arc<SecretKey> {
    let mut keys = KEYS.lock().unwrap();
    keys.entry(pub_key.0)
        .or_insert_with(|| Arc::new(lms::keygen(sha(&[b"crosslink-zkp-stand-in-key", &pub_key.0]), KEY_HEIGHT)))
        .clone()
}

pub fn public_key(pub_key: &PubKeyID) -> F {
    signing_key(pub_key).public
}

/// `T`: what every signer of a certificate shares.
pub fn vote_digest(template: &[u8; 44], namespace: &VoteNamespace) -> F {
    f_from_hash(&namespace.0, template)
}

static BLINCS_KEYS: LazyLock<Mutex<HashMap<[u8; 32], Arc<blincs::SigningKey>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The BLINCS key that signs for the finalizer `pub_key`.
///
/// @Temporary: Like [signing_key], derived from the public key alone (BLAKE3 `derive_key` to the
/// 64-byte seed), so anyone can sign for anyone; only regtest takes these certificates.
pub fn blincs_key(pub_key: &PubKeyID) -> Arc<blincs::SigningKey> {
    if let Some(key) = BLINCS_KEYS.lock().unwrap().get(&pub_key.0) {
        return key.clone();
    }
    // Made outside the lock: key generation runs on rayon, whose workers may come back here.
    let mut seed = [0u8; 64];
    blake3::Hasher::new_derive_key("crosslink zkp stand-in BLINCS key 2026-12-18").update(&pub_key.0).finalize_xof().fill(&mut seed);
    let key = Arc::new(blincs::SigningKey::from_seed(&seed));
    BLINCS_KEYS.lock().unwrap().entry(pub_key.0).or_insert(key).clone()
}

/// `T_b`: what every BLINCS signer of a certificate shares, from the same namespace and 44
/// template bytes as `T`.
pub fn blincs_identity(template: &[u8; 44], namespace: &VoteNamespace) -> [u8; 32] {
    let value_id: [u8; 32] = template[..32].try_into().unwrap();
    let height = u64::from_le_bytes(template[32..40].try_into().unwrap());
    let round = u32::from_le_bytes(template[40..44].try_into().unwrap());
    epoch::identity_digest(&namespace.0, &value_id, height, round)
}

/// The BLINCS signature of the finalizer `pub_key` over its seat's message for `identity`.
pub fn blincs_sign(pub_key: &PubKeyID, identity: &[u8; 32]) -> Vec<u8> {
    let key = blincs_key(pub_key);
    let msg = epoch::seat_message(identity, &key.public());
    key.sign(&msg, &blake3::derive_key("crosslink zkp stand-in BLINCS randomizer 2026-12-18", &msg))
}

/// `r_b`: the Merkle root over `seats` seats of the BLINCS signatures in `sigs`, by seat.
pub fn blincs_root(seats: usize, sigs: &[(u16, &[u8])]) -> [u8; 32] {
    let mut leaves: Vec<Option<&[u8]>> = vec![None; seats];
    for &(j, sig) in sigs {
        leaves[usize::from(j)] = Some(sig);
    }
    epoch::seat_root_of(&leaves)
}

/// The roster as the Epoch circuit takes it: the seats of [roster_fields] in the same order, with
/// their BLINCS keys and stakes, empty seats zero key and zero stake.
pub fn epoch_roster(voting: &VotingRoster) -> Option<epoch::Roster> {
    if voting.roster.len() > epoch::SEATS {
        return None;
    }
    let mut roster = [epoch::Seat { pk: [0; blincs::PK_BYTES], stake: 0 }; epoch::SEATS];
    for (seat, member) in roster.iter_mut().zip(&voting.roster) {
        *seat = epoch::Seat { pk: blincs_key(&member.pub_key).public(), stake: member.stake };
    }
    Some(roster)
}

/// Names the exported Epoch quorum circuit, `crosslink_zkp_epoch/circuits/quorum.iwk` (made by
/// that crate's `export.sh`). Without it this node refuses aggregate proofs.
pub const EPOCH_CIRCUIT_VAR: &str = "CROSSLINK_ZKP_EPOCH_CIRCUIT";

static EPOCH_CIRCUIT: LazyLock<Option<epoch::Circuit>> = LazyLock::new(|| {
    let Ok(path) = std::env::var(EPOCH_CIRCUIT_VAR) else {
        tracing::warn!("{EPOCH_CIRCUIT_VAR} is unset, so aggregate proofs are refused");
        return None;
    };
    let started = std::time::Instant::now();
    match epoch::Circuit::quorum(&path) {
        Ok(circuit) => {
            tracing::info!(%path, elapsed = ?started.elapsed(), "loaded the Epoch quorum circuit");
            Some(circuit)
        }
        Err(error) => {
            tracing::warn!(%path, %error,"no Epoch quorum circuit, so aggregate proofs are refused");
            None
        }
    }
});

/// The Epoch quorum circuit, loaded from [EPOCH_CIRCUIT_VAR] on first use.
pub fn epoch_circuit() -> Option<&'static epoch::Circuit> {
    EPOCH_CIRCUIT.as_ref()
}

/// The public input of `fat_pointer`'s aggregate proof, built from this node's own roster and the
/// certificate's template, bitmap and `r_b`: nothing else is taken from the message.
fn aggregate_statement(fat_pointer: &FatPointerToTFC, zk: &ZkCertificate, voting: &VotingRoster) -> Option<epoch::Statement> {
    if seats() != Some(epoch::SEATS) || zk.bitmap >> epoch::SEATS != 0 {
        return None;
    }
    let roster = epoch_roster(voting)?;
    let identity = blincs_identity(&fat_pointer.vote_for_block_without_finalizer_public_key, &voting.vote_namespace);
    let bitmap = zk.bitmap as u8;
    Some(epoch::Statement {
        roster: epoch::roster_commitment(&roster),
        identity,
        bitmap,
        commitment: epoch::commitment(&identity, bitmap, &zk.r_b),
    })
}

/// `fat_pointer`, a hash-based certificate with its signatures, with an Epoch aggregate proof of its
/// BLINCS signatures in their place. Proves in the current rayon pool.
pub fn aggregate_certificate(circuit: &epoch::Circuit, fat_pointer: &FatPointerToTFC, voting: &VotingRoster) -> Result<FatPointerToTFC, String> {
    let roster = epoch_roster(voting).ok_or("the roster has more seats than the Epoch circuit")?;
    aggregate_certificate_under(circuit, fat_pointer, voting, &roster)
}

/// As [aggregate_certificate], proven against `roster` in place of the one `voting` gives.
pub fn aggregate_certificate_under(
    circuit: &epoch::Circuit,
    fat_pointer: &FatPointerToTFC,
    voting: &VotingRoster,
    roster: &epoch::Roster,
) -> Result<FatPointerToTFC, String> {
    let zk = fat_pointer.zk.as_ref().ok_or("not a hash-based certificate")?;
    let entries = zk.entries.as_ref().ok_or("the certificate carries no signatures")?;
    if zk.bitmap >> epoch::SEATS != 0 {
        return Err("the bitmap names a seat past the Epoch circuit's".into());
    }
    let mut sigs: [Vec<u8>; epoch::SEATS] = std::array::from_fn(|_| vec![0u8; ZK_BLINCS_SIGNATURE_BYTES]);
    for entry in entries {
        *sigs.get_mut(usize::from(entry.index)).ok_or("an entry's seat is past the Epoch circuit's")? = entry.blincs.clone();
    }
    let identity = blincs_identity(&fat_pointer.vote_for_block_without_finalizer_public_key, &voting.vote_namespace);
    let statement = epoch::Statement::new(roster, &identity, zk.bitmap as u8, &sigs);
    let proof = circuit.prove(&statement, &epoch::witness(roster, &identity, &sigs))?;
    let mut out = fat_pointer.clone();
    let zk = out.zk.as_mut().unwrap();
    zk.entries = None;
    zk.aggregate = Some(proof);
    Ok(out)
}

/// The roster's keys and stakes, padded with empty seats to `seats`.
pub fn roster_fields(voting: &VotingRoster, seats: usize) -> Option<(Vec<F>, Vec<u64>)> {
    if voting.roster.len() > seats {
        return None;
    }
    let mut pks: Vec<F> = voting.roster.iter().map(|member| public_key(&member.pub_key)).collect();
    let mut stakes: Vec<u64> = voting.roster.iter().map(|member| member.stake).collect();
    pks.resize(seats, F::from(0u64));
    stakes.resize(seats, 0);
    Some((pks, stakes))
}

/// A certificate for `template` signed with both schemes by the roster seats in `signers`,
/// increasing.
pub fn sign_certificate(template: [u8; 44], voting: &VotingRoster, signers: &[usize], seats: usize) -> FatPointerToTFC {
    let t = vote_digest(&template, &voting.vote_namespace);
    let t_b = blincs_identity(&template, &voting.vote_namespace);
    let height = u64::from_le_bytes(template[32..40].try_into().unwrap());
    let mut sigs: Vec<(u16, Signature)> = Vec::new();
    let mut blincs_sigs: Vec<Vec<u8>> = Vec::new();
    for &j in signers {
        let key = signing_key(&voting.roster[j].pub_key);
        // Each height signs with its own one-time key, so signing never runs a shared key down.
        let key = (*key).clone();
        key.skip_to((height % u64::from(key.capacity())) as u32);
        sigs.push((j as u16, key.sign(&seat_message(t, key.public))));
        blincs_sigs.push(blincs_sign(&voting.roster[j].pub_key, &t_b));
    }
    let r = seat_root(&seat_leaves(seats, &sigs));
    let r_b = blincs_root(seats, &sigs.iter().zip(&blincs_sigs).map(|((j, _), b)| (*j, &b[..])).collect::<Vec<_>>());
    let bitmap = sigs.iter().fold(0u16, |bits, (j, _)| bits | 1u16 << *j);
    let entries = sigs
        .into_iter()
        .zip(blincs_sigs)
        .map(|((index, sig), blincs)| ZkEntry { index, signature: sig.to_bytes(), blincs })
        .collect();
    FatPointerToTFC {
        vote_for_block_without_finalizer_public_key: template,
        signatures: Vec::new(),
        zk: Some(ZkCertificate { bitmap, r: f_to_bytes(&r), r_b, entries: Some(entries), aggregate: None }),
    }
}

/// The signed stake, if the bitmap names only staked members and is a minimal quorum by both the
/// height's rule and the circuit's (`3 * signed > 2 * total`): dropping any signer loses it.
pub fn quorum(bitmap: u16, voting: &VotingRoster) -> Option<u128> {
    let n = voting.roster.len();
    if n == 0 || n > ZK_SEATS_MAX || (n < 16 && bitmap >> n != 0) {
        return None;
    }
    let total: u128 = voting.roster.iter().map(|member| u128::from(member.stake)).sum();
    let mut signed: u128 = 0;
    for (j, member) in voting.roster.iter().enumerate() {
        if bitmap >> j & 1 == 1 {
            if member.stake == 0 {
                return None;
            }
            signed += u128::from(member.stake);
        }
    }
    let threshold = u128::from(tenderlink::decision_threshold(u64::try_from(total).ok()?, voting.strict_quorum));
    let is_quorum = |s: u128| 3 * s > 2 * total && s >= threshold;
    if !is_quorum(signed) {
        return None;
    }
    for (j, member) in voting.roster.iter().enumerate() {
        if bitmap >> j & 1 == 1 && is_quorum(signed - u128::from(member.stake)) {
            return None;
        }
    }
    Some(signed)
}

fn decode_entries(entries: &[ZkEntry], bitmap: u16, seats: usize) -> Option<Vec<(u16, Signature)>> {
    let mut sigs = Vec::with_capacity(entries.len());
    let mut bits = 0u16;
    let mut next = 0usize;
    for entry in entries {
        let j = usize::from(entry.index);
        if j < next || j >= seats || entry.signature.len() != ZK_SIGNATURE_BYTES || entry.blincs.len() != ZK_BLINCS_SIGNATURE_BYTES {
            return None;
        }
        bits |= 1 << j;
        next = j + 1;
        sigs.push((entry.index, Signature::from_bytes(&entry.signature)?));
    }
    (bits == bitmap).then_some(sigs)
}

/// The certificate tree leaf of `fat_pointer` under `voting`, from its bitmap and `R` alone.
pub fn leaf_of(fat_pointer: &FatPointerToTFC, voting: &VotingRoster, seats: usize) -> Option<F> {
    let zk = fat_pointer.zk.as_ref()?;
    let (pks, stakes) = roster_fields(voting, seats)?;
    let t = vote_digest(&fat_pointer.vote_for_block_without_finalizer_public_key, &voting.vote_namespace);
    let r = f_from_bytes(&zk.r)?;
    Some(tree_leaf(commitment_of(t, zk.bitmap, r), roster_commitment(&pks, &stakes)))
}

/// The certificate tree a proof covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tree {
    /// Leaf `i`: the certificate of BFT height `i + 1` as height `i + 2`'s parent link names it.
    Tfc = 0,
    /// Leaf 0: [pow_marker_leaf]. Then one leaf per final PoW block whose fat pointer differs from
    /// its parent block's, in block order.
    Pow = 1,
}

impl Tree {
    pub fn from_byte(b: u8) -> Option<Tree> {
        match b {
            0 => Some(Tree::Tfc),
            1 => Some(Tree::Pow),
            _ => None,
        }
    }
}

struct Proven {
    seats: usize,
    leaves: Vec<F>,
    /// `leaves` as bytes, for membership.
    set: HashSet<[u8; 32]>,
}

static PROVEN: [RwLock<Option<Proven>>; 2] = [RwLock::new(None), RwLock::new(None)];

/// How many leaves of `tree` the proof this node holds covers.
pub fn proven_len(tree: Tree) -> u64 {
    PROVEN[tree as usize].read().unwrap().as_ref().map_or(0, |p| p.leaves.len() as u64)
}

/// The stand-in key that signs the PoW tree's marker certificate. Anyone can derive it: the marker
/// proves nothing about the chain, it only tells the two trees' proofs apart.
fn pow_marker_witness(seats: usize) -> StepWitness {
    let key = lms::keygen(sha(&[b"crosslink-zkp-pow-tree-marker-key"]), KEY_HEIGHT);
    let t = f_from_hash(b"crosslink-zkp-pow-tree-marker", &[]);
    let mut w = StepWitness::dummy(seats);
    w.t = t;
    w.pks[0] = key.public;
    w.stakes[0] = 1;
    w.signed[0] = true;
    w.sigs[0] = key.sign(&seat_message(t, key.public));
    w
}

/// The PoW tree's first leaf at `seats` seats: a one-seat certificate of a fixed message, which no
/// TFC tree leaf can equal, since every TFC tree leaf is a certificate of a precommit template.
pub fn pow_marker_leaf(seats: usize) -> F {
    static LEAVES: LazyLock<Mutex<HashMap<usize, F>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
    if let Some(leaf) = LEAVES.lock().unwrap().get(&seats) {
        return *leaf;
    }
    // Made outside the lock, as in [blincs_key]: key generation runs on rayon.
    let leaf = pow_marker_witness(seats).leaf();
    *LEAVES.lock().unwrap().entry(seats).or_insert(leaf)
}

/// The committed form of `fat_pointer`: what its hashes cover, never its signatures or aggregate.
fn committed_bytes(fat_pointer: &FatPointerToTFC) -> Vec<u8> {
    let mut out = Vec::new();
    fat_pointer.write_committed(&mut out).expect("writing to a Vec does not fail");
    out
}

/// Whether a final PoW block carrying `pointer` adds a leaf to the PoW tree, its parent block
/// carrying `parent`: `pointer` is a hash-based certificate whose committed form (precommit
/// template, bitmap, `R`, `r_b`) differs from `parent`'s. Stripping either changes nothing.
pub fn adds_pow_leaf(parent: &FatPointerToTFC, pointer: &FatPointerToTFC) -> bool {
    pointer.zk.is_some() && committed_bytes(parent) != committed_bytes(pointer)
}

/// Whether `fat_pointer`, a hash-based certificate, certifies the block it names at `bft_height`
/// under `voting`. With signatures: each of both schemes verifies over its seat's message, and they
/// hash to `R` and `r_b`. With an aggregate: it verifies for the public input this node builds.
/// With neither: the TFC tree proof this node checked holds the certificate's leaf at
/// `bft_height - 1`. The caller has checked the precommit template's height and kind.
pub fn certificate_is_valid(fat_pointer: &FatPointerToTFC, zk: &ZkCertificate, bft_height: BftHeight64, voting: &VotingRoster) -> bool {
    is_valid(fat_pointer, zk, bft_height, voting, false)
}

/// As [certificate_is_valid], for the fat pointer a PoW block carries: without signatures or an
/// aggregate it is also valid if the PoW tree proof this node checked holds its leaf anywhere.
/// The leaf hashes the TFC id, BFT height, round, bitmap, `R` and the roster commitment this node
/// computes itself, so membership alone means a quorum of that roster signed that template.
pub fn pow_pointer_is_valid(fat_pointer: &FatPointerToTFC, zk: &ZkCertificate, bft_height: BftHeight64, voting: &VotingRoster) -> bool {
    is_valid(fat_pointer, zk, bft_height, voting, true)
}

fn is_valid(fat_pointer: &FatPointerToTFC, zk: &ZkCertificate, bft_height: BftHeight64, voting: &VotingRoster, pow: bool) -> bool {
    let Some(seats) = seats() else { return false };
    if !fat_pointer.signatures.is_empty() || quorum(zk.bitmap, voting).is_none() {
        return false;
    }
    let Some(r) = f_from_bytes(&zk.r) else { return false };
    match (&zk.entries, &zk.aggregate) {
        (Some(_), Some(_)) => false,
        (Some(entries), None) => {
            let Some(sigs) = decode_entries(entries, zk.bitmap, seats) else { return false };
            let Some((pks, _)) = roster_fields(voting, seats) else { return false };
            let template = &fat_pointer.vote_for_block_without_finalizer_public_key;
            let t = vote_digest(template, &voting.vote_namespace);
            let winternitz = sigs.iter().all(|(j, sig)| {
                let pk = pks[usize::from(*j)];
                lms::verify(&pk, &seat_message(t, pk), sig)
            }) && seat_root(&seat_leaves(seats, &sigs)) == r;
            if !winternitz {
                return false;
            }
            let t_b = blincs_identity(template, &voting.vote_namespace);
            let blincs_sigs: Vec<(u16, &[u8])> = entries.iter().map(|entry| (entry.index, &entry.blincs[..])).collect();
            blincs_sigs.iter().all(|&(j, sig)| {
                let pk = blincs_key(&voting.roster[usize::from(j)].pub_key).public();
                blincs::verify(&pk, &epoch::seat_message(&t_b, &pk), sig)
            }) && blincs_root(seats, &blincs_sigs) == zk.r_b
        }
        (None, Some(proof)) => {
            let Some(statement) = aggregate_statement(fat_pointer, zk, voting) else { return false };
            let Some(circuit) = epoch_circuit() else { return false };
            circuit.verify(&statement, proof).is_ok()
        }
        (None, None) => {
            let Some(leaf) = leaf_of(fat_pointer, voting, seats) else { return false };
            let by_tfc = bft_height.0.checked_sub(1).is_some_and(|index| {
                let proven = PROVEN[Tree::Tfc as usize].read().unwrap();
                proven.as_ref().is_some_and(|p| p.seats == seats && p.leaves.get(index as usize) == Some(&leaf))
            });
            by_tfc || pow && {
                let proven = PROVEN[Tree::Pow as usize].read().unwrap();
                proven.as_ref().is_some_and(|p| p.seats == seats && p.set.contains(&f_to_bytes(&leaf)))
            }
        }
    }
}

/// What the circuit takes to prove `fat_pointer`, a hash-based certificate with its signatures.
pub fn step_witness(fat_pointer: &FatPointerToTFC, voting: &VotingRoster, seats: usize) -> Option<StepWitness> {
    let zk = fat_pointer.zk.as_ref()?;
    let sigs = decode_entries(zk.entries.as_ref()?, zk.bitmap, seats)?;
    let (pks, stakes) = roster_fields(voting, seats)?;
    let mut w = StepWitness::dummy(seats);
    w.t = vote_digest(&fat_pointer.vote_for_block_without_finalizer_public_key, &voting.vote_namespace);
    w.pks = pks;
    w.stakes = stakes;
    for (j, sig) in sigs {
        w.signed[usize::from(j)] = true;
        w.sigs[usize::from(j)] = sig;
    }
    Some(w)
}

/// Extends one tree's recursive proof by one certificate at a time. A PoW tree prover proves the
/// marker before its first certificate.
pub struct Prover {
    pub tree: Tree,
    pub seats: usize,
    ivc: Option<Ivc>,
    pub leaves: Vec<F>,
}

impl Prover {
    pub fn new(tree: Tree, seats: usize) -> Self {
        Prover { tree, seats, ivc: None, leaves: Vec::new() }
    }

    pub fn prove(&mut self, w: &StepWitness) -> Result<(), String> {
        if w.seats() != self.seats {
            return Err("the witness has another seat count".into());
        }
        if self.tree == Tree::Pow && self.ivc.is_none() {
            self.step(&pow_marker_witness(self.seats))?;
        }
        self.step(w)
    }

    fn step(&mut self, w: &StepWitness) -> Result<(), String> {
        match &mut self.ivc {
            Some(ivc) => circuit::ivc_step(ivc, w)?,
            None => self.ivc = Some(circuit::ivc_new(w)?),
        }
        self.leaves.push(w.leaf());
        Ok(())
    }

    /// Feeds a PoW tree prover the next final PoW block, which carries `pointer` under `voting`,
    /// its parent block carrying `parent`. Whether it added a leaf; an error if it should have and
    /// `pointer` carries no signatures to prove.
    pub fn prove_pow_block(&mut self, parent: &FatPointerToTFC, pointer: &FatPointerToTFC, voting: &VotingRoster) -> Result<bool, String> {
        if self.tree != Tree::Pow {
            return Err("not a PoW tree prover".into());
        }
        if !adds_pow_leaf(parent, pointer) {
            return Ok(false);
        }
        let w = step_witness(pointer, voting, self.seats).ok_or("the pointer carries no signatures to prove")?;
        self.prove(&w)?;
        Ok(true)
    }

    /// The compressed proof of every leaf proven so far, as a proof message.
    pub fn proof_packet(&self) -> Result<Vec<u8>, String> {
        let ivc = self.ivc.as_ref().ok_or("nothing proven")?;
        let bytes = circuit::compress(ivc, self.seats)?;
        Ok(proof_packet(self.tree, self.seats, &bytes, &self.leaves))
    }
}

/// The proof message: type, tree, leaf count `n`, seat count, proof length, proof, `n` leaves.
pub fn proof_packet(tree: Tree, seats: usize, proof: &[u8], leaves: &[F]) -> Vec<u8> {
    let mut out = vec![PACKET_TYPE_ZKP_PROOF, tree as u8];
    out.extend_from_slice(&(leaves.len() as u64).to_le_bytes());
    out.extend_from_slice(&(seats as u16).to_le_bytes());
    out.extend_from_slice(&(proof.len() as u32).to_le_bytes());
    out.extend_from_slice(proof);
    for leaf in leaves {
        out.extend_from_slice(&f_to_bytes(leaf));
    }
    out
}

/// `(tree, seats, proof, leaves)` from a proof message after its type byte.
pub fn read_proof(body: &[u8]) -> Option<(Tree, usize, Vec<u8>, Vec<F>)> {
    let mut r = super::bft_sync::Reader(body);
    let tree = Tree::from_byte(r.take(1)?[0])?;
    let n = r.u64()?;
    let seats = usize::from(r.u16()?);
    let len = r.u32()? as usize;
    if n == 0 || n > PROOF_LEAVES_MAX || len > PROOF_BYTES_MAX || seats == 0 || seats > ZK_SEATS_MAX {
        return None;
    }
    let proof = r.take(len)?.to_vec();
    let mut leaves = Vec::with_capacity(n as usize);
    for _ in 0..n {
        leaves.push(f_from_bytes(r.take(32)?)?);
    }
    r.0.is_empty().then_some((tree, seats, proof, leaves))
}

/// Checks a proof message and, if it covers more of its tree than the proof held for that tree,
/// keeps its leaves. Returns the tree and how many of its leaves this node now holds. A proof whose
/// leaves disagree with those already held for its tree is refused: both cannot be the chain's.
/// A PoW tree proof starts with [pow_marker_leaf] and a TFC tree proof does not, so neither
/// passes as the other.
pub fn accept_proof(body: &[u8]) -> Result<(Tree, u64), &'static str> {
    let Some(seats) = seats() else { return Err("this node takes no hash-based certificates") };
    let (tree, their_seats, proof, leaves) = read_proof(body).ok_or("malformed proof message")?;
    if their_seats != seats {
        return Err("the proof is for another seat count");
    }
    if (leaves[0] == pow_marker_leaf(seats)) != (tree == Tree::Pow) {
        return Err("the proof is for the other tree");
    }
    let n = leaves.len() as u64;
    {
        // Checked again below, after the proof: the cheap refusals come before verifying it.
        let proven = PROVEN[tree as usize].read().unwrap();
        if let Some(held) = proven.as_ref() {
            if held.leaves.len() >= leaves.len() {
                return Ok((tree, held.leaves.len() as u64));
            }
            if held.leaves[..] != leaves[..held.leaves.len()] {
                return Err("the proof's leaves disagree with the proof held");
            }
        }
    }
    let root = CertTree::from_leaves(&leaves).root_as_of(n);
    if circuit::verify_compressed(&proof, seats, n) != Some(root) {
        return Err("the proof does not verify for these leaves");
    }
    let mut proven = PROVEN[tree as usize].write().unwrap();
    if let Some(held) = proven.as_ref() {
        // Another peer's proof may have been taken since `held` was read.
        if held.leaves.len() >= leaves.len() {
            return Ok((tree, held.leaves.len() as u64));
        }
        if held.leaves[..] != leaves[..held.leaves.len()] {
            return Err("the proof's leaves disagree with the proof held");
        }
    }
    let set = leaves.iter().map(f_to_bytes).collect();
    *proven = Some(Proven { seats, leaves, set });
    Ok((tree, n))
}

#[cfg(test)]
pub(crate) fn forget_proof() {
    for proven in &PROVEN {
        *proven.write().unwrap() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tenderlink::SortedRosterMember;
    use zcash_primitives::bft::{FatPointerToTFC, TFCHash};

    /// A small generator, seeded from the clock unless `ZKP_SEED` is set, printed so a run replays.
    /// Roster keys come from a pool of its first few draws, since each new key costs a BLINCS key.
    struct Rng(u64, Vec<[u8; 32]>);

    const KEY_POOL: usize = 8;

    impl Rng {
        fn new() -> Self {
            let seed = std::env::var("ZKP_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| {
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64
            });
            println!("ZKP_SEED={seed}");
            let mut rng = Rng(seed, Vec::new());
            rng.1 = (0..KEY_POOL).map(|_| rng.bytes32()).collect();
            rng
        }

        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }

        fn bytes32(&mut self) -> [u8; 32] {
            let mut out = [0u8; 32];
            for chunk in out.chunks_mut(8) {
                chunk.copy_from_slice(&self.next().to_le_bytes());
            }
            out
        }

        fn junk(&mut self, n: usize) -> Vec<u8> {
            (0..n).map(|_| self.next() as u8).collect()
        }
    }

    const SEATS: usize = 4;

    fn roster(rng: &mut Rng, members: usize) -> VotingRoster {
        let mut pool: Vec<usize> = (0..KEY_POOL).collect();
        let mut roster: Vec<SortedRosterMember> = (0..members)
            .map(|_| {
                let pick = rng.below(pool.len() as u64) as usize;
                let key = rng.1[pool.swap_remove(pick)];
                SortedRosterMember { pub_key: PubKeyID(key), stake: 1 + rng.below(1000), cumulative_stake: 0 }
            })
            .collect();
        roster.sort_by_key(|m| std::cmp::Reverse((m.stake, m.pub_key)));
        let mut namespace = [0u8; 32];
        namespace[..8].copy_from_slice(&rng.next().to_le_bytes());
        VotingRoster { roster, vote_namespace: VoteNamespace(namespace), strict_quorum: rng.below(2) == 0 }
    }

    fn random_roster(rng: &mut Rng) -> VotingRoster {
        let members = 1 + rng.below(SEATS as u64) as usize;
        roster(rng, members)
    }

    /// A minimal quorum of `voting`, made by adding seats in a random order until the stake is a
    /// quorum, then dropping any seat the quorum does not need.
    fn minimal_signers(rng: &mut Rng, voting: &VotingRoster) -> Vec<usize> {
        let n = voting.roster.len();
        let mut order: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            order.swap(i, rng.below(i as u64 + 1) as usize);
        }
        let mut bitmap = 0u16;
        for &j in &order {
            bitmap |= 1 << j;
            if quorum_any(bitmap, voting) {
                break;
            }
        }
        for &j in &order {
            if bitmap >> j & 1 == 1 && quorum_any(bitmap & !(1 << j), voting) {
                bitmap &= !(1 << j);
            }
        }
        (0..n).filter(|j| bitmap >> j & 1 == 1).collect()
    }

    fn quorum_any(bitmap: u16, voting: &VotingRoster) -> bool {
        let total: u128 = voting.roster.iter().map(|m| u128::from(m.stake)).sum();
        let signed: u128 = voting.roster.iter().enumerate().filter(|(j, _)| bitmap >> j & 1 == 1).map(|(_, m)| u128::from(m.stake)).sum();
        3 * signed > 2 * total && signed >= u128::from(tenderlink::decision_threshold(total as u64, voting.strict_quorum))
    }

    fn template(rng: &mut Rng, height: u64) -> [u8; 44] {
        let unsigned = FatPointerToTFC::from_parts(TFCHash([rng.next() as u8; 32]), BftHeight64(height), rng.below(4) as u32, &[]);
        unsigned.vote_for_block_without_finalizer_public_key
    }

    /// Lengths at which to cut `n` bytes: every one for a short message, else both ends and a
    /// random sample between.
    fn cuts(rng: &mut Rng, n: usize) -> Vec<usize> {
        if n <= 8192 {
            return (0..n).collect();
        }
        let mut out: Vec<usize> = (0..256).chain(n - 256..n).collect();
        out.extend((0..512).map(|_| rng.below(n as u64) as usize));
        out
    }

    /// Every hash-based certificate reads back as written in each of its three forms (with
    /// signatures, with an aggregate, stripped), any truncation of it is refused, and its committed
    /// bytes are the same in all three. Both signatures and an aggregate together is refused, as is
    /// an aggregate longer than the cap.
    #[test]
    fn zk_certificates_round_trip_in_three_forms_with_the_same_committed_bytes() {
        enable(SEATS);
        let mut rng = Rng::new();
        for _ in 0..16 {
            let voting = random_roster(&mut rng);
            let height = 1 + rng.below(1000);
            let signers = minimal_signers(&mut rng, &voting);
            let full = sign_certificate(template(&mut rng, height), &voting, &signers, SEATS);
            let stripped = full.stripped();
            let mut aggregated = stripped.clone();
            let len = match rng.below(4) {
                0 => 0,
                1 => zcash_primitives::bft::ZK_AGGREGATE_BYTES_MAX,
                _ => rng.below(100_000) as usize,
            };
            aggregated.zk.as_mut().unwrap().aggregate = Some(rng.junk(len));
            for fp in [&full, &aggregated, &stripped] {
                let bytes = fp.to_bytes();
                assert_eq!(FatPointerToTFC::try_from_bytes(&bytes).as_ref(), Some(fp));
                for cut in cuts(&mut rng, bytes.len()) {
                    assert!(FatPointerToTFC::try_from_bytes(&bytes[..cut]).is_none());
                }
            }
            let committed = |fp: &FatPointerToTFC| {
                let mut out = Vec::new();
                fp.write_committed(&mut out).unwrap();
                out
            };
            assert_eq!(committed(&full), committed(&stripped));
            assert_eq!(committed(&aggregated), committed(&stripped));
            assert!(full.to_bytes().len() > stripped.to_bytes().len());

            let mut both = full.clone();
            let n = 1 + rng.below(1000) as usize;
            both.zk.as_mut().unwrap().aggregate = Some(rng.junk(n));
            assert!(FatPointerToTFC::try_from_bytes(&both.to_bytes()).is_none());
            let mut too_long = aggregated.to_bytes();
            let at = 44 + 2 + 2 + 32 + 32;
            too_long[at..at + 4].copy_from_slice(&(zcash_primitives::bft::ZK_AGGREGATE_BYTES_MAX as u32 + 1).to_le_bytes());
            assert!(FatPointerToTFC::try_from_bytes(&too_long).is_none());

            // At the Epoch circuit's four seats, r_b is the circuit's own seat root.
            let zk = full.zk.as_ref().unwrap();
            let mut sigs: [Vec<u8>; epoch::SEATS] = std::array::from_fn(|_| rng.junk(ZK_BLINCS_SIGNATURE_BYTES));
            for entry in zk.entries.as_ref().unwrap() {
                sigs[usize::from(entry.index)] = entry.blincs.clone();
            }
            assert_eq!(epoch::seat_root(zk.bitmap as u8, &sigs), zk.r_b);
        }
    }

    /// A certificate with its signatures is valid; changing any one part of it alone, or the
    /// roster it is checked under, makes it invalid.
    #[test]
    fn a_zk_certificate_is_refused_for_each_defect_alone() {
        enable(SEATS);
        let mut rng = Rng::new();
        for _ in 0..12 {
            let voting = random_roster(&mut rng);
            let height = 1 + rng.below(1000);
            let signers = minimal_signers(&mut rng, &voting);
            let good = sign_certificate(template(&mut rng, height), &voting, &signers, SEATS);
            let zk = good.zk.clone().unwrap();
            assert!(certificate_is_valid(&good, &zk, BftHeight64(height), &voting));

            let check = |fp: &FatPointerToTFC, voting: &VotingRoster| certificate_is_valid(fp, fp.zk.as_ref().unwrap(), BftHeight64(height), voting);
            let mut defects: Vec<(&str, FatPointerToTFC, VotingRoster)> = Vec::new();
            let with = |f: &dyn Fn(&mut ZkCertificate)| {
                let mut fp = good.clone();
                f(fp.zk.as_mut().unwrap());
                fp
            };
            let entries = zk.entries.as_ref().unwrap();
            let e = rng.below(entries.len() as u64) as usize;
            let byte = rng.below(ZK_SIGNATURE_BYTES as u64) as usize;
            defects.push(("a signature byte", with(&|z| z.entries.as_mut().unwrap()[e].signature[byte] ^= 1 << (byte % 8)), copy(&voting)));
            defects.push(("a dropped signer", with(&|z| { z.entries.as_mut().unwrap().remove(e); }), copy(&voting)));
            defects.push(("a bitmap bit", with(&|z| z.bitmap ^= 1 << rng_bit(e, SEATS)), copy(&voting)));
            defects.push(("R", with(&|z| z.r[0] ^= 1), copy(&voting)));
            if voting.roster.len() > 1 {
                let other = (usize::from(entries[e].index) + 1) % voting.roster.len();
                defects.push(("an entry's seat", with(&|z| z.entries.as_mut().unwrap()[e].index = other as u16), copy(&voting)));
            }
            let mut wrong_template = good.clone();
            wrong_template.vote_for_block_without_finalizer_public_key[0] ^= 1;
            defects.push(("the TFC id", wrong_template, copy(&voting)));
            let mut other_namespace = copy(&voting);
            other_namespace.vote_namespace.0[31] ^= 1;
            defects.push(("the namespace", good.clone(), other_namespace));
            let mut other_stake = copy(&voting);
            other_stake.roster[0].stake += 1_000_000;
            if !signers.contains(&0) {
                defects.push(("a non-signer's stake", good.clone(), other_stake));
            }
            let mut other_key = copy(&voting);
            other_key.roster[usize::from(entries[e].index)].pub_key.0[0] ^= 1;
            defects.push(("a signer's key", good.clone(), other_key));
            defects.push(("the signatures, gone with no proof", good.stripped(), copy(&voting)));

            // BLINCS: a changed signature byte, and another seat's valid signature, each with
            // r_b recomputed so that the signature check alone refuses it; then r_b alone.
            let t_b = blincs_identity(&good.vote_for_block_without_finalizer_public_key, &voting.vote_namespace);
            let with_blincs = |e: usize, sig: Vec<u8>| {
                let mut fp = good.clone();
                let zk = fp.zk.as_mut().unwrap();
                zk.entries.as_mut().unwrap()[e].blincs = sig;
                let sigs: Vec<(u16, &[u8])> = zk.entries.as_ref().unwrap().iter().map(|entry| (entry.index, &entry.blincs[..])).collect();
                zk.r_b = blincs_root(SEATS, &sigs);
                fp
            };
            let mut flipped = entries[e].blincs.clone();
            let byte = rng.below(ZK_BLINCS_SIGNATURE_BYTES as u64) as usize;
            flipped[byte] ^= 1 << (rng.below(8));
            defects.push(("a BLINCS signature byte", with_blincs(e, flipped), copy(&voting)));
            if voting.roster.len() > 1 {
                let other = (usize::from(entries[e].index) + 1 + rng.below(voting.roster.len() as u64 - 1) as usize) % voting.roster.len();
                let by_other = blincs_sign(&voting.roster[other].pub_key, &t_b);
                defects.push(("a BLINCS signature by another seat", with_blincs(e, by_other), copy(&voting)));
            }
            defects.push(("r_b", with(&|z| z.r_b[rng_bit(e, 32)] ^= 1), copy(&voting)));
            let n = 1 + rng.below(1000) as usize;
            let aggregate = rng.junk(n);
            defects.push(("signatures and an aggregate together", with(&|z| z.aggregate = Some(aggregate.clone())), copy(&voting)));
            // Junk in place of an aggregate, refused whether or not this process has a circuit.
            defects.push(("an aggregate with no circuit", with(&|z| {
                z.entries = None;
                z.aggregate = Some(aggregate.clone());
            }), copy(&voting)));
            for (what, fp, voting) in defects {
                assert!(!check(&fp, &voting), "accepted a certificate with a changed {what}");
            }
        }
    }

    fn copy(v: &VotingRoster) -> VotingRoster {
        VotingRoster { roster: v.roster.clone(), vote_namespace: VoteNamespace(v.vote_namespace.0), strict_quorum: v.strict_quorum }
    }

    fn rng_bit(e: usize, seats: usize) -> usize {
        (e * 7 + 3) % seats
    }

    /// The node's roster, sign and leaf code agree with the circuit: the witness of a signed
    /// certificate gives the leaf the node computes from its bitmap and `R` alone, and every value
    /// of the step satisfies its constraints.
    #[test]
    fn the_step_witness_gives_the_leaf_the_node_computes() {
        enable(SEATS);
        let mut rng = Rng::new();
        for _ in 0..3 {
            let voting = random_roster(&mut rng);
            let signers = minimal_signers(&mut rng, &voting);
            let height = 1 + rng.below(1000);
            let fp = sign_certificate(template(&mut rng, height), &voting, &signers, SEATS);
            let w = step_witness(&fp, &voting, SEATS).unwrap();
            assert_eq!(Some(w.leaf()), leaf_of(&fp, &voting, SEATS));
            let cs = circuit::check_step(&w, &circuit::z0()).unwrap();
            assert_eq!(cs.first_unsatisfied(), None);
        }
    }

    /// A proof of three certificates lets their stripped forms through and nothing else; a changed
    /// proof byte, a changed leaf, or a proof for another seat count is refused.
    #[test]
    fn a_proof_stands_in_for_the_signatures_it_covers_and_a_tampered_one_is_refused() {
        let _held = PROOF_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        enable(SEATS);
        forget_proof();
        let mut rng = Rng::new();
        let mut prover = Prover::new(Tree::Tfc, SEATS);
        let mut certs = Vec::new();
        for height in 1..=3u64 {
            let voting = random_roster(&mut rng);
            let signers = minimal_signers(&mut rng, &voting);
            let fp = sign_certificate(template(&mut rng, height), &voting, &signers, SEATS);
            prover.prove(&step_witness(&fp, &voting, SEATS).unwrap()).unwrap();
            certs.push((height, fp, voting));
        }
        let packet = prover.proof_packet().unwrap();
        println!("proof message {} bytes", packet.len());
        let body = &packet[1..];

        for (height, fp, voting) in &certs {
            let stripped = fp.stripped();
            assert!(!certificate_is_valid(&stripped, stripped.zk.as_ref().unwrap(), BftHeight64(*height), voting));
        }
        let mut flipped = body.to_vec();
        let at = PROOF_AT + rng.below(1000) as usize;
        flipped[at] ^= 1;
        assert!(accept_proof(&flipped).is_err(), "took a proof with byte {at} changed");
        let mut bad_leaf = body.to_vec();
        let leaf_at = body.len() - 32 * (1 + rng.below(3) as usize);
        bad_leaf[leaf_at] ^= 1;
        assert!(accept_proof(&bad_leaf).is_err(), "took a proof with a changed leaf");
        let mut other_seats = body.to_vec();
        other_seats[9] = 3;
        assert!(accept_proof(&other_seats).is_err());
        assert_eq!(proven_len(Tree::Tfc), 0);

        assert_eq!(accept_proof(body), Ok((Tree::Tfc, 3)));
        assert_eq!(proven_len(Tree::Pow), 0);
        for (height, fp, voting) in &certs {
            let stripped = fp.stripped();
            assert!(certificate_is_valid(&stripped, stripped.zk.as_ref().unwrap(), BftHeight64(*height), voting));
            // A PoW block may carry the parent link's certificate, which the TFC tree covers.
            assert!(pow_pointer_is_valid(&stripped, stripped.zk.as_ref().unwrap(), BftHeight64(*height), voting));
            // The same certificate at another height is another leaf.
            let other = if *height == 3 { 1 } else { height + 1 };
            assert!(!certificate_is_valid(&stripped, stripped.zk.as_ref().unwrap(), BftHeight64(other), voting));
            let mut changed = stripped.clone();
            changed.zk.as_mut().unwrap().r[1] ^= 1;
            assert!(!certificate_is_valid(&changed, changed.zk.as_ref().unwrap(), BftHeight64(*height), voting));
        }
        forget_proof();
    }

    /// Where the proof starts in a proof message after its type byte: tree, leaf count, seats, length.
    const PROOF_AT: usize = 1 + 8 + 2 + 4;

    /// The proven leaves are process-wide, so tests that take proofs run one at a time.
    static PROOF_TESTS: Mutex<()> = Mutex::new(());

    fn template_at(hash: [u8; 32], height: u64, round: u32) -> [u8; 44] {
        FatPointerToTFC::from_parts(TFCHash(hash), BftHeight64(height), round, &[]).vote_for_block_without_finalizer_public_key
    }

    /// A certificate of the same TFC and height as `fp` that is not `fp`: by another minimal quorum
    /// of `voting` if it has one, else by the same signers at another round.
    fn other_quorum(rng: &mut Rng, fp: &FatPointerToTFC, voting: &VotingRoster) -> FatPointerToTFC {
        let zk = fp.zk.as_ref().unwrap();
        let n = voting.roster.len();
        let others: Vec<u16> = (1..1u16 << n).filter(|&b| b != zk.bitmap && quorum(b, voting).is_some()).collect();
        let mut template = fp.vote_for_block_without_finalizer_public_key;
        let signers: Vec<usize> = if others.is_empty() {
            let round = u32::from_le_bytes(template[40..44].try_into().unwrap());
            template[40..44].copy_from_slice(&(round + 1 + rng.below(3) as u32).to_le_bytes());
            (0..n).filter(|j| zk.bitmap >> j & 1 == 1).collect()
        } else {
            let b = others[rng.below(others.len() as u64) as usize];
            (0..n).filter(|j| b >> j & 1 == 1).collect()
        };
        sign_certificate(template, voting, &signers, SEATS)
    }

    fn committed(fp: &FatPointerToTFC) -> Vec<u8> {
        let mut out = Vec::new();
        fp.write_committed(&mut out).unwrap();
        out
    }

    /// A PoW block adds a PoW tree leaf exactly when its pointer is hash-based and is another
    /// certificate than its parent's: stripping either side, or carrying an aggregate in place of
    /// signatures, never makes a repeat count; another quorum, round or height always counts.
    #[test]
    fn a_pow_leaf_is_added_only_when_the_pointer_differs_from_the_parents() {
        enable(SEATS);
        let mut rng = Rng::new();
        for _ in 0..24 {
            let voting = random_roster(&mut rng);
            let height = 1 + rng.below(1000);
            let signers = minimal_signers(&mut rng, &voting);
            let full = sign_certificate(template(&mut rng, height), &voting, &signers, SEATS);
            let mut aggregated = full.stripped();
            let n = rng.below(1000) as usize;
            aggregated.zk.as_mut().unwrap().aggregate = Some(rng.junk(n));
            let forms = [full.clone(), full.stripped(), aggregated];
            for a in &forms {
                for b in &forms {
                    assert!(!adds_pow_leaf(a, b));
                }
            }
            let other = other_quorum(&mut rng, &full, &voting);
            let mut next_height = full.vote_for_block_without_finalizer_public_key;
            next_height[32..40].copy_from_slice(&(height + 1).to_le_bytes());
            let next = sign_certificate(next_height, &voting, &signers, SEATS);
            for changed in [&other, &next] {
                for a in &forms {
                    assert!(adds_pow_leaf(a, changed));
                    assert!(adds_pow_leaf(a, &changed.stripped()));
                    assert!(adds_pow_leaf(changed, a));
                }
            }
            // Only hash-based pointers have leaves.
            let legacy = FatPointerToTFC::from_parts(TFCHash(rng.bytes32()), BftHeight64(height), 0, &[]);
            assert!(!adds_pow_leaf(&full, &legacy));
            assert!(!adds_pow_leaf(&FatPointerToTFC::null(), &FatPointerToTFC::null()));
            assert!(adds_pow_leaf(&FatPointerToTFC::null(), &full));
        }
    }

    /// A random run of final PoW blocks whose pointers repeat their parent's, name the parent's
    /// TFC by another quorum, or move on to a later TFC by its parent link's quorum or another.
    /// The TFC tree proof covers the parent links alone; a pointer by another quorum is taken
    /// without signatures only once the PoW tree proof covers its leaf. Each tree's proof is
    /// refused as the other's, and a tampered PoW proof, leaf or bitmap, or a longer PoW proof
    /// that disagrees with the one held, is refused.
    #[test]
    fn a_pow_tree_proof_stands_in_for_the_signatures_miners_chose() {
        let _held = PROOF_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        enable(SEATS);
        forget_proof();
        let mut rng = Rng::new();
        let tfc_heights = 2 + rng.below(2);
        let mut links: Vec<(FatPointerToTFC, VotingRoster)> = Vec::new();
        let mut tfc_prover = Prover::new(Tree::Tfc, SEATS);
        for height in 1..=tfc_heights {
            let voting = random_roster(&mut rng);
            let signers = minimal_signers(&mut rng, &voting);
            let fp = sign_certificate(template_at(rng.bytes32(), height, rng.below(4) as u32), &voting, &signers, SEATS);
            tfc_prover.prove(&step_witness(&fp, &voting, SEATS).unwrap()).unwrap();
            links.push((fp, voting));
        }

        // Each block: its pointer as sent (stripped for a repeat, at random), its BFT height,
        // and whether it should add a leaf.
        let mut blocks: Vec<(FatPointerToTFC, u64, bool)> = Vec::new();
        let mut cur: Option<(u64, FatPointerToTFC)> = None;
        let (mut repeats, mut others) = (0, 0);
        let count = 4 + rng.below(3);
        for i in 0.. {
            if i >= count && repeats > 0 && others > 0 {
                break;
            }
            let choice = match (&cur, i >= count) {
                (None, _) => 2,
                (Some(_), true) if repeats == 0 => 0,
                (Some(_), true) => 1,
                (Some(_), false) => rng.below(3),
            };
            let (height, full, adds) = match (choice, &cur) {
                (0, Some((h, fp))) => {
                    repeats += 1;
                    (*h, fp.clone(), false)
                }
                (2, cur_at) if cur_at.as_ref().map_or(0, |(h, _)| *h) < tfc_heights => {
                    let from = cur_at.as_ref().map_or(0, |(h, _)| *h);
                    let h = from + 1 + rng.below(tfc_heights - from);
                    let (link, voting) = &links[h as usize - 1];
                    let fp = if rng.below(2) == 0 { link.clone() } else { other_quorum(&mut rng, link, voting) };
                    (h, fp, true)
                }
                (_, Some((h, fp))) => (*h, other_quorum(&mut rng, fp, &links[*h as usize - 1].1), true),
                (_, None) => unreachable!(),
            };
            if committed(&full) != committed(&links[height as usize - 1].0) {
                others += 1;
            }
            let sent = if !adds && rng.below(2) == 0 { full.stripped() } else { full.clone() };
            blocks.push((sent, height, adds));
            cur = Some((height, full));
        }

        let mut pow_prover = Prover::new(Tree::Pow, SEATS);
        let mut parent = FatPointerToTFC::null();
        for (pointer, height, adds) in &blocks {
            let voting = &links[*height as usize - 1].1;
            assert_eq!(pow_prover.prove_pow_block(&parent, pointer, voting), Ok(*adds));
            parent = pointer.clone();
        }
        let added = blocks.iter().filter(|(_, _, adds)| *adds).count();
        assert_eq!(pow_prover.leaves.len(), 1 + added);
        assert_eq!(pow_prover.leaves[0], pow_marker_leaf(SEATS));
        println!("{} PoW blocks over {tfc_heights} TFC heights: {added} PoW leaves, {repeats} repeats, {others} by another quorum", blocks.len());

        let valid_stripped = |fp: &FatPointerToTFC, height: u64, pow: bool| {
            let stripped = fp.stripped();
            let zk = stripped.zk.as_ref().unwrap();
            let voting = &links[height as usize - 1].1;
            if pow {
                pow_pointer_is_valid(&stripped, zk, BftHeight64(height), voting)
            } else {
                certificate_is_valid(&stripped, zk, BftHeight64(height), voting)
            }
        };
        for (pointer, height, _) in &blocks {
            assert!(!valid_stripped(pointer, *height, true));
        }

        let tfc_packet = tfc_prover.proof_packet().unwrap();
        let pow_packet = pow_prover.proof_packet().unwrap();
        let (tfc_body, pow_body) = (&tfc_packet[1..], &pow_packet[1..]);
        let mut as_pow = tfc_body.to_vec();
        as_pow[0] = Tree::Pow as u8;
        assert_eq!(accept_proof(&as_pow), Err("the proof is for the other tree"));
        let mut as_tfc = pow_body.to_vec();
        as_tfc[0] = Tree::Tfc as u8;
        assert_eq!(accept_proof(&as_tfc), Err("the proof is for the other tree"));
        let mut unknown_tree = pow_body.to_vec();
        unknown_tree[0] = 2 + rng.below(254) as u8;
        assert!(accept_proof(&unknown_tree).is_err());

        let proof_len = u32::from_le_bytes(pow_body[11..15].try_into().unwrap()) as usize;
        let mut flipped = pow_body.to_vec();
        let at = PROOF_AT + rng.below(proof_len as u64) as usize;
        flipped[at] ^= 1 << rng.below(8);
        assert!(accept_proof(&flipped).is_err(), "took a PoW proof with byte {at} changed");
        let mut bad_leaf = pow_body.to_vec();
        let leaf = rng.below(1 + added as u64) as usize;
        bad_leaf[PROOF_AT + proof_len + 32 * leaf] ^= 1;
        assert!(accept_proof(&bad_leaf).is_err(), "took a PoW proof with leaf {leaf} changed");
        assert_eq!((proven_len(Tree::Tfc), proven_len(Tree::Pow)), (0, 0));

        // The TFC tree alone: a PoW pointer is taken stripped only if it is the parent link's.
        assert_eq!(accept_proof(tfc_body), Ok((Tree::Tfc, tfc_heights)));
        for (pointer, height, _) in &blocks {
            let is_link = committed(pointer) == committed(&links[*height as usize - 1].0);
            assert_eq!(valid_stripped(pointer, *height, true), is_link);
            assert_eq!(valid_stripped(pointer, *height, false), is_link);
        }

        assert_eq!(accept_proof(pow_body), Ok((Tree::Pow, 1 + added as u64)));
        for (pointer, height, _) in &blocks {
            let is_link = committed(pointer) == committed(&links[*height as usize - 1].0);
            assert!(valid_stripped(pointer, *height, true));
            // The TFC tree's answers are unchanged.
            assert_eq!(valid_stripped(pointer, *height, false), is_link);
            let voting = &links[*height as usize - 1].1;
            let stripped = pointer.stripped();
            let zk = stripped.zk.as_ref().unwrap();
            let others: Vec<u16> = (1..1u16 << voting.roster.len()).filter(|&b| b != zk.bitmap && quorum(b, voting).is_some()).collect();
            for what in ["R", "the TFC id", "the round"] {
                let mut changed = stripped.clone();
                match what {
                    "R" => changed.zk.as_mut().unwrap().r[rng.below(31) as usize] ^= 1,
                    "the TFC id" => changed.vote_for_block_without_finalizer_public_key[rng.below(32) as usize] ^= 1,
                    _ => changed.vote_for_block_without_finalizer_public_key[40] ^= 1,
                }
                assert!(!pow_pointer_is_valid(&changed, changed.zk.as_ref().unwrap(), BftHeight64(*height), voting), "took a pointer with {what} changed");
            }
            // Another quorum's bitmap with this pointer's R names signatures no proof checked,
            // unless some block carried exactly that certificate.
            for b in others {
                let mut changed = stripped.clone();
                changed.zk.as_mut().unwrap().bitmap = b;
                let carried = blocks.iter().any(|(p, h, _)| h == height && committed(p) == committed(&changed));
                assert_eq!(pow_pointer_is_valid(&changed, changed.zk.as_ref().unwrap(), BftHeight64(*height), voting), carried, "bitmap {b:#b}");
            }
        }

        // A longer PoW proof message is refused if one of the held leaves past the marker is
        // changed in it, before its proof is verified; with them unchanged, its proof must verify.
        let proof = &pow_body[PROOF_AT..PROOF_AT + proof_len];
        let mut longer = pow_prover.leaves.clone();
        for _ in 0..1 + rng.below(3) {
            longer.push(F::from(rng.next()));
        }
        assert_eq!(accept_proof(&proof_packet(Tree::Pow, SEATS, proof, &longer)[1..]), Err("the proof does not verify for these leaves"));
        let changed = 1 + rng.below(added as u64) as usize;
        longer[changed] = F::from(rng.next());
        assert_eq!(accept_proof(&proof_packet(Tree::Pow, SEATS, proof, &longer)[1..]), Err("the proof's leaves disagree with the proof held"));
        assert_eq!(proven_len(Tree::Pow), 1 + added as u64);
        // A shorter or equal proof changes nothing.
        assert_eq!(accept_proof(pow_body), Ok((Tree::Pow, 1 + added as u64)));
        forget_proof();
    }
}
