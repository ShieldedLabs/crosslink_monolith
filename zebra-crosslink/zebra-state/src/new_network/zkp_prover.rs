//! The node's background prover: extends the TFC tree's and the PoW tree's running Nova proofs
//! ([super::zkp::Tree]) one certificate at a time as the chain decides and finalizes them. Off
//! unless `zkp_prover_params` names a directory, and only where hash-based certificates are on
//! (regtest, [super::zkp::enable]).
//!
//! It runs on a thread and a rayon pool of its own and only reads the chain: the decided TFCs under
//! the read lock on [super::bft::bft_chain], the final PoW blocks through the read state. It proves
//! in chain order and falls behind when proving is slower than the chain.
//!
//! Tenderlink still signs precommits with Ed25519, so the certificates on chain are Ed25519 ones.
//! The prover proves each one's hash-based twin: the certificate the same precommit template gets
//! from the minimal quorum drawn from its Ed25519 signers in roster order, signed with their
//! stand-in keys ([super::zkp::signing_key], which anyone can derive). The twin is a certificate
//! the node itself takes ([super::zkp::certificate_is_valid]), and the leaf proven is its leaf.
//!
//! Nova's public parameters for a seat count take over a minute to build and are the same for every
//! node. Nearly all of that time goes to deriving the two commitment keys, so the keys are cached in
//! the configured directory: written there on the first start that finds no usable file, and at
//! every start after read back, the rest of the parameters rebuilt around them in seconds.

use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crosslink_zkp::cert::{commitment_of, roster_commitment, seat_leaves, seat_message, seat_root, tree_leaf};
use crosslink_zkp::circuit::{self, Ivc, StepWitness, TfcStep, S1, S2};
use crosslink_zkp::hash::{f_from_hash, f_to_bytes, sha, E1, E2, F};
use crosslink_zkp::lms;
use crosslink_zkp::tree::CertTree;
use nova_snark::nova::PublicParams;
use nova_snark::traits::commitment::{CommitmentEngineTrait, Len as _};
use nova_snark::traits::snark::RelaxedR1CSSNARKTrait as _;
use nova_snark::traits::Engine;
use zcash_primitives::bft::{BftHeight64, FatPointerToTFC};
use zebra_chain::block::Height;

use super::bft::{self, VotingRoster};
use super::zkp::{self, Tree};
use crate::service::ReadStateService;

const KEYS_MAGIC: &[u8; 8] = b"XLZKPK01";
/// Magic, seat count, digest, and the two key lengths.
const KEYS_HEADER: usize = 8 + 8 + 32 + 8 + 8;
/// Nova's own head on each saved key, and its points: two raw coordinates each.
const KEY_HEAD: usize = 12;
const POINT_BYTES: usize = 64;
/// Far above any key a step circuit needs; a corrupt header past it is not allocated for.
const MAX_KEY_LEN: u64 = 1 << 26;
const IDLE: Duration = Duration::from_millis(250);

type StepParams = PublicParams<E1, E2, TfcStep>;

/// The cached commitment keys for `seats` seats in `dir`.
pub fn params_path(dir: &Path, seats: usize) -> PathBuf {
    dir.join(format!("crosslink_zkp_commitment_keys_{seats}_seats.bin"))
}

/// The step's public parameters built from nothing, keys derived from their label: over a minute.
/// Only the step's: [circuit::params] also builds the compression keys, which the running proofs
/// never use and which take most of its time.
pub fn build_params(seats: usize) -> Result<StepParams, String> {
    let step = TfcStep { w: StepWitness::dummy(seats) };
    PublicParams::setup(&step, &*S1::ck_floor(), &*S2::ck_floor()).map_err(|e| format!("{e:?}"))
}

/// The cache file for `pp`: [KEYS_HEADER] (the digest is of all of `pp`), then the primary and the
/// secondary commitment key as Nova saves them, points uncompressed.
pub fn params_bytes(pp: &StepParams, seats: usize) -> Result<Vec<u8>, String> {
    let (ck1, ck2) = pp.commitment_keys();
    let size = KEYS_HEADER + 2 * KEY_HEAD + (ck1.length() + ck2.length() + 2) * POINT_BYTES;
    let mut out = Cursor::new(Vec::with_capacity(size));
    out.write_all(KEYS_MAGIC).map_err(|e| e.to_string())?;
    out.write_all(&(seats as u64).to_le_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&f_to_bytes(&pp.digest())).map_err(|e| e.to_string())?;
    out.write_all(&(ck1.length() as u64).to_le_bytes()).map_err(|e| e.to_string())?;
    out.write_all(&(ck2.length() as u64).to_le_bytes()).map_err(|e| e.to_string())?;
    <E1 as Engine>::CE::save_setup(ck1, &mut out).map_err(|e| format!("{e:?}"))?;
    <E2 as Engine>::CE::save_setup(ck2, &mut out).map_err(|e| format!("{e:?}"))?;
    let bytes = out.into_inner();
    if bytes.len() != size {
        return Err(format!("{} bytes written where {size} were expected", bytes.len()));
    }
    Ok(bytes)
}

/// The step's public parameters from a cache file: the keys read from it, every point checked to
/// be on its curve, the rest rebuilt, and the result's digest compared with the file's.
pub fn params_from_bytes(bytes: &[u8], seats: usize) -> Result<StepParams, String> {
    if bytes.len() < KEYS_HEADER || &bytes[..8] != KEYS_MAGIC {
        return Err("not a commitment key file".into());
    }
    let word = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    if word(8) != seats as u64 {
        return Err(format!("keys for {} seats", word(8)));
    }
    let digest = &bytes[16..48];
    let (n1, n2) = (word(48), word(56));
    if n1 > MAX_KEY_LEN || n2 > MAX_KEY_LEN || !n1.is_power_of_two() || !n2.is_power_of_two() {
        return Err(format!("key lengths {n1} and {n2}"));
    }
    let size = KEYS_HEADER + 2 * KEY_HEAD + (n1 as usize + n2 as usize + 2) * POINT_BYTES;
    if bytes.len() != size {
        return Err(format!("{} bytes where its header asks for {size}", bytes.len()));
    }
    let mut keys = Cursor::new(&bytes[KEYS_HEADER..]);
    let ck1 = <E1 as Engine>::CE::load_setup(&mut keys, b"ck", n1 as usize).map_err(|e| format!("primary key: {e:?}"))?;
    let ck2 = <E2 as Engine>::CE::load_setup(&mut keys, b"ck", n2 as usize).map_err(|e| format!("secondary key: {e:?}"))?;
    let step = TfcStep { w: StepWitness::dummy(seats) };
    let pp = PublicParams::setup_with_commitment_keys(&step, &*S1::ck_floor(), &*S2::ck_floor(), ck1, ck2)
        .map_err(|e| format!("{e:?}"))?;
    if f_to_bytes(&pp.digest())[..] != *digest {
        return Err("the parameters rebuilt around its keys are not the ones it was written from".into());
    }
    Ok(pp)
}

fn write_params(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    let mut out = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    out.write_all(bytes).map_err(|e| e.to_string())?;
    out.sync_all().map_err(|e| e.to_string())?;
    drop(out);
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// Starts the prover for a circuit of `seats` seats, its parameters cached in `dir`.
pub fn spawn(dir: PathBuf, read_state: ReadStateService, seats: usize) {
    let started = std::thread::Builder::new().name("zkp-prover".into()).spawn(move || {
        // A pool of its own, so that long proving jobs never hold up the global pool the node
        // verifies transactions on, and of half the cores, so that proving leaves the node's own
        // work room.
        let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1));
        let pool = match rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|i| format!("zkp-prover-{i}")).build() {
            Ok(pool) => pool,
            Err(error) => {
                tracing::error!(%error, "zkp prover: no thread pool, so nothing is proven");
                return;
            }
        };
        pool.install(|| run(&dir, &read_state, seats));
    });
    if let Err(error) = started {
        tracing::error!(%error, "zkp prover: no thread, so nothing is proven");
    }
}

/// The roster seats of `fp`'s Ed25519 signers, cut to a minimal quorum by the height's rule and
/// the circuit's (`3 * signed > 2 * total`): from the last seat back, each signer whose stake the
/// rest can spare is dropped. `None` if the signers are not members in roster order or not a
/// quorum.
fn minimal_quorum(fp: &FatPointerToTFC, voting: &VotingRoster) -> Option<Vec<usize>> {
    let mut signers = Vec::with_capacity(fp.signatures.len());
    let mut next = 0;
    for signature in &fp.signatures {
        let offset = voting.roster[next..].iter().position(|member| member.pub_key == signature.pub_key)?;
        signers.push(next + offset);
        next += offset + 1;
    }
    let total: u128 = voting.roster.iter().map(|member| u128::from(member.stake)).sum();
    let threshold = u128::from(tenderlink::decision_threshold(u64::try_from(total).ok()?, voting.strict_quorum));
    let is_quorum = |s: u128| 3 * s > 2 * total && s >= threshold;
    let mut signed: u128 = signers.iter().map(|&j| u128::from(voting.roster[j].stake)).sum();
    if !is_quorum(signed) {
        return None;
    }
    let mut k = signers.len();
    while k > 0 {
        k -= 1;
        let stake = u128::from(voting.roster[signers[k]].stake);
        if is_quorum(signed - stake) {
            signed -= stake;
            signers.remove(k);
        }
    }
    let bitmap = signers.iter().fold(0u16, |bits, &j| bits | 1 << j);
    zkp::quorum(bitmap, voting).is_some().then_some(signers)
}

/// The leaf of `template`'s certificate by the seats `signers` under `voting`, from the stand-in
/// one-time signatures alone. The same leaf as [zkp::leaf_of] of [zkp::sign_certificate]'s, by a
/// separate path, so that the audit does not just repeat the prover's arithmetic.
fn audit_leaf(template: &[u8; 44], voting: &VotingRoster, signers: &[usize], seats: usize) -> Option<F> {
    let t = zkp::vote_digest(template, &voting.vote_namespace);
    let height = u64::from_le_bytes(template[32..40].try_into().unwrap());
    let mut sigs = Vec::with_capacity(signers.len());
    for &j in signers {
        let key = (*zkp::signing_key(&voting.roster[j].pub_key)).clone();
        key.skip_to((height % u64::from(key.capacity())) as u32);
        sigs.push((j as u16, key.sign(&seat_message(t, key.public))));
    }
    let r = seat_root(&seat_leaves(seats, &sigs));
    let bitmap = signers.iter().fold(0u16, |bits, &j| bits | 1 << j);
    let (pks, stakes) = zkp::roster_fields(voting, seats)?;
    Some(tree_leaf(commitment_of(t, bitmap, r), roster_commitment(&pks, &stakes)))
}

/// The PoW tree's first step: a copy of the private witness behind [zkp::pow_marker_leaf], checked
/// against that leaf before it is used.
fn pow_marker_witness(seats: usize) -> StepWitness {
    let key = lms::keygen(sha(&[b"crosslink-zkp-pow-tree-marker-key"]), 6);
    let t = f_from_hash(b"crosslink-zkp-pow-tree-marker", &[]);
    let mut w = StepWitness::dummy(seats);
    w.t = t;
    w.pks[0] = key.public;
    w.stakes[0] = 1;
    w.signed[0] = true;
    w.sigs[0] = key.sign(&seat_message(t, key.public));
    w
}

/// The twins signed lately. Both trees prove the twin of each height's certificate, the PoW tree
/// some steps behind the TFC tree, and signing is deterministic, so the second tree takes the
/// first one's twin rather than signing again.
struct Twins {
    recent: std::collections::VecDeque<([u8; 44], Vec<usize>, FatPointerToTFC)>,
}

impl Twins {
    const KEPT: usize = 64;

    fn get(&mut self, template: [u8; 44], voting: &VotingRoster, signers: &[usize], seats: usize) -> FatPointerToTFC {
        if let Some((_, _, twin)) = self.recent.iter().find(|(t, s, _)| *t == template && s == signers) {
            return twin.clone();
        }
        let twin = zkp::sign_certificate(template, voting, signers, seats);
        if self.recent.len() == Self::KEPT {
            self.recent.pop_front();
        }
        self.recent.push_back((template, signers.to_vec(), twin.clone()));
        twin
    }
}

/// A certificate from the chain, ready to prove.
struct Work {
    bft_height: u64,
    /// The final PoW block carrying it, for the PoW tree.
    pow_height: Option<u32>,
    voting: Arc<VotingRoster>,
    ed25519_signers: usize,
}

/// The source of TFC tree leaf `i`: the certificate of BFT height `i + 1` as height `i + 2`'s
/// parent link carries it, with the roster that voted at `i + 1`. `None` until `i + 2` is decided.
fn tfc_source(i: u64) -> Option<(FatPointerToTFC, Arc<VotingRoster>)> {
    let chain = bft::bft_chain().read().unwrap();
    let child = usize::try_from(i + 2).ok()?;
    if chain.blocks.len() <= child {
        return None;
    }
    let fp = bft::decided_block(&chain, child)?.previous_block_fat_ptr.clone();
    let voting = chain.voting_rosters.get(child - 1)?.clone();
    Some((fp, voting))
}

fn voting_at(bft_height: u64) -> Option<Arc<VotingRoster>> {
    let chain = bft::bft_chain().read().unwrap();
    chain.voting_rosters.get(usize::try_from(bft_height).ok()?).cloned()
}

/// Walks the final PoW blocks in order and yields each whose pointer's twin adds a PoW tree leaf.
struct PowWalk {
    next: u32,
    parent: Option<FatPointerToTFC>,
    /// The committed forms of the last pointer read and of the current one: a block repeating its
    /// parent's pointer reuses its twin rather than signing it again.
    last_source: Vec<u8>,
    source: Vec<u8>,
    last_twin: Option<(FatPointerToTFC, Arc<VotingRoster>)>,
}

impl PowWalk {
    fn new() -> Self {
        PowWalk { next: 0, parent: None, last_source: Vec::new(), source: Vec::new(), last_twin: None }
    }

    /// The next final block whose pointer adds a leaf, with that pointer's twin. `None` when the
    /// walk has reached `fin`, or a pointer names a height whose roster this node does not hold yet.
    fn next(&mut self, read_state: &ReadStateService, twins: &mut Twins, seats: usize) -> Option<(Work, FatPointerToTFC)> {
        let (fin_height, fin_hash) = super::fin::fin()?;
        if read_state.block_header(crate::HashOrHeight::Height(fin_height)).map(|(_, _, hash, _)| hash) != Some(fin_hash) {
            return None;
        }
        while self.next <= fin_height.0 {
            let (_, _, hash, _) = read_state.block_header(crate::HashOrHeight::Height(Height(self.next)))?;
            let fp = &read_state.any_chain_citation(hash)?;
            self.source.clear();
            fp.write_committed(&mut self.source).expect("writing to a Vec does not fail");
            let same = self.last_twin.is_some() && self.source == self.last_source;
            if !same {
                self.last_twin = if fp.signatures.is_empty() && fp.zk.is_none() {
                    None
                } else {
                    let bft_height = fp.get_vote_template().height.0;
                    let voting = voting_at(bft_height)?;
                    let signers = minimal_quorum(fp, &voting)?;
                    let twin = twins.get(fp.vote_for_block_without_finalizer_public_key, &voting, &signers, seats);
                    Some((twin, voting))
                };
                std::mem::swap(&mut self.source, &mut self.last_source);
            }
            let height = self.next;
            self.next += 1;
            let twin = self.last_twin.as_ref().map_or_else(|| fp.clone(), |(twin, _)| twin.clone());
            let adds = self.parent.as_ref().is_some_and(|parent| zkp::adds_pow_leaf(parent, &twin));
            self.parent = Some(twin.clone());
            if adds {
                let (_, voting) = self.last_twin.as_ref().unwrap();
                let work = Work {
                    bft_height: twin.get_vote_template().height.0,
                    pow_height: Some(height),
                    voting: voting.clone(),
                    ed25519_signers: fp.signatures.len(),
                };
                return Some((work, twin));
            }
        }
        None
    }
}

/// One tree's running proof.
struct Running {
    tree: Tree,
    ivc: Option<Ivc>,
    leaves: Vec<F>,
    /// The number of leaves the proof was last verified at.
    verified: usize,
    failed: bool,
}

fn run(dir: &Path, read_state: &ReadStateService, seats: usize) {
    // The stand-in keys of the first roster take seconds to derive; derive them while the
    // parameters are made, so the first step does not wait for them.
    std::thread::spawn(|| loop {
        if let Some(voting) = voting_at(1) {
            for member in &voting.roster {
                zkp::signing_key(&member.pub_key);
                zkp::blincs_key(&member.pub_key);
            }
            return;
        }
        std::thread::sleep(IDLE);
    });
    let path = params_path(dir, seats);
    let started = Instant::now();
    let loaded = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|bytes| params_from_bytes(&bytes, seats));
    let pp: &'static StepParams = match loaded {
        Ok(pp) => {
            tracing::info!("zkp prover: loaded public parameters for {seats} seats from {} in {} ms", path.display(), started.elapsed().as_millis());
            Box::leak(Box::new(pp))
        }
        Err(why) => {
            tracing::info!("zkp prover: no usable commitment keys at {} ({why}); building the public parameters", path.display());
            let pp: &'static StepParams = match build_params(seats) {
                Ok(pp) => Box::leak(Box::new(pp)),
                Err(error) => {
                    tracing::error!("zkp prover: building public parameters failed: {error}; nothing is proven");
                    return;
                }
            };
            tracing::info!("zkp prover: built public parameters for {seats} seats in {} ms", started.elapsed().as_millis());
            let (dir, path) = (dir.to_path_buf(), path.clone());
            std::thread::spawn(move || {
                let saving = Instant::now();
                let saved = params_bytes(pp, seats)
                    .and_then(|bytes| std::fs::create_dir_all(&dir).map_err(|e| e.to_string()).and_then(|()| write_params(&path, &bytes)).map(|()| bytes.len()));
                match saved {
                    Ok(bytes) => tracing::info!("zkp prover: saved {bytes} bytes of public parameters to {} in {} ms", path.display(), saving.elapsed().as_millis()),
                    Err(error) => tracing::warn!("zkp prover: could not save the public parameters to {}: {error}", path.display()),
                }
            });
            pp
        }
    };

    let z0 = circuit::z0();
    let step = |ivc: &mut Option<Ivc>, w: &StepWitness| -> Result<(), String> {
        let c = TfcStep { w: w.clone() };
        match ivc {
            Some(ivc) => ivc.prove_step(pp, &c).map_err(|e| format!("{e:?}")),
            None => {
                let mut fresh = Ivc::new(pp, &c, &z0).map_err(|e| format!("{e:?}"))?;
                fresh.prove_step(pp, &c).map_err(|e| format!("{e:?}"))?;
                *ivc = Some(fresh);
                Ok(())
            }
        }
    };
    let verify = |ivc: &Ivc, n: u64| -> Option<F> {
        let zn = ivc.verify(pp, n as usize, &z0).ok()?;
        (zn[0] == F::from(n)).then_some(zn[1])
    };

    let marker = pow_marker_witness(seats);
    let mut tfc = Running { tree: Tree::Tfc, ivc: None, leaves: Vec::new(), verified: 0, failed: false };
    let mut pow = Running { tree: Tree::Pow, ivc: None, leaves: Vec::new(), verified: 0, failed: marker.leaf() != zkp::pow_marker_leaf(seats) };
    if pow.failed {
        tracing::error!("zkp prover: the PoW tree marker witness no longer gives zkp::pow_marker_leaf; the PoW tree is not proven");
    }
    let mut walk = PowWalk::new();
    let mut twins = Twins { recent: std::collections::VecDeque::with_capacity(Twins::KEPT) };
    let mut pending_pow: Option<(Work, FatPointerToTFC)> = None;

    let prove = |running: &mut Running, w: &StepWitness, what: &str, work: Option<&Work>, twin: Option<&FatPointerToTFC>| {
        let index = running.leaves.len();
        let leaf = w.leaf();
        if let (Some(work), Some(twin)) = (work, twin) {
            let zk = twin.zk.as_ref().expect("a twin is a hash-based certificate");
            if zkp::leaf_of(twin, &work.voting, seats) != Some(leaf) || !zkp::certificate_is_valid(twin, zk, BftHeight64(work.bft_height), &work.voting) {
                tracing::error!("zkp prover: the twin at BFT height {} is not a certificate this node takes; {:?} tree stopped", work.bft_height, running.tree);
                running.failed = true;
                return;
            }
        }
        let proving = Instant::now();
        if let Err(error) = step(&mut running.ivc, w) {
            tracing::error!("zkp prover: proving {:?} tree leaf {index} failed: {error} (a stale {}?); tree stopped", running.tree, path.display());
            running.failed = true;
            return;
        }
        let step_ms = proving.elapsed().as_millis();
        running.leaves.push(leaf);
        let signatures = w.signed.iter().filter(|&&s| s).count();
        tracing::info!(
            "zkp prover: proved tree={:?} index={index} {what} signatures={signatures} step_ms={step_ms} leaf={}",
            running.tree,
            hex::encode(&f_to_bytes(&leaf)[..8]),
        );
    };

    // A verification costs about as much as a step, so a tree's proof is verified when the tree has
    // caught up with the chain and at every fifth leaf, which keeps checking to about a fifth of the
    // proving time.
    let check = |running: &mut Running, caught_up: bool| {
        let n = running.leaves.len();
        if running.failed || n == running.verified || (!caught_up && n % 5 != 0) {
            return;
        }
        let verifying = Instant::now();
        let root = verify(running.ivc.as_ref().unwrap(), n as u64);
        let verified = root.is_some() && root == Some(CertTree::from_leaves(&running.leaves).root_as_of(n as u64));
        tracing::info!(
            "zkp prover: verified tree={:?} leaves={n} verified={verified} verify_ms={}",
            running.tree,
            verifying.elapsed().as_millis()
        );
        running.verified = n;
        if !verified {
            tracing::error!("zkp prover: the {:?} tree's running proof of {n} leaves does not verify; tree stopped", running.tree);
            running.failed = true;
        }
    };

    loop {
        let mut busy = false;

        if !tfc.failed {
            let i = tfc.leaves.len() as u64;
            if let Some((fp, voting)) = tfc_source(i) {
                busy = true;
                let preparing = Instant::now();
                match minimal_quorum(&fp, &voting).filter(|_| fp.get_vote_template().height.0 == i + 1) {
                    None => {
                        tracing::error!("zkp prover: BFT height {}'s certificate has no minimal quorum to prove; TFC tree stopped", i + 1);
                        tfc.failed = true;
                    }
                    Some(signers) => {
                        let twin = twins.get(fp.vote_for_block_without_finalizer_public_key, &voting, &signers, seats);
                        let work = Work { bft_height: i + 1, pow_height: None, voting, ed25519_signers: fp.signatures.len() };
                        match zkp::step_witness(&twin, &work.voting, seats) {
                            None => {
                                tracing::error!("zkp prover: no witness for BFT height {}; TFC tree stopped", i + 1);
                                tfc.failed = true;
                            }
                            Some(w) => {
                                let what = format!(
                                    "bft_height={} ed25519_signatures={} sign_ms={}",
                                    work.bft_height,
                                    work.ed25519_signers,
                                    preparing.elapsed().as_millis()
                                );
                                prove(&mut tfc, &w, &what, Some(&work), Some(&twin));
                                if !tfc.failed {
                                    audit(&tfc, read_state, seats);
                                    check(&mut tfc, false);
                                }
                            }
                        }
                    }
                }
            } else {
                check(&mut tfc, true);
            }
        }

        if !pow.failed {
            if pow.leaves.is_empty() {
                busy = true;
                prove(&mut pow, &marker, "marker", None, None);
            } else {
                let preparing = Instant::now();
                if pending_pow.is_none() {
                    pending_pow = walk.next(read_state, &mut twins, seats);
                }
                if let Some((work, twin)) = pending_pow.take() {
                    busy = true;
                    match zkp::step_witness(&twin, &work.voting, seats) {
                        None => {
                            tracing::error!("zkp prover: no witness for the pointer of PoW block {:?}; PoW tree stopped", work.pow_height);
                            pow.failed = true;
                        }
                        Some(w) => {
                            let what = format!(
                                "pow_height={} bft_height={} ed25519_signatures={} sign_ms={}",
                                work.pow_height.unwrap_or(0),
                                work.bft_height,
                                work.ed25519_signers,
                                preparing.elapsed().as_millis()
                            );
                            prove(&mut pow, &w, &what, Some(&work), Some(&twin));
                            if !pow.failed {
                                audit(&pow, read_state, seats);
                                check(&mut pow, false);
                            }
                        }
                    }
                } else {
                    check(&mut pow, true);
                }
            }
        }

        if !busy {
            std::thread::sleep(IDLE);
        }
    }
}

/// Recomputes the first leaves of `running`'s tree from the chain, by [audit_leaf] and for the PoW
/// tree by comparing precommit templates and bitmaps, and logs whether they are the leaves proven.
fn audit(running: &Running, read_state: &ReadStateService, seats: usize) {
    let auditing = Instant::now();
    let n = running.leaves.len();
    let mut chain: Vec<F> = Vec::with_capacity(n);
    match running.tree {
        Tree::Tfc => {
            for i in 0..n as u64 {
                let Some((fp, voting)) = tfc_source(i) else { break };
                let Some(signers) = minimal_quorum(&fp, &voting) else { break };
                let Some(leaf) = audit_leaf(&fp.vote_for_block_without_finalizer_public_key, &voting, &signers, seats) else { break };
                chain.push(leaf);
            }
        }
        Tree::Pow => {
            chain.push(zkp::pow_marker_leaf(seats));
            let mut parent: Option<([u8; 44], u16)> = None;
            let mut first = true;
            let fin = super::fin::fin().map_or(0, |(height, _)| height.0);
            let mut height = 0;
            while chain.len() < n && height <= fin {
                let Some((_, _, hash, _)) = read_state.block_header(crate::HashOrHeight::Height(Height(height))) else { break };
                let Some(pointer) = read_state.any_chain_citation(hash) else { break };
                let fp = &pointer;
                height += 1;
                let this = if fp.signatures.is_empty() && fp.zk.is_none() {
                    None
                } else {
                    let bft_height = fp.get_vote_template().height.0;
                    let Some(voting) = voting_at(bft_height) else { break };
                    let Some(signers) = minimal_quorum(fp, &voting) else { break };
                    let bitmap = signers.iter().fold(0u16, |bits, &j| bits | 1 << j);
                    Some((fp.vote_for_block_without_finalizer_public_key, bitmap, voting, signers))
                };
                let key = this.as_ref().map(|(template, bitmap, _, _)| (*template, *bitmap));
                if !first && key.is_some() && key != parent {
                    let (template, _, voting, signers) = this.as_ref().unwrap();
                    let Some(leaf) = audit_leaf(template, voting, signers, seats) else { break };
                    chain.push(leaf);
                }
                first = false;
                parent = key;
            }
        }
    }
    let matches = chain == running.leaves;
    tracing::info!(
        "zkp prover: audit tree={:?} proven={n} chain_leaves={} match={matches} audit_ms={}",
        running.tree,
        chain.len(),
        auditing.elapsed().as_millis()
    );
    if !matches {
        tracing::error!("zkp prover: the {:?} tree's proven leaves differ from the leaves computed from the chain", running.tree);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parameters rebuilt around cached keys are the built ones, prove and verify a step, and
    /// every damaged cache is refused with an error.
    #[test]
    fn zkp_params_cache_round_trip() {
        let seats = 4;
        let started = Instant::now();
        let pp = build_params(seats).unwrap();
        eprintln!("zkp params: built in {} ms", started.elapsed().as_millis());

        let dir = std::env::temp_dir().join(format!("zkp_params_cache_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = params_path(&dir, seats);
        let started = Instant::now();
        let bytes = params_bytes(&pp, seats).unwrap();
        write_params(&path, &bytes).unwrap();
        eprintln!("zkp params: saved {} bytes in {} ms", bytes.len(), started.elapsed().as_millis());

        let started = Instant::now();
        let loaded = params_from_bytes(&std::fs::read(&path).unwrap(), seats).unwrap();
        eprintln!("zkp params: loaded in {} ms", started.elapsed().as_millis());
        assert_eq!(loaded.digest(), pp.digest());
        assert!(loaded.commitment_keys() == pp.commitment_keys());
        std::fs::remove_dir_all(&dir).unwrap();

        let w = pow_marker_witness(seats);
        let c = TfcStep { w };
        let z0 = circuit::z0();
        let mut ivc = Ivc::new(&loaded, &c, &z0).unwrap();
        ivc.prove_step(&loaded, &c).unwrap();
        let zn = ivc.verify(&loaded, 1, &z0).unwrap();
        assert_eq!(zn[0], F::from(1u64));
        assert!(ivc.verify(&pp, 1, &z0).is_ok());

        let refused = |what: &str, bad: &[u8], seats: usize| match params_from_bytes(bad, seats) {
            Ok(_) => panic!("a cache {what} was taken"),
            Err(why) => eprintln!("zkp params: a cache {what} is refused: {why}"),
        };
        refused("of no bytes", &[], seats);
        refused("cut short", &bytes[..bytes.len() - 1], seats);
        refused("cut to its header", &bytes[..KEYS_HEADER], seats);
        refused("for another seat count", &bytes, seats + 1);
        let mut longer = bytes.clone();
        longer.push(0);
        refused("with a byte too many", &longer, seats);
        let mut huge = bytes.clone();
        huge[48..56].copy_from_slice(&(1u64 << 40).to_le_bytes());
        refused("asking for a huge key", &huge, seats);
        let mut point = bytes.clone();
        point[KEYS_HEADER + KEY_HEAD + 1000 * POINT_BYTES + 5] ^= 1;
        refused("with a damaged point", &point, seats);
        let mut digest = bytes.clone();
        digest[20] ^= 1;
        refused("with a damaged digest", &digest, seats);

        use rand::{Rng, RngCore, SeedableRng};
        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::thread_rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(seed);
        let mut bad = bytes.clone();
        for _ in 0..24 {
            let at = if rng.gen_bool(0.25) { rng.gen_range(0..KEYS_HEADER + KEY_HEAD) } else { rng.gen_range(0..bad.len()) };
            let flip = rng.gen_range(1..=255u8);
            bad[at] ^= flip;
            refused(&format!("with byte {at} changed"), &bad, seats);
            bad[at] ^= flip;
            let cut = rng.gen_range(0..bad.len());
            refused(&format!("cut to {cut} bytes"), &bad[..cut], seats);
        }
    }
}
