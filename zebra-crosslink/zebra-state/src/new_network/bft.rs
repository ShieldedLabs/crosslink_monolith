//! The decided BFT chain and everything that reads it.
//!
//! The chain is written only by the `new_network` sync thread (see [`BftRunner`]), which also
//! owns the block writer and the best-chain view, so every rule that reads both the bft-chain and
//! the bc-chain -- proposal, validation, fat-pointer admission, the block-template walk -- runs
//! against one consistent view on one thread. Tenderlink's closures that need that thread marshal a
//! request to it: propose and validate await one reply; a decision tenderlink reached waits for the
//! published decided tip (`DECIDED_TIP`) to pass its height instead. Reading the tip and reading a
//! decided round back are done on tenderlink's own task. Other readers (the RPC, the visualizer,
//! the test harness) take the read lock on [`bft_chain`].
#![allow(missing_docs)]

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::BuildHasherDefault;
use std::sync::{Arc, LazyLock, Mutex, RwLock};

use chrono::{DateTime, Utc};
use network_trace::snapshot::{Event as SnapshotEvent, SnapshotTrace};
use tenderlink::{BftAddressMap, BlockValue, SortedRosterMember, TMStatus, TMStatusReason};
use zcash_primitives::bft::{
    TFC, BftBootstrap, BftHeight, BftHeight64, TFCHash, BlockHeight64, Certificate, FatPointerToTFC, FinalizerRecencyStatus, VoteNamespace,
    ConflictingQuorum, SlashForkConfig, PubKeyID, TFLRecencyStatus, ZcashCrosslinkParameters,
    // FINALITY_LIVENESS_ALLOWANCE, // only used by the disabled variable-reward gate
};
use zcash_primitives::block::{
    BlockHash, BlockHeader as BcBlockHeaderWrap, BlockHeaderData as BcBlockHeader,
};
use zcash_primitives::transaction::RosterMember;
use zebra_chain::block::fat_pointer_history::{History, Layer, Leaf};
use zebra_chain::block::{Hash, Header, Height};
use zebra_chain::parameters::Network;
use zebra_chain::serialization::{ZcashDeserialize, ZcashSerialize};
use zebra_chain::work::difficulty::CompactDifficulty;

use super::proof_sync::{judge, Verdict};
use super::ReadState;
use crate::service::check::{self, difficulty::MAX_POW_ADJUSTMENT_BLOCK_SPAN, AdjustedDifficulty};
use crate::service::finalized_state::bft::StoredDecision;
use crate::service::finalized_state::{disk_format::AggregatedStakes, ZebraDb};
use crate::service::write::WriteBlockWorkerTask;
use crate::CrosslinkVerdict;

/// The version of every TFC.
pub const TFC_VERSION: u32 = 0;

/// Pause fresh proposals and serialize the change with signing any proposal already in flight.
pub fn pause_proposals(pause: bool) {
    PARTICIPATION.pause_proposals(pause);
}

/// How often the sync thread reports the gap between the bc tip and the last final block.
const DIAGNOSTIC_INTERVAL: std::time::Duration = std::time::Duration::from_millis(8000);

// The key is already a blake3 hash -- uniformly distributed -- so re-hashing it (SipHash) is
// wasted work. Xor-fold the written bytes to a u64 instead; the map's full-key Eq still guards
// against fold collisions.
#[derive(Default)]
pub struct Blake3HashFold(u64);
impl std::hash::Hasher for Blake3HashFold {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut v = [0u8; 8];
            v[..chunk.len()].copy_from_slice(chunk);
            self.0 ^= u64::from_le_bytes(v);
        }
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

/// The decided bft-chain, plus the finality facts derived from it.
#[derive(Debug)]
pub struct BftChain {
    /// Decided blocks by BFT height, of which only the newest are in memory: `decided_block`
    /// reads an older one. A block with no headers is a placeholder left by out-of-order ingest
    /// and is never a valid pointer target.
    pub blocks: HeldBlocks,
    /// The frontier committed by the tip. Rebuilt from admitted TFCs on restart.
    certificate_history: History,
    /// Block hash -> 0-based height, for every decided height. Real blocks only; append-only, so
    /// entries are never invalidated. `blake3_hash()` re-serializes the whole block, so
    /// resolving a pointer by scanning costs ~150 MB of hashing at 9.5k blocks.
    pub hash_to_height: HashMap<TFCHash, BftHeight64, BuildHasherDefault<Blake3HashFold>>,
    /// The newest decided height and what follows from it, replaced whole with each decision so
    /// a reader on any thread sees one decision's state or the next, never a mix. `None` before
    /// genesis is decided.
    pub tip: Option<Arc<DecidedTip>>,
    /// The roster for the next height to decide: the stakes at the tip's snapshot, or the last
    /// positive-stake roster when the new aggregate has no positive power (see `apply_decision`).
    pub roster: Vec<RosterMember>,
    /// Who voted at each decided height, indexed like `blocks`: what checking that height's
    /// certificate needs. Heights with the same voting roster share one entry.
    pub voting_rosters: Vec<Arc<VotingRoster>>,
    /// True once tenderlink is running.
    pub is_activated: bool,
}

impl BftChain {
    /// A chain with nothing decided.
    pub fn new() -> Self {
        Self {
            blocks: HeldBlocks::new(),
            certificate_history: History::new(Layer::Bft),
            hash_to_height: HashMap::default(),
            tip: None,
            roster: Vec::new(),
            voting_rosters: Vec::new(),
            is_activated: false,
        }
    }

    /// Resolve the cited TFC and its voting roster by the same decided index.
    /// A valid certificate may differ from the one this node assembled locally.
    pub(crate) fn history_leaf(&self, pointer: &FatPointerToTFC) -> Option<Leaf> {
        let index = *self.hash_to_height.get(&pointer.points_at_block_hash())?;
        if pointer.get_vote_template().height != index {
            return None;
        }
        let roster = self.voting_rosters.get(index.index())?;
        if !pointer.certificate.positions().all(|position| position < roster.roster.len()) {
            return None;
        }
        Leaf::from_pointer(pointer)
    }

    /// The root of a proposal is independent of the votes it will receive.
    /// Use the actual predecessor certificate carried by this proposal.
    /// Genesis has no predecessor, so its history is empty.
    pub fn next_history(&self, parent: &FatPointerToTFC) -> Result<History, &'static str> {
        let mut history = self.certificate_history.clone();
        let Some(tip) = &self.tip else { return Ok(history) };
        if parent.points_at_block_hash() != tip.block_hash {
            return Err("predecessor certificate does not name the BFT tip");
        }
        let leaf = self.history_leaf(parent).ok_or("invalid predecessor signer bitmap or height")?;
        history.extend(Some(leaf)).map_err(|_| "invalid BFT history extension")?;
        Ok(history)
    }

    fn checked_history(&self, block: &TFC) -> Result<History, &'static str> {
        let next = self.next_history(&block.previous_block_fat_ptr)?;
        if block.version != TFC_VERSION || block.fat_pointer_history_root != next.root() {
            return Err("wrong TFC version or predecessor history root");
        }
        Ok(next)
    }

    /// The certificate of the newest decided block, or the null pointer before genesis.
    pub fn fat_pointer_to_tip(&self) -> FatPointerToTFC {
        self.tip.as_ref().map_or_else(FatPointerToTFC::null, |tip| tip.certificate.clone())
    }

    /// The newest decided block's hash: what the next block's previous-block pointer names. The
    /// null pointer's before genesis.
    pub fn tip_block_hash(&self) -> TFCHash {
        self.tip.as_ref().map_or_else(|| FatPointerToTFC::null().points_at_block_hash(), |tip| tip.block_hash)
    }

    /// The identities of `fat_pointer`'s signers, by this chain's roster at the BFT height it
    /// names; empty when that height is not decided here. A certificate names its signers by
    /// roster position, so it means nothing without its height's roster.
    pub fn signer_identities(&self, fat_pointer: &FatPointerToTFC) -> Vec<PubKeyID> {
        let height = fat_pointer.get_vote_template().height;
        usize::try_from(height.0)
            .ok()
            .and_then(|height| self.voting_rosters.get(height))
            .map(|voting| voting.signer_identities(&fat_pointer.certificate))
            .unwrap_or_default()
    }

    /// Rule B1. Only a chain without a decided genesis has no snapshot.
    pub fn bft_final_snapshot(&self) -> Option<BftFinalSnapshot> {
        self.tip.as_ref().map(|tip| tip.final_snapshot)
    }
}

/// The first header in a TFC names its parent by hash, even if Zebra discarded that branch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BftFinalSnapshot {
    pub hash: Hash,
    /// Known for live decisions. Historical replay may lack the corresponding PoW block.
    pub height: Option<Height>,
}

/// The newest decided BFT height and everything that follows from it. A decision builds one and
/// swaps it in under the same lock that adds the block, so the next height's roster can never be
/// read from a chain that has the block but not yet the stakes at its snapshot.
#[derive(Clone, Debug)]
pub struct DecidedTip {
    pub height: BftHeight64,
    pub block_hash: TFCHash,
    /// The decided block's certificate: what miners cite for the tip.
    pub certificate: FatPointerToTFC,
    /// The PoW block named by this decision, independently of local finality.
    pub final_snapshot: BftFinalSnapshot,
    /// Last known snapshot height used to reconstruct the next roster during historical replay.
    pub roster_watermark: Option<Height>,
    /// The roster tenderlink is handed for the next height, sorted.
    pub next_roster: Vec<SortedRosterMember>,
    /// Who votes on the next height, under which namespace and quorum rule: what a certificate
    /// for it is checked against.
    pub next_voting: Arc<VotingRoster>,
}

/// The finalizers who vote at a BFT height and how their votes are read: the namespace they sign
/// under and whether their stake must reach the strict quorum. A certificate for a block at that
/// height is checked against these, so they are kept per decided height: the stake they come
/// from is the stake at a snapshot a later reader may no longer hold.
#[derive(Debug)]
pub struct VotingRoster {
    /// The active part of the roster, in roster order: at most the network's
    /// `active_roster_max_n` members, cut when the roster is built. Nobody past them votes,
    /// and the whole roster is as long as the bond set.
    pub roster: Vec<SortedRosterMember>,
    pub vote_namespace: VoteNamespace,
}

impl PartialEq for VotingRoster {
    fn eq(&self, other: &Self) -> bool {
        self.vote_namespace == other.vote_namespace
            && self.roster.len() == other.roster.len()
            && self.roster.iter().zip(&other.roster).all(|(a, b)| {
                (a.pub_key, a.stake, a.key_version, &a.hot_key) == (b.pub_key, b.stake, b.key_version, &b.hot_key)
            })
    }
}

impl VotingRoster {
    /// The identity and hot key of the member at `position` of this roster: the member a
    /// certificate's signer bitmap names by that bit.
    pub fn member_at(&self, position: usize) -> Option<(PubKeyID, &tenderlink::engine::PublicKey)> {
        self.roster.get(position).map(|member| (member.pub_key, &member.hot_key))
    }

    /// Whether every signature of `fat_pointer` verifies under the hot key of the member its bit
    /// names; a bit past the roster's end fails, and so does a certificate nobody signed.
    pub fn signatures_are_valid(&self, fat_pointer: &FatPointerToTFC) -> bool {
        fat_pointer.validate_signatures_with(&self.vote_namespace, |position| self.member_at(position))
    }

    /// The identities of `certificate`'s signers; see [`signer_identities_in`].
    pub fn signer_identities(&self, certificate: &Certificate) -> Vec<PubKeyID> {
        signer_identities_in(&self.roster, certificate)
    }
}

/// The identities of `certificate`'s signers by `roster`, the active roster of its height in
/// roster order, for reports and displays: a bit past the roster's end, which no valid
/// certificate has, names nobody and is left out.
pub fn signer_identities_in(roster: &[SortedRosterMember], certificate: &Certificate) -> Vec<PubKeyID> {
    certificate.positions().filter_map(|position| roster.get(position)).map(|member| member.pub_key).collect()
}

/// How many of the newest decided TFCs stay in memory. A block weighs about 15 KB, and
/// rules about the tip read only the last few; what reads further back (a PoW block that cites
/// an old TFC during catch-up, the visualizer's history) reads the database.
pub const TFCS_HELD: usize = 1024;

/// The decided TFCs, holding the newest `TFCS_HELD` of them. Lengths and heights
/// are those of the whole decided chain, so a height below `base` is decided but not held.
#[derive(Debug)]
pub struct HeldBlocks {
    /// The height of the oldest held block: how many blocks are in the database only.
    base: usize,
    held: VecDeque<TFC>,
}

impl HeldBlocks {
    pub const fn new() -> Self {
        Self { base: 0, held: VecDeque::new() }
    }

    /// How many heights are decided, held or not: the next height to decide.
    pub fn len(&self) -> usize {
        self.base + self.held.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The lowest height held in memory.
    pub fn base(&self) -> usize {
        self.base
    }

    /// The newest decided block.
    pub fn last(&self) -> Option<&TFC> {
        self.held.back()
    }

    /// The block at `height` if it is held: `None` below `base` as well as past the tip.
    /// `decided_block` also reads the ones below.
    pub fn get(&self, height: usize) -> Option<&TFC> {
        self.held.get(height.checked_sub(self.base)?)
    }

    /// The held blocks with their heights, oldest first.
    pub fn held(&self) -> impl DoubleEndedIterator<Item = (usize, &TFC)> {
        self.held.iter().enumerate().map(|(i, block)| (self.base + i, block))
    }

    /// Appends the block of the next height, letting go of the oldest held one past the limit.
    pub fn push(&mut self, block: TFC) {
        self.held.push_back(block);
        if self.held.len() > TFCS_HELD {
            self.held.pop_front();
            self.base += 1;
        }
    }
}

impl Default for HeldBlocks {
    fn default() -> Self {
        Self::new()
    }
}

/// The database the decided chain is stored in, for reading back what memory no longer holds.
/// Set when the runner is made.
static BFT_DB: RwLock<Option<ZebraDb>> = RwLock::new(None);

/// The decided block at `height`: the one held in memory, or the stored one below those.
pub fn decided_block(chain: &BftChain, height: usize) -> Option<Cow<'_, TFC>> {
    match chain.blocks.get(height) {
        Some(block) => Some(Cow::Borrowed(block)),
        None if height < chain.blocks.base() => {
            let db = BFT_DB.read().unwrap();
            db.as_ref()?.bft_decision(BftHeight::try_from(BftHeight64::from_index(height)).ok()?).map(|decision| Cow::Owned(decision.block))
        }
        None => None,
    }
}

/// The decided block with this hash, held or stored.
pub fn decided_block_by_hash(chain: &BftChain, hash: TFCHash) -> Option<Cow<'_, TFC>> {
    decided_block(chain, chain.hash_to_height.get(&hash)?.index())
}

/// The decided blocks of `count` heights from `from` on, held or stored: for a reader that walks
/// the history (the visualizer). Shorter than `count` where the chain or the database ends.
pub fn decided_blocks(chain: &BftChain, from: usize, count: usize) -> Vec<TFC> {
    let mut blocks = Vec::new();
    let stored_n = chain.blocks.base().saturating_sub(from).min(count);
    if stored_n > 0 {
        let db = BFT_DB.read().unwrap();
        let (Some(db), Ok(from), Ok(stored_n)) = (db.as_ref(), BftHeight::try_from(BftHeight64::from_index(from)), u32::try_from(stored_n)) else {
            return blocks;
        };
        blocks.extend(db.bft_decisions(from, stored_n, usize::MAX, true).into_iter().map(|decision| decision.block));
        if blocks.len() < stored_n as usize {
            return blocks;
        }
    }
    blocks.extend((from + blocks.len()..from + count).map_while(|height| chain.blocks.get(height).cloned()));
    blocks
}

static BFT_CHAIN: LazyLock<RwLock<BftChain>> = LazyLock::new(|| {
    RwLock::new(BftChain::new())
});

/// The decided bft-chain. Written only by the sync thread; never hold the guard across an await.
pub fn bft_chain() -> &'static RwLock<BftChain> {
    &BFT_CHAIN
}

/// A late validator or status callback must never refill either queue after B4.
/// Check the stop condition and modify the queues under the same lock.
#[derive(Default)]
struct MissingBlocks {
    /// Proposers can request arbitrary snapshots, so these requests expire and are bounded.
    requested: HashMap<Hash, std::time::Instant>,
    /// Only verified decisions and their ancestors qualify for the reorg-limit check.
    /// They stay queued until found or until the node drops BFT.
    decided: HashSet<Hash>,
    /// The wait continues as a missing block is replaced by its parent.
    waiting: Option<(std::time::Instant, std::time::Instant)>,
    /// Why BFT stopped and when we last reported it. The stop lasts as long as the process.
    dropped: Option<(String, std::time::Instant)>,
}

static MISSING: LazyLock<Mutex<MissingBlocks>> = LazyLock::new(Default::default);

fn mark_decided_missing(hash: Hash) {
    let mut missing = MISSING.lock().unwrap();
    if missing.dropped.is_none() {
        missing.decided.insert(hash);
    }
}

fn promote_requested_block(hash: Hash) {
    let mut missing = MISSING.lock().unwrap();
    if missing.requested.contains_key(&hash) {
        missing.decided.insert(hash);
    }
}

/// Thirty seconds is many BFT ticks and a few rounds; not measured against a live network.
const MISSING_POW_BLOCK_FRESHNESS: std::time::Duration = std::time::Duration::from_secs(30);

/// Honest validation needs a handful of hashes at once: the snapshot of each proposal in play and
/// the parent's snapshot. Not measured; it only has to sit above that and well below the download
/// budget.
const MAX_MISSING_POW_BLOCKS: usize = 16;

fn needs_pow_block(hash: Hash) -> (TMStatus, TMStatusReason) {
    let mut missing = MISSING.lock().unwrap();
    if missing.dropped.is_some() {
        return (TMStatus::Fail, TMStatusReason::BftDropped);
    }
    note_missing_pow_block(&mut missing.requested, hash, super::clock());
    (TMStatus::Fail, TMStatusReason::NeedsBlock { hash: zcash_primitives::block::BlockHash(hash.0) })
}

/// Ask for `hash` as of `now`, evicting the least recently asked-for other hash past the cap.
fn note_missing_pow_block(missing: &mut HashMap<Hash, std::time::Instant>, hash: Hash, now: std::time::Instant) {
    missing.insert(hash, now);
    if missing.len() > MAX_MISSING_POW_BLOCKS {
        let stalest = missing
            .iter()
            .filter(|(other, _)| **other != hash)
            .min_by_key(|(_, asked)| **asked)
            .map(|(other, _)| *other)
            .expect("the map holds more than the cap, so more than the hash just asked for");
        missing.remove(&stalest);
    }
}

/// Drop the hashes that are known now, or that no validation has asked for within the window.
fn retain_missing_pow_blocks(
    missing: &mut HashMap<Hash, std::time::Instant>,
    now: std::time::Instant,
    is_known: impl Fn(Hash) -> bool,
) {
    missing.retain(|hash, asked| now.saturating_duration_since(*asked) < MISSING_POW_BLOCK_FRESHNESS && !is_known(*hash));
}

pub(super) fn missing_pow_blocks(read_state: &ReadState) -> Vec<Hash> {
    // Known conflicting quorums are reported again every DROPPED_BFT_REPORT_INTERVAL.
    {
        let mut last = CONFLICTING_QUORUMS_LAST_REPORTED.lock().unwrap();
        if last.is_some_and(|at| at.elapsed() >= DROPPED_BFT_REPORT_INTERVAL) {
            *last = Some(std::time::Instant::now());
            for (conflict, _) in CONFLICTING_QUORUMS_REPORTED.lock().unwrap().iter() {
                tracing::error!(
                    "crosslink: CONFLICTING BFT QUORUM at height {} is still known: this node stored block {}, \
                     and {} block {}. Report this with both block hashes.",
                    conflict.height, conflict.stored, conflict.seen_as, conflict.other,
                );
            }
        }
    }
    // A dropped BFT is reported again every DROPPED_BFT_REPORT_INTERVAL.
    let mut queues = MISSING.lock().unwrap();
    if let Some((message, last_report)) = queues.dropped.as_mut() {
        if last_report.elapsed() >= DROPPED_BFT_REPORT_INTERVAL {
            tracing::error!("{message}");
            *last_report = std::time::Instant::now();
        }
        return Vec::new();
    }
    let MissingBlocks { requested: missing, decided, waiting, .. } = &mut *queues;
    retain_missing_pow_blocks(missing, super::clock(), |hash| read_state.known_block(hash).is_some());
    decided.retain(|hash| read_state.known_block(*hash).is_none());
    metrics::gauge!("state.crosslink.bft_decided_missing_pow_blocks").set(decided.len() as f64);
    let report = decided_missing_report(waiting, decided.len(), super::clock());
    if let (Some(waited), Some(example)) = (report, decided.iter().next()) {
        tracing::warn!(
            "crosslink: BFT has waited {} min for {} PoW block(s) on the decided chain that no peer has \
             supplied (one is {example}); it finalizes nothing until they arrive. Check that this node \
             has peers holding that chain.",
            waited.as_secs() / 60, decided.len(),
        );
    }
    missing.keys().chain(decided.iter().filter(|hash| !missing.contains_key(*hash))).copied().collect()
}

/// How long the decided chain has waited, when that is due to be reported again: every
/// `DROPPED_BFT_REPORT_INTERVAL` while `missing` blocks are still missing, as a dropped BFT is.
/// The start of a wait is not reported here; restore and parking say so when it begins.
fn decided_missing_report(
    waiting: &mut Option<(std::time::Instant, std::time::Instant)>,
    missing: usize,
    now: std::time::Instant,
) -> Option<std::time::Duration> {
    if missing == 0 {
        *waiting = None;
        return None;
    }
    let (since, last_report) = waiting.get_or_insert((now, now));
    if now.saturating_duration_since(*last_report) < DROPPED_BFT_REPORT_INTERVAL {
        return None;
    }
    *last_report = now;
    Some(now.saturating_duration_since(*since))
}

pub(crate) fn is_decided_missing_pow_block(hash: Hash) -> bool {
    MISSING.lock().unwrap().decided.contains(&hash)
}

/// Move the search for where the decided chain joins this node's chains from `hash` to its parent.
pub(super) fn decided_missing_pow_block_needs_parent(hash: Hash, parent: Hash) {
    let mut queues = MISSING.lock().unwrap();
    if queues.dropped.is_none() {
        queues.decided.remove(&hash);
        queues.decided.insert(parent);
    }
}

const DROPPED_BFT_REPORT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(600);

/// Close signing and network handoff synchronously, even if the task is in a poll
/// that will finish after cancellation. A new process restores the stop from its DB.
static PARTICIPATION: LazyLock<tenderlink::engine::runtime::Participation> =
    LazyLock::new(tenderlink::engine::runtime::Participation::default);

/// The running Tenderlink task, cancelled after its output has been disabled.
static TENDERLINK_TASK: Mutex<Option<tokio::task::AbortHandle>> = Mutex::new(None);

/// Whether the runner still has a registered Tenderlink task at a trace boundary.
pub(crate) fn has_tenderlink_task() -> bool {
    TENDERLINK_TASK.lock().unwrap().is_some()
}

/// Whether this node has stopped taking part in BFT (see `drop_bft`).
pub fn bft_is_dropped() -> bool {
    MISSING.lock().unwrap().dropped.is_some()
}

/// Recovery has an unresolved certified decision and has not yet shown it can resume safely.
pub fn bft_is_suspended() -> bool {
    PARTICIPATION.suspended()
}

/// An unapplied durable row has priority over any later parked decision.
/// The active writer is the sole publisher of both tips.
pub(crate) fn unresolved_decision(db: &ZebraDb) -> Option<TFCHash> {
    if bft_is_suspended() {
        if let Some(row) = BftHeight::try_from(next_height()).ok().and_then(|h| db.bft_decision(h)) {
            return Some(row.block.blake3_hash());
        }
    }
    db.bft_pending().map(|(_, hash)| hash)
}

/// Recheck on replay and before a changed PoW selection can advance fin.
/// A permanent B4 stop can never be released here.
pub(crate) fn resume_if_reconstructed(writer: &WriteBlockWorkerTask) {
    if bft_is_suspended()
        && !BftHeight::try_from(next_height()).is_ok_and(|h| writer.finalized_state.db.bft_history_from(h))
        && writer.finalized_state.db.bft_pending().is_none()
        && !writer.crosslink_at_commit_boundary()
    {
        PARTICIPATION.resume();
    }
}

/// Stop BFT on this node because following Π_bft needs `decided`, a block on the decided chain
/// that this node can no longer hold.
///
/// The record is written first, and the depth commit calls this before the commit that leaves
/// the block behind. A restart without it could not tell this state from a decided snapshot that
/// was only lost with the non-finalized state, and would resume BFT waiting for a block no peer
/// can give it.
pub(crate) fn drop_bft(reason: String, decided: (Height, Hash), db: &ZebraDb) {
    if bft_is_dropped() {
        return;
    }
    // Fence output before recording the conflict, including during the DB write.
    PARTICIPATION.stop();
    if let Err(err) = db.write_crosslink_bft_dropped(decided.0, decided.1) {
        network_trace::finality::record_stop_write_failure(decided.1);
        tracing::error!(
            "crosslink: could not record that BFT was dropped over block {} at height {}: {err}",
            decided.1, decided.0 .0,
        );
        // A read may see a batch whose sync failed. It cannot establish that
        // the marker will survive a crash, so do not cross the PoW boundary.
        std::process::abort();
    }
    // A successful synced write must contain the exact conflict marker.
    // Without it a restart could forget the stop after the PoW boundary.
    if db.crosslink_bft_dropped() != Some(decided) {
        tracing::error!(
            "crosslink: stopping the node because the BFT stop record for block {} at \
             height {} is not durable",
            decided.1, decided.0 .0,
        );
        std::process::abort();
    }
    stop_bft(reason, db.path());
}

/// Stop BFT on this node, with `reason` in the standing report.
fn stop_bft(reason: String, db_path: &std::path::Path) {
    PARTICIPATION.stop(); // Also reached directly during restore.
    let mut queues = MISSING.lock().unwrap();
    if queues.dropped.is_some() {
        return;
    }
    let message = format!(
        "crosslink: BFT is stopped on this node. {reason} Following that decision needs a \
         reorganization deeper than {} blocks. The node keeps running as proof of work, without \
         finality. To rejoin BFT, delete {} and resync, or restart with a slash fork rule that has \
         the decision made again.",
        crate::constants::MAX_BLOCK_REORG_HEIGHT, db_path.display(),
    );
    tracing::error!("{message}");
    *queues = MissingBlocks {
        dropped: Some((message, std::time::Instant::now())),
        ..Default::default()
    };
    drop(queues);
    metrics::gauge!("state.crosslink.bft_dropped").set(1.0);
    metrics::gauge!("state.crosslink.bft_decided_missing_pow_blocks").set(0.0);
    if let Some(task) = TENDERLINK_TASK.lock().unwrap().take() {
        task.abort();
    }
}

static RECENCY_STATUS: LazyLock<tokio::sync::watch::Sender<TFLRecencyStatus>> =
    LazyLock::new(|| tokio::sync::watch::channel(TFLRecencyStatus::default()).0);

/// Tenderlink's latest round-state snapshot.
pub fn bft_recency_status() -> TFLRecencyStatus {
    RECENCY_STATUS.borrow().clone()
}

/// Tenderlink's peers, one line each, for display. Tenderlink's task writes it, so it is kept out
/// of `BFT_CHAIN`, which only the sync thread writes.
static BFT_PEER_STRINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Tenderlink's peers, one line each, for display.
pub fn bft_peer_strings() -> Vec<String> {
    BFT_PEER_STRINGS.lock().unwrap().clone()
}

// The sync thread parks a decision while tenderlink waits on its answer, so the engine cannot
// republish the status then: the sync thread publishes this part itself, and the engine copies it.
static PARKED_DECISION_HEIGHT: Mutex<Option<BftHeight64>> = Mutex::new(None);

/// How many times `restore` has run since this node started, for the recency status.
static BFT_RESTORES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// How many distinct conflicting quorums this node has reported, for the recency status.
static CONFLICTING_QUORUMS_SEEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn publish_tenderlink_held(held: bool) {
    RECENCY_STATUS.send_modify(|status| status.tenderlink_held = held);
}

fn publish_parked_decision_height(height: Option<BftHeight64>) {
    *PARKED_DECISION_HEIGHT.lock().unwrap() = height;
    RECENCY_STATUS.send_modify(|status| status.parked_decision_height = height);
}

/// What tenderlink (and the test harness) ask the sync thread.
pub enum BftRequest {
    /// Tenderlink host work owns capacity through the sync queue and its handler. A
    /// cancelled response future must not release capacity still held here.
    Bounded {
        request: Box<BftRequest>,
        permit: tokio::sync::OwnedSemaphorePermit,
    },
    Propose {
        reply: tokio::sync::oneshot::Sender<Option<TFC>>,
    },
    Validate {
        block: TFC,
        reply: tokio::sync::oneshot::Sender<(TMStatus, TMStatusReason)>,
    },
    /// A decision tenderlink reached, to store. Nothing answers it: tenderlink waits for the
    /// published decided tip to pass its height (`DECIDED_TIP`).
    Decided {
        block: TFC,
        fat_pointer: FatPointerToTFC,
    },
    /// A decided block supplied from outside (the test format's `LoadPoS`): validated and stored
    /// exactly as a tenderlink decision.
    ForceFeed {
        block: Arc<TFC>,
        fat_pointer: FatPointerToTFC,
        require_certificate: bool,
        reply: tokio::sync::oneshot::Sender<Result<(), String>>,
    },
}

/// One budget across tenderlink's proposal and decision requests, including work whose
/// originating runtime future was cancelled while the sync thread was busy. Validation
/// does not come here: it runs on tenderlink's validator thread ([`validate_proposal_body`]).
const BFT_HOST_REQUEST_LIMIT: usize = 4;
static BFT_HOST_REQUESTS: LazyLock<Arc<tokio::sync::Semaphore>> =
    LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(BFT_HOST_REQUEST_LIMIT)));

/// What the running tenderlink engine has sent and signed, for the `bft.pq_stats` line each decision
/// logs (PoC: the post-quantum run measures bandwidth and signing through it).
static TENDERLINK_METRICS: LazyLock<Arc<tenderlink::engine::runtime::RuntimeMetrics>> = LazyLock::new(Default::default);

/// Logs the certificate this node's engine just decided, by signer count, scheme tags and section
/// size, what the engine has sent and signed so far with `keys`, and whose votes it verified at
/// that height.
fn log_pq_stats(height: u32, fat_pointer: &FatPointerToTFC, voting: &VotingRoster, keys: Option<&tenderlink::engine::HotKeys>) {
    let signatures = fat_pointer.certificate.signatures();
    let tags: Vec<String> = signatures.iter().map(|s| s.as_bytes()[0].to_string()).collect();
    let sig_bytes: Vec<String> = signatures.iter().map(|s| s.as_bytes().len().to_string()).collect();
    let signer_ids: Vec<String> = voting.signer_identities(&fat_pointer.certificate).iter().map(|id| hex::encode(&id.0[..4])).collect();
    let m = TENDERLINK_METRICS.snapshot();
    let o = m.offered;
    let sent_bytes = o.hello.bytes + o.status.bytes + o.bare_votes.bytes + o.evidence.bytes;
    let sent_messages = o.hello.messages + o.status.messages + o.bare_votes.messages + o.evidence.messages;
    let (identity, signatures, signing_us, signed_as_version, newest, cosignatures) = keys.as_ref().map_or((String::new(), 0, 0, 0, 0, 0), |k| {
        (hex::encode(&k.identity()[..4]), k.signatures(), k.signing_time().as_micros() as u64, k.signed_as_version(), k.newest(), k.cosignatures())
    });
    let (cosignatures_verified, cosignatures_stripped, votes_refused, proposals_refused, evidence_bundles) = keys.as_ref().map_or((0, 0, 0, 0, 0), |k| {
        let watch = k.watch();
        (watch.cosignatures_verified(), watch.cosignatures_stripped(), watch.votes_refused(), watch.proposals_refused(), watch.evidence_len())
    });
    // Whose votes at the certificate's own height this node verified, by identity and key version:
    // a member left out of the certificate's quorum still shows here if its votes arrived.
    let verified_at = keys.as_ref().map(|k| k.watch().votes_verified_at(BftHeight64(u64::from(height)))).unwrap_or_default();
    let mut voters: Vec<String> = verified_at.iter().map(|(identity, version)| format!("{}:{version}", hex::encode(&identity[..4]))).collect();
    voters.sort();
    tracing::info!(
        name: "bft.pq_stats", height, identity, signers = fat_pointer.certificate.len(), signer_ids = signer_ids.join(","), sig_tags = tags.join(","),
        sig_bytes = sig_bytes.join(","), certificate_bytes = fat_pointer.certificate.serialized_size(),
        sent_bytes, sent_messages, bare_vote_bytes = o.bare_votes.bytes, bare_votes = o.bare_votes.messages,
        evidence_bytes = o.evidence.bytes, status_bytes = o.status.bytes, hello_bytes = o.hello.bytes,
        received_bytes = m.received.bytes, received_messages = m.received.messages,
        signatures, signing_us, signed_as_version, newest, cosignatures, cosignatures_verified, cosignatures_stripped, votes_refused, proposals_refused, evidence_bundles,
        verified_voters = voters.join(","),
    );
}

/// Independently sample best, then fin, for feedback trace bounds. These reads
/// are not an atomic PoW view and do not describe a later signing moment.
fn feedback_view(read_state: &ReadState) -> (Option<Hash>, Option<Hash>) {
    (read_state.best_tip().map(|(_, hash)| hash), super::fin::fin().map(|(_, hash)| hash))
}
fn feedback_hash(hash: Option<Hash>) -> String {
    hash.map_or_else(|| "-".to_owned(), |hash| hash.to_string())
}
fn feedback_reason(reason: TMStatusReason) -> String {
    match reason {
        TMStatusReason::None => "None".to_owned(),
        TMStatusReason::NeedsBlock { hash } => format!("NeedsBlock:{}", Hash(hash.0)),
        TMStatusReason::BftDropped => "BftDropped".to_owned(),
        TMStatusReason::ValidatorUnreachable => "ValidatorUnreachable".to_owned(),
        TMStatusReason::GenesisNotDerivable => "GenesisNotDerivable".to_owned(),
        TMStatusReason::CertificateUnproven => "CertificateUnproven".to_owned(),
    }
}

/// Tenderlink's validity answer for a proposal body, yes or no (#521); a "no" carries why, and a
/// missing PoW block is queued for fetching ([`needs_pow_block`]). Runs on tenderlink's validator
/// thread: it reads the BFT chain under its lock and the PoW chains through `read_state`.
fn validate_proposal_body(rules: &BftRules, read_state: &ReadState, bytes: &[u8]) -> (TMStatus, TMStatusReason) {
    if bft_is_dropped() {
        return (TMStatus::Fail, TMStatusReason::BftDropped);
    }
    let Some(block) = TFC::from_proposal_bytes(bytes) else {
        tracing::error!("tenderlink payload is not a canonically encoded TFC with its parent's signatures.");
        return (TMStatus::Fail, TMStatusReason::None);
    };
    let chain = BFT_CHAIN.read().unwrap();
    rules.validate(&chain, read_state, &block)
}

fn bounded_request(request: BftRequest, permit: tokio::sync::OwnedSemaphorePermit) -> BftRequest {
    BftRequest::Bounded { request: Box::new(request), permit }
}

fn send_request(request: BftRequest) -> bool {
    // Counted before it is sent, so the handler cannot take it off first.
    BFT_REQUESTS_IN_FLIGHT.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    let sent = match super::SYNC_WAKE_SENDER.get() {
        Some(tx) => tx.send(super::SyncWake::Bft(request)).is_ok(),
        None => false,
    };
    if !sent {
        BFT_REQUESTS_IN_FLIGHT.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
    sent
}

/// Requests tenderlink has sent the sync thread that the thread has not finished handling: a
/// proposal or validation it waits on, a decision whose row and tip are still to be written.
static BFT_REQUESTS_IN_FLIGHT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// How many requests tenderlink has sent the sync thread that it has not finished handling, plus
/// a validation tenderlink's validator thread has not answered yet. At
/// zero the node has answered everything the engine asked of it, so what the engine does next
/// depends on the engine alone: a test waits for zero before it moves the clock on.
pub fn bft_requests_in_flight() -> u32 {
    BFT_REQUESTS_IN_FLIGHT.load(std::sync::atomic::Ordering::Acquire) + tenderlink::engine::validator::outstanding()
}

/// Takes a request off [`BFT_REQUESTS_IN_FLIGHT`] when its handling ends, by any return.
struct RequestHandled;

impl Drop for RequestHandled {
    fn drop(&mut self) {
        BFT_REQUESTS_IN_FLIGHT.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// Store a decided block supplied from outside, as if tenderlink had decided it: the block and its
/// certificate.
///
/// `importing_prefix` marks a TFC from a chain prefix file (`import-chain`). Every one but the
/// genesis is admitted on its certificate: a quorum of the height's active roster, with the
/// roster's stake checked.
pub async fn force_feed_tfc(block: Arc<TFC>, fat_pointer: FatPointerToTFC, importing_prefix: bool) -> Result<(), String> {
    let (reply, rx) = tokio::sync::oneshot::channel();
    let require_certificate = importing_prefix && block.height != BftHeight(0);
    let request = BftRequest::ForceFeed { block, fat_pointer, require_certificate, reply };
    if !send_request(request) {
        return Err("new_network is not running".to_string());
    }
    rx.await.map_err(|_| "new_network dropped the force-feed reply".to_string())?
}

/// Ask the live proposal handler for a snapshot without signing or deciding the proposal.
pub async fn proposal_snapshot() -> Result<Option<Hash>, String> {
    let (reply, rx) = tokio::sync::oneshot::channel();
    if !send_request(BftRequest::Propose { reply }) {
        return Err("new_network is not running".to_string());
    }
    let proposal = rx.await.map_err(|_| "new_network dropped the proposal reply".to_string())?;
    Ok(proposal.map(|block| Hash(block.snapshot_block_hash().0)))
}

/// Whether `block` is valid on the current BFT chain: the check a proposal gets, answered at
/// once, with nothing stored or decided.
pub async fn validate_tfc(block: TFC) -> Result<(TMStatus, TMStatusReason), String> {
    let (reply, rx) = tokio::sync::oneshot::channel();
    if !send_request(BftRequest::Validate { block, reply }) {
        return Err("new_network is not running".to_string());
    }
    rx.await.map_err(|_| "new_network dropped the validate reply".to_string())
}

/// `block` with its parent pointer a certificate for the height below, keeping the hash, round and
/// signers it can.
#[cfg(test)]
fn with_parent_certificate(mut block: TFC) -> TFC {
    use zcash_primitives::bft::scheme::TaggedSignature;
    let Some(parent) = block.height.0.checked_sub(1) else {
        block.previous_block_fat_ptr = FatPointerToTFC::null();
        block.set_parent_history(&History::new(Layer::Bft));
        return block;
    };
    let pointer = &block.previous_block_fat_ptr;
    let hash = match pointer.points_at_block_hash() {
        TFCHash([0, ..]) => TFCHash([0x5a; 32]),
        hash => hash,
    };
    let (round, certificate) = if parent == 0 {
        (0, Certificate::EMPTY)
    } else if pointer.certificate.is_empty() {
        (0, Certificate::from_signers([(0, TaggedSignature::ed25519([3; 64]))]).unwrap())
    } else {
        (pointer.get_vote_template().round as u32 & (u32::MAX >> 1), pointer.certificate.clone())
    };
    block.previous_block_fat_ptr = FatPointerToTFC::from_parts(hash, BftHeight64(parent.into()), round, certificate);
    block
}

/// Everything BFT needs from outside the state: the node's finalizer identity, where it listens,
/// and who to connect to. The decided chain is persisted in the finalized database.
pub struct BftLaunch {
    pub max_bft_addresses: usize,
    /// How this node sends its proposals' bodies (`state.bft_payload_mode`).
    pub payload_mode: tenderlink::engine::runtime::PayloadMode,
    /// The node's hot keys, which name its identity: tenderlink signs with the version its roster seat
    /// names and co-signs with the newest.
    pub hot_keys: tenderlink::engine::HotKeys,
    /// `ip:port`. Once `network` is set, tenderlink speaks with the node's key on the node's
    /// port, and this matters only in that it must parse: tenderlink uses its endpoint's port
    /// alone.
    pub public_address: String,
    /// The node's own transport, key, port and initial peers, which tenderlink shares with the
    /// base protocol. Filled in by `new_network::sync`; `None` gives tenderlink a transport of
    /// its own, keyed by `public_address` as before.
    pub network: Option<BftNetwork>,
    /// This node's signing image, in its seed's directory (`signing_image::image_path_for_seed`),
    /// so the record of what the key signed stays with it.
    pub image_path: std::path::PathBuf,
    /// The file each equivocation evidence bundle is appended to as tenderlink records it
    /// (`KeyWatch::log_evidence_to`), so a restart loses none; `None` keeps them in memory only.
    pub evidence_log: Option<std::path::PathBuf>,
}

/// The name of the cold key's salt state file, beside the node's seed
/// ([`cold_salt_path_for_seed`]).
pub const COLD_SALT_FILE_NAME: &str = "blincs.salt";

/// Where a node whose seed is the file `seed` keeps its BLINCS cold key's salt state: beside the
/// seed, which its cold key derives from.
pub fn cold_salt_path_for_seed(seed: &std::path::Path) -> std::path::PathBuf {
    seed.with_file_name(COLD_SALT_FILE_NAME)
}

/// How far above the hot-key version in force a node prepares a certificate
/// ([`NodeFinalizerKeys::prepare_hot_key_certificate`]); node policy, not consensus.
pub const HOT_KEY_VERSION_STEP_MAX: u64 = 1024;

/// A node's finalizer keys on one chain, from its secret (PoC shortcut S5: the cold key lives on
/// the node). The secret's cold seed gives the BLINCS cold key and, on the chain, the intent
/// secret and so the identity (`zcash_primitives::bft::identity`); its hot keys derive from the
/// secret by version.
#[derive(Clone)]
pub struct NodeFinalizerKeys {
    /// What tenderlink signs with: the identity's hot keys, by version.
    pub hot_keys: tenderlink::engine::HotKeys,
    /// What certifies the hot keys: the custody of the BLINCS cold key, which signs requests
    /// ([`NodeFinalizerKeys::prepare_hot_key_certificate`]) with its salt state file
    /// re-initialised before each signature. Another custody can sign them instead.
    pub cold_signer: Arc<zcash_primitives::bft::cold_sign::SeedColdSigner>,
    /// The identity on `chain_id`, with the cold key's hash and the intent secret it commits to.
    pub cold_identity: zcash_primitives::bft::identity::ColdIdentity,
    /// The genesis block hash of the chain the identity is on, which certificates name.
    pub chain_id: [u8; 32],
}

impl NodeFinalizerKeys {
    /// The keys a node derives from `secret` on the chain `chain_id`, its cold key's salt state
    /// in the file `cold_salt` ([`NodeFinalizerKeys::from_secret_counted`] with no counter).
    pub fn from_secret(secret: &[u8; 32], chain_id: [u8; 32], cold_salt: std::path::PathBuf) -> NodeFinalizerKeys {
        NodeFinalizerKeys::from_secret_counted(secret, chain_id, cold_salt, None)
    }

    /// The keys derived from `secret` on the chain `chain_id`: the cold key, the identity and hot
    /// keys of [`zcash_primitives::bft::hot_key::NODE_HOT_KEY_SCHEME`], the only scheme a
    /// certificate may name, from version 0. The identity grinds the intent secret
    /// (about a fifth of a second), unless `intent_counter` is the counter an earlier grind found
    /// and its candidate passes the stamp (`ColdIdentity::from_intent_counter`).
    pub fn from_secret_counted(
        secret: &[u8; 32],
        chain_id: [u8; 32],
        cold_salt: std::path::PathBuf,
        intent_counter: Option<u64>,
    ) -> NodeFinalizerKeys {
        let cold_key = zcash_primitives::bft::scheme::ColdSecretKey::from_cold_seed(&zcash_primitives::bft::hot_key::node_cold_seed(secret));
        NodeFinalizerKeys::from_cold_key(secret, cold_key, chain_id, cold_salt, intent_counter)
    }

    /// [`NodeFinalizerKeys::from_secret_counted`] with the cold key `secret` derives (from
    /// `zcash_primitives::bft::hot_key::node_cold_seed`) given, so a test can make it without its
    /// signing cache (`ColdSecretKey::from_cold_seed_and_public_key`).
    pub fn from_cold_key(
        secret: &[u8; 32],
        cold_key: zcash_primitives::bft::scheme::ColdSecretKey,
        chain_id: [u8; 32],
        cold_salt: std::path::PathBuf,
        intent_counter: Option<u64>,
    ) -> NodeFinalizerKeys {
        use zcash_primitives::bft::{cold_sign::SeedColdSigner, hot_key, identity::ColdIdentity};
        let cold_seed = hot_key::node_cold_seed(secret);
        let taken = intent_counter
            .and_then(|counter| ColdIdentity::from_intent_counter(&cold_seed, &chain_id, &cold_key.public_key(), counter));
        let cold_identity = taken.unwrap_or_else(|| ColdIdentity::derive(&cold_seed, &chain_id, &cold_key.public_key()));
        // The identity hangs on the counter, so the operator sees which one the node took.
        match (intent_counter, taken.is_some()) {
            (Some(configured), true) => tracing::info!(name: "finalizer.intent_counter", configured, taken = true, counter = cold_identity.intent_counter),
            (Some(configured), false) => tracing::warn!(name: "finalizer.intent_counter", configured, taken = false, counter = cold_identity.intent_counter,
                "the configured intent counter's candidate fails the stamp on this chain, so the node ground its own"),
            (None, _) => tracing::info!(name: "finalizer.intent_counter", taken = false, counter = cold_identity.intent_counter),
        }
        let cold_signer = SeedColdSigner::with_key(cold_seed, cold_key, cold_salt);
        assert!(cold_signer.knows_identity(chain_id, cold_identity), "the identity was derived from this cold seed");
        NodeFinalizerKeys {
            hot_keys: tenderlink::engine::HotKeys::derived(cold_identity.identity, hot_key::NODE_HOT_KEY_SCHEME, hot_key::node_hot_key_seed(secret), 0),
            cold_signer: Arc::new(cold_signer),
            cold_identity,
            chain_id,
        }
    }

    pub fn identity(&self) -> PubKeyID {
        PubKeyID(self.hot_keys.identity())
    }

    /// The request for the certificate of this node's hot key of `key_version` on its chain,
    /// for the cold key's custody to sign, wherever it is kept. Refused unless `key_version` is
    /// above the version the decided chain carries for this identity (any, while it carries none)
    /// and at most [`HOT_KEY_VERSION_STEP_MAX`] above it (0 while none): versions only rise, so a
    /// control client naming one far above, `u64::MAX` at worst, would leave the identity no
    /// version to rotate to.
    pub fn prepare_hot_key_certificate(&self, key_version: u64) -> Result<zcash_primitives::bft::cold_sign::ColdSignRequest, String> {
        use zcash_primitives::bft::{cold_sign::{ColdSignRequest, ColdSigner}, hot_key::UnsignedHotKeyCertificate};
        let in_force = self.hot_keys.published();
        if in_force.is_some_and(|in_force| key_version <= in_force)
            || key_version > in_force.unwrap_or(0).saturating_add(HOT_KEY_VERSION_STEP_MAX)
        {
            return Err(match in_force {
                Some(in_force) => format!(
                    "version {key_version} is refused: version {in_force} is in force, and the node certifies only a version above it, at most {HOT_KEY_VERSION_STEP_MAX} above"
                ),
                None => format!(
                    "version {key_version} is refused: no version is in force, and the node certifies only a version from 0 to {HOT_KEY_VERSION_STEP_MAX}"
                ),
            });
        }
        let hot_key = self.hot_keys.public_key(key_version).ok_or_else(|| format!("no hot key of version {key_version}"))?;
        Ok(ColdSignRequest::hot_key_certificate(UnsignedHotKeyCertificate {
            chain_id: self.chain_id,
            key_version,
            hot_key,
            cold_key: self.cold_signer.cold_key(),
            intent_commitment: self.cold_identity.intent_commitment,
        }))
    }

    /// The certificate `response` completes for `request`, if the response answers it and the
    /// certificate passes the checks consensus makes on its own and speaks for this node's
    /// identity. Taking it changes nothing the node signs with: the key co-signs once a decided BFT
    /// block carries the certificate's PoW block (`publish_decided_hot_keys`), and signs once a
    /// roster names it.
    pub fn submit_cold_signed(
        &self,
        request: &zcash_primitives::bft::cold_sign::ColdSignRequest,
        response: &zcash_primitives::bft::cold_sign::ColdSignResponse,
    ) -> Result<zcash_primitives::bft::hot_key::HotKeyCertificate, String> {
        use zcash_primitives::bft::cold_sign::ColdSigned;
        let ColdSigned::HotKeyCertificate(certificate) = request.complete(response).map_err(|error| error.to_string())?;
        certificate.check(&self.chain_id).map_err(|error| format!("the certificate is refused: {error}"))?;
        if certificate.identity() != self.identity().0 {
            return Err(format!("the certificate speaks for {}, not this node's {}", PubKeyID(certificate.identity()), self.identity()));
        }
        Ok(certificate)
    }

    /// The node's own cold key's response to `request` (PoC shortcut S5), given only for a request
    /// this node prepares itself ([`NodeFinalizerKeys::prepare_hot_key_certificate`]): one that
    /// certifies one of the node's own hot keys. Whoever can ask the node to sign can then have it
    /// certify only keys the node holds, as with any custody that checks what it signs.
    pub fn sign_own_cold_request(
        &self,
        request: &zcash_primitives::bft::cold_sign::ColdSignRequest,
    ) -> Result<zcash_primitives::bft::cold_sign::ColdSignResponse, String> {
        use zcash_primitives::bft::cold_sign::{ColdSignKind, ColdSigner};
        let ColdSignKind::HotKeyCertificate(unsigned) = &request.kind;
        if self.prepare_hot_key_certificate(unsigned.key_version).as_ref() != Ok(request) {
            return Err(format!(
                "the node's cold key signs only a request the node prepares, for one of its own hot keys; this one names another key as version {}",
                unsigned.key_version
            ));
        }
        self.cold_signer.sign_request(request).map_err(|error| error.to_string())
    }

    /// The certificate for this node's hot key of `key_version`, signed by the node's own cold key
    /// (PoC shortcut S5): [`NodeFinalizerKeys::prepare_hot_key_certificate`],
    /// [`NodeFinalizerKeys::sign_own_cold_request`], then [`NodeFinalizerKeys::submit_cold_signed`].
    pub fn certify(&self, key_version: u64) -> Result<zcash_primitives::bft::hot_key::HotKeyCertificate, String> {
        let request = self.prepare_hot_key_certificate(key_version)?;
        let response = self.sign_own_cold_request(&request)?;
        self.submit_cold_signed(&request, &response)
    }
}

pub struct BftNetwork {
    pub public_peer_policy: bool,
    pub transport: tenderlink::transport::SharedTransport,
    pub keypair: tenderlink::stp::IdentityKeyPair,
    pub port: u16,
    pub seeds: Vec<tenderlink::stp::STPAddress>,
}

/// Translate the same Zcash header into the wallet representation carried by a TFC.
pub fn bc_hdr_to_lrz(header: &Header) -> BcBlockHeader {
    let mut bytes = Vec::new();
    header.zcash_serialize(&mut bytes).unwrap();
    BcBlockHeaderWrap::read_data(&*bytes).unwrap()
}

/// The context-free proof-of-work checks for a carried bc-header: a well-formed difficulty
/// threshold within the network's PoWLimit, a proof-of-work hash under that threshold, and a valid
/// Equihash solution. These are the same checks Zebra's block verifier applies to a header before
/// it has the block's ancestry, including its exemption: on a network with PoW disabled it checks
/// only the threshold, so a header here must not have to meet more than its block did.
fn header_pow_is_valid(
    header: &BcBlockHeader,
    network: &zebra_chain::parameters::Network,
) -> Result<(), String> {
    use zebra_chain::work::difficulty::ParameterDifficulty as _;
    let header = header_from_lrz(header)?;
    let hash = header.hash();
    let threshold = header
        .difficulty_threshold
        .to_expanded()
        .ok_or_else(|| format!("invalid difficulty threshold {:?}", header.difficulty_threshold))?;
    if threshold > network.target_difficulty_limit() {
        return Err(format!("difficulty threshold {threshold:?} is above the network limit"));
    }
    if network.disable_pow() {
        return Ok(());
    }
    if hash > threshold {
        return Err(format!("hash {hash} does not meet difficulty threshold {threshold:?}"));
    }
    header.solution.check(&header).map_err(|e| e.to_string())
}

fn header_from_lrz(header: &BcBlockHeader) -> Result<Header, String> {
    let mut bytes = Vec::new();
    BcBlockHeaderWrap::write_data(header, &mut bytes).map_err(|e| e.to_string())?;
    Header::zcash_deserialize(&*bytes).map_err(|e| e.to_string())
}

/// The `(nBits, time)` pairs the difficulty adjustment reads for the block above `snapshot`: the
/// snapshot and its ancestors, nearest first, up to `MAX_POW_ADJUSTMENT_BLOCK_SPAN` of them or back to
/// genesis. The walk follows each header's own parent hash, so it reads the snapshot's chain
/// wherever that chain forks from the best one.
fn difficulty_context_above(
    snapshot_hash: Hash,
    snapshot_height: Height,
    mut header_of: impl FnMut(Hash) -> Option<Arc<Header>>,
) -> VecDeque<(CompactDifficulty, DateTime<Utc>)> {
    let mut context = VecDeque::with_capacity(MAX_POW_ADJUSTMENT_BLOCK_SPAN + 1);
    let mut cursor = snapshot_hash;
    let mut height = snapshot_height;
    loop {
        let header = header_of(cursor).expect(
            "a held block's ancestors are held: each non-finalized chain carries its history above \
             the finalized tip, and the finalized state holds the rest",
        );
        context.push_back((header.difficulty_threshold, header.time));
        if context.len() == MAX_POW_ADJUSTMENT_BLOCK_SPAN || height == Height(0) {
            return context;
        }
        cursor = header.previous_block_hash;
        height = Height(height.0 - 1);
    }
}

/// Whether each carried header could head a block at its position: its `nBits` equals the
/// `ThresholdBits` the chain requires there, and its time is within the median-time-past bounds.
/// `context` is [`difficulty_context_above`] the snapshot, and each accepted header becomes the
/// nearest entry of the next one's context. Without this a header only has to meet the `nBits` it
/// declares for itself, which can be as easy as PoWLimit.
fn headers_meet_required_difficulty(
    network: &Network,
    snapshot_height: Height,
    mut context: VecDeque<(CompactDifficulty, DateTime<Utc>)>,
    headers: &[BcBlockHeader],
) -> Result<(), String> {
    let mut previous_height = snapshot_height;
    for (i, header) in headers.iter().enumerate() {
        let header = header_from_lrz(header)?;
        let Some(height) = previous_height + 1 else {
            return Err(format!("carried header {i} would be above the maximum block height"));
        };
        let adjustment =
            AdjustedDifficulty::new_from_header_time(header.time, previous_height, network, context.iter().copied());
        if let Err(error) = check::difficulty_threshold_and_time_are_valid(header.difficulty_threshold, adjustment) {
            return Err(format!("carried header {i} at height {}: {error}", height.0));
        }
        context.push_front((header.difficulty_threshold, header.time));
        context.truncate(MAX_POW_ADJUSTMENT_BLOCK_SPAN);
        previous_height = height;
    }
    Ok(())
}

/// [`headers_meet_required_difficulty`] for headers carried above a block this state holds.
fn carried_headers_meet_required_difficulty(
    read_state: &ReadState,
    snapshot_hash: Hash,
    snapshot_height: Height,
    headers: &[BcBlockHeader],
) -> Result<(), String> {
    let context = difficulty_context_above(snapshot_hash, snapshot_height, |hash| {
        read_state.any_chain_block_header(crate::HashOrHeight::Hash(hash))
    });
    headers_meet_required_difficulty(read_state.network(), snapshot_height, context, headers)
}

/// The set of finalizers terminated (blacklisted) by user-led slashforks at a given point, as a
/// pure function of `(schedule, bft_height, finalized_bc_height)`.
///
/// A finalizer is terminated at BFT height `bft_height` when some scheduled slashfork:
/// - has `bft_certificate_height <= bft_height` -- in effect at this height, **inclusive**, so the
///   finalizers a slashfork terminates are already excluded from the roster that votes on the very
///   block carrying that slashfork (this matches the vote-namespacing inclusiveness); and
/// - has `pow_activation_height > finalized_bc_height` -- the activation has not yet been
///   finalized. Once it is, the bonds are terminated at the source (so the finalizer is gone from
///   the roster anyway) and the key is free to be restaked to, so it must no longer be suppressed
///   here.
pub fn terminated_finalizers_at(
    slashforks: &[SlashForkConfig],
    bft_height: BftHeight64,
    finalized_bc_height: BlockHeight64,
) -> HashSet<PubKeyID> {
    let mut set = HashSet::new();
    for hf in slashforks.iter().filter(|hf| {
        hf.bft_certificate_height <= bft_height && hf.pow_activation_height > finalized_bc_height
    }) {
        for &finalizer in &hf.terminated_finalizers {
            set.insert(finalizer);
        }
    }
    set
}

/// Vote-namespacing domain separator for a BFT height: a flat blake3 hash of the scheduled
/// slashforks whose `bft_certificate_height <= bft_height` (inclusive of a slashfork at
/// `bft_height` itself), concatenated in canonical schedule order. An empty set yields
/// `[0; 32]` (nil), which tenderlink signs with no suffix. The real `bft_certificate_height`s in the schedule are non-decreasing (several rules
/// may share one certificate height), but PoW-only rules (`SlashForkConfig::NEVER`) can come
/// between them. The filter therefore selects a subsequence, not a prefix, and must not stop at
/// the first rule that fails it.
pub fn namespace_for_bft_height(slashforks: &[SlashForkConfig], bft_height: BftHeight64) -> VoteNamespace {
    let mut hasher = blake3::Hasher::new();
    let mut any = false;
    for hf in slashforks.iter().filter(|hf| hf.bft_certificate_height <= bft_height) {
        let mut bytes = Vec::new();
        hf.zcash_serialize(&mut bytes).expect("serializing to a Vec is infallible");
        hasher.update(&bytes);
        any = true;
    }
    if any { VoteNamespace(hasher.finalize().into()) } else { VoteNamespace::NIL }
}

/// What votes at `bft_height`: tenderlink's roster built from `stakes`, the stake at the snapshot
/// of the block below, which sits at `roster_snapshot_height` (`None` for genesis); and the
/// voting roster, with the height's namespace, that its certificates are checked
/// against. The snapshot height is also the finalized watermark the slashfork terminations use.
pub fn roster_for_bft_height(
    network: &Network,
    slashforks: &[SlashForkConfig],
    stakes: &[RosterMember],
    bft_height: BftHeight64,
    roster_snapshot_height: Option<Height>,
) -> (Vec<SortedRosterMember>, VotingRoster) {
    let watermark = roster_snapshot_height.map_or(BlockHeight64(0), BlockHeight64::from);
    let terminated = terminated_finalizers_at(slashforks, bft_height, watermark);
    let roster = tenderlink_roster_for(stakes, &terminated);
    let voting = VotingRoster {
        roster: roster[..roster.len().min(network.crosslink_parameters().active_roster_max_n)].to_vec(),
        vote_namespace: namespace_for_bft_height(slashforks, bft_height),
    };
    (roster, voting)
}

/// Whether `fat_pointer` is a certificate for the block it names at `bft_height`, decided by
/// `voting`: a precommit template at that height, signed by the members of the active roster its
/// signer bitmap names, whose stake reaches the quorum, each signature valid under the
/// height's namespace. The nil roster decides only genesis, by construction, with no signatures
/// at round 0.
///
/// The round is not compared with the round this node decided in: one value can gather a quorum
/// of precommits in more than one round, and honest nodes keep the certificate they assembled, so
/// requiring this node's round would refuse another honest node's certificate. The signatures
/// bind whatever round the template names.
///
/// A bitmap names each position once, in roster order, so duplicates and disorder cannot be
/// written; a bit at or past the active roster's end is refused. `voting` does not carry the
/// network's roster cap, so that no bit is at or past the cap is the caller's check
/// (`Certificate::fits_active_roster`): the consensus body check for a PoW block, and
/// `CHECK_FITS_ROSTER`, `validate`'s previous-pointer check and `check_decided_height` in BFT.
pub fn certificate_is_valid(fat_pointer: &FatPointerToTFC, bft_height: BftHeight64, voting: &VotingRoster) -> bool {
    // Only the genesis certificate names a quorum with nobody in it.
    names_quorum(fat_pointer, bft_height, voting) && (fat_pointer.certificate.is_empty() || voting.signatures_are_valid(fat_pointer))
}

/// Everything [`certificate_is_valid`] asks but that the signatures verify, which it leaves unread.
pub(super) fn names_quorum(fat_pointer: &FatPointerToTFC, bft_height: BftHeight64, voting: &VotingRoster) -> bool {
    let vote = fat_pointer.get_vote_template();
    if vote.height != bft_height || !vote.typ {
        return false;
    }
    let active = &voting.roster[..];
    let total_stake: u64 = active.iter().map(|member| member.stake).sum();
    if total_stake == 0 {
        return bft_height == BftHeight64(0) && fat_pointer.certificate.is_empty() && vote.round == 0;
    }
    let mut signed_stake: u64 = 0;
    for position in fat_pointer.certificate.positions() {
        let Some(member) = active.get(position) else {
            return false;
        };
        signed_stake = signed_stake.saturating_add(member.stake);
    }
    signed_stake >= tenderlink::decision_threshold(total_stake)
}

/// Build the tenderlink consensus roster from the stored roster, excluding any finalizer in
/// `terminated` (terminated by a user-led slashfork; see [`terminated_finalizers_at`]). Pass an
/// empty set to build the roster unfiltered.
///
/// Each member signs with the hot key its snapshot names. A member with none, or with one that no
/// certificate may name (`hot_key_is_usable`), has no seat (D7): nothing it
/// signed could verify, or it would sign with a key the chain refuses.
pub fn tenderlink_roster_for(
    vals: &[RosterMember],
    terminated: &HashSet<PubKeyID>,
) -> Vec<SortedRosterMember> {
    let mut ret: Vec<SortedRosterMember> = vals
        .iter()
        .filter_map(|v| {
            let published = v.hot_key.as_ref().filter(|published| zcash_primitives::bft::hot_key::hot_key_is_usable(&published.hot_key))?;
            Some(SortedRosterMember {
                hot_key: published.hot_key.clone(),
                key_version: published.key_version,
                pub_key: v.pub_key,
                stake: v.voting_power,
                cumulative_stake: 0,
            })
        })
        .filter(|m| !terminated.contains(&m.pub_key))
        .collect();

    // The roster is sorted so that everyone has exactly the same view -- who is under the active
    // cap, and which index represents a member -- regardless of the order members were learned
    // in. Members with the same stake tie-break on pub_key. The cumulative stake makes weighted
    // round-robin easy.
    ret.sort_by_key(|m: &SortedRosterMember| std::cmp::Reverse((m.stake, m.pub_key)));
    debug_assert!(ret.is_sorted_by(|a, b| a.stake >= b.stake));
    let mut cumulative_stake = 0;
    for m in &mut ret {
        cumulative_stake += m.stake;
        m.cumulative_stake = cumulative_stake;
    }
    ret
}

/// The fat pointer to the block at `one_based_height` (its 0-based height plus one), or `None`
/// when the chain has no such block. The tip's pointer is the stored one; any other is the next
/// block's previous-block pointer.
pub fn fat_pointer_to_block_at_height(chain: &BftChain, one_based_height: u64) -> Option<FatPointerToTFC> {
    let decided_n = chain.blocks.len();
    if one_based_height == 0 || one_based_height as usize - 1 >= decided_n {
        return None;
    }
    if one_based_height as usize == decided_n {
        Some(chain.fat_pointer_to_tip())
    } else {
        decided_block(chain, one_based_height as usize).map(|next| next.previous_block_fat_ptr.clone())
    }
}

/// Whether `child` names the TFC `parent` names by another vote or with other signers. Two null
/// pointers are equal, so a null child of a null parent does not. The signatures are not compared: a
/// block does not commit to them.
pub fn names_parents_tfc_by_another_certificate(parent: &FatPointerToTFC, child: &FatPointerToTFC) -> bool {
    child.points_at_block_hash() == parent.points_at_block_hash() && child.vote_and_signers() != parent.vote_and_signers()
}

/// What the certificate `child` carries for its parent, the tip of `chain`, is worth. One without its
/// signatures is as good as the certificate this node decided the tip by if it has the same vote and
/// signers: they are known to have signed.
fn judge_parent_certificate(chain: &BftChain, child: &TFC, parent_height: BftHeight64, parent_voting: &VotingRoster) -> Verdict {
    let pointer = &child.previous_block_fat_ptr;
    if !pointer.certificate.holds_signatures()
        && names_quorum(pointer, parent_height, parent_voting)
        && chain.tip.as_ref().is_some_and(|tip| tip.certificate.vote_and_signers() == pointer.vote_and_signers())
    {
        return Verdict::Valid;
    }
    judge(pointer, parent_height, parent_voting)
}

/// What the certificate a PoW block carries is worth, where `pointer` names the TFC this node decided
/// at `index`. One without its signatures is judged as in [`judge_parent_certificate`].
fn judge_pow_certificate(chain: &BftChain, pointer: &FatPointerToTFC, index: usize) -> Verdict {
    let voting = chain.voting_rosters.get(index).expect("voting_rosters is indexed like blocks");
    let verdict = judge(pointer, BftHeight64::from_index(index), voting);
    if verdict == Verdict::Undetermined
        && fat_pointer_to_block_at_height(chain, index as u64 + 1).is_some_and(|decided| decided.vote_and_signers() == pointer.vote_and_signers())
    {
        return Verdict::Valid;
    }
    verdict
}

/// Whether a PoW block with this pointer waits for a proof of its certificate or for its signatures.
pub(super) fn waits_for_a_proof(chain: &BftChain, pointer: &FatPointerToTFC) -> bool {
    !pointer.certificate.holds_signatures()
        && chain
            .hash_to_height
            .get(&pointer.points_at_block_hash())
            .is_some_and(|height| judge_pow_certificate(chain, pointer, height.index()) == Verdict::Undetermined)
}

pub(crate) fn trace_pointer(pointer: &FatPointerToTFC) -> String {
    if *pointer == FatPointerToTFC::null() {
        "-".to_owned()
    } else {
        pointer.points_at_block_hash().to_string()
    }
}

/// Whether a bc-block may carry `child_fat_pointer` given its parent's pointer, and whether it
/// pays PoS issuance.
///
/// Return value:
///   `None`                       => DEFER. Reversible: this node lacks the information to be
///                                   certain the block is invalid, typically an unresolved BFT
///                                   pointer whose block has not entered this node yet.
///   `Some(Reject)`               => REJECT. Permanent and irreversible: the block is dropped and
///                                   every descendant queued behind it is orphaned. Only returned
///                                   on facts that are immutable and view-independent.
///   `Some(RejectSignatures)`     => REJECT this copy of the block alone. Its hash does not cover the
///                                   signatures that failed.
///   `Some(Accept { pos_payout })` => ACCEPT; `pos_payout` decides whether this block mints PoS
///                                   issuance (see the tail of this function).
///
/// `parent_hash` is the candidate's parent: the candidate is not committed yet, so its ancestry
/// is its parent's ancestry plus the parent itself. Every chain is searched, because the block
/// being admitted may be extending a side chain.
pub fn admit_fat_pointer(
    chain: &BftChain,
    params: &ZcashCrosslinkParameters,
    read_state: &ReadState,
    parent_hash: Hash,
    parent_fat_pointer: &FatPointerToTFC,
    child_fat_pointer: &FatPointerToTFC,
    pow_block_height: Height,
) -> Option<CrosslinkVerdict> {
    let parent_is_null = *parent_fat_pointer == FatPointerToTFC::null();
    let child_is_null = *child_fat_pointer == FatPointerToTFC::null();

    // PERMANENT, from the block's own height: where BFT is bootstrapped from the chain it does
    // not exist at or below the finality height, so a pointer there can never resolve to a
    // legitimate block (see `BftBootstrap`).
    if let Some(finality_height) = params.bootstrap.finality_height() {
        if !child_is_null && pow_block_height.0 <= finality_height {
            return Some(CrosslinkVerdict::Reject);
        }
    }

    // PERMANENT, decided purely from the (immutable) pointer values, without resolving either
    // block: the child reverts to no BFT pointer while its parent had one. A null pointer can
    // never be "as new or newer" than a real one, so this is a certain regression.
    if child_is_null && !parent_is_null {
        return Some(CrosslinkVerdict::Reject);
    }

    // PERMANENT, decided purely from the two pointers: a block naming its parent's TFC carries its
    // parent's vote and signers. Pointers never go back, so on one chain every block naming a TFC is
    // in one run, and every block of that run names the same quorum.
    if names_parents_tfc_by_another_certificate(parent_fat_pointer, child_fat_pointer) {
        return Some(CrosslinkVerdict::Reject);
    }

    // Resolve the child pointer against the bft-chain. A non-null pointer we cannot resolve yet
    // (its TFC has not entered this node) is NOT a failure -- defer.
    let child_index = if child_is_null {
        None
    } else {
        match chain.hash_to_height.get(&child_fat_pointer.points_at_block_hash()) {
            Some(&h) => Some(h.index()),
            None => return None,
        }
    };

    // PERMANENT, from immutable data: a resolved TFC carries its own
    // `do_not_include_until_bc_height`, and the PoW block carries its own height. Both are
    // fixed, so a PoW block referencing a TFC before that TFC is allowed to be
    // included can never become valid later.
    // The block is read back when it is older than the ones held, as for a PoW block far below
    // the BFT tip. One that resolved and cannot be read defers, like one not here yet.
    let child_block = match child_index {
        Some(h) => match decided_block(chain, h) {
            Some(block) => Some(block),
            None => return None,
        },
        None => None,
    };
    if let Some(child_block) = &child_block {
        let do_not_include = child_block.do_not_include_until_bc_height;
        if BlockHeight64::from(pow_block_height) < do_not_include {
            return Some(CrosslinkVerdict::Reject);
        }
    }

    // The PoW block this block's certificate finalizes -- the snapshot, i.e. the parent of the
    // TFC's deepest carried header. Placeholder entries from out-of-order BFT ingest carry
    // no headers and are never valid pointer targets, but guard rather than panic.
    let snapshot_hash = match &child_block {
        Some(child_block) if !child_block.headers.is_empty() => {
            Some(Hash(child_block.snapshot_block_hash().0))
        }
        Some(_) => return None,
        None => None,
    };
    drop(child_block);

    let parent_index = if parent_is_null {
        None
    } else {
        match chain.hash_to_height.get(&parent_fat_pointer.points_at_block_hash()) {
            Some(&h) => Some(h.index()),
            None => return None,
        }
    };

    // Ordering: the child must reference a TFC at least as new as its parent's. A real
    // pointer ranks as `index + 1`; null ranks as 0 (kept strictly below any real pointer).
    //
    // Once BOTH pointers resolve, this is a PERMANENT fact: the bft-chain is append-only (each
    // decided block is written at the index equal to its own height, strictly in order, and a
    // real block is never overwritten; finalized TFCs never revert). So a resolved
    // pointer's index is fixed forever, and a genuine ordering violation can never become valid.
    let child_rank = child_index.map(|h| h + 1).unwrap_or(0);
    let parent_rank = parent_index.map(|h| h + 1).unwrap_or(0);
    if child_rank < parent_rank {
        return Some(CrosslinkVerdict::Reject);
    }

    // Variable reward disabled: stakers and finalizers are paid on every block, so the verdict
    // no longer decides it. The field stays so the gate can be re-enabled by uncommenting below.
    let pos_payout = true;
    if let Some(snapshot_hash) = snapshot_hash {
        // An unresolved snapshot is not a failure: this node has simply not seen that PoW block
        // yet, so it defers, exactly as an unresolved BFT pointer does.
        read_state.known_block(snapshot_hash)?;

        // The Last Final Snapshot rule: `snapshot(LF(H)) ⪯bc H` (Rule 4 of Validity of proof-of-work blocks in the Trailing Finality ZIP). Without it
        // a block could carry a certificate finalizing a block on another branch, and the
        // chain would call final a block it does not even contain.
        //
        // PERMANENT once answered: a block's ancestry is fixed by its own bytes, so a `false`
        // can never become true later. `None` means the chain cannot place the snapshot on a
        // branch yet, which defers for the same reason as an unresolved pointer.
        match read_state.is_ancestor_of(snapshot_hash, parent_hash) {
            Some(true) => {}
            Some(false) => return Some(CrosslinkVerdict::Reject),
            None => return None,
        }

        // VARIABLE REWARD DISABLED: every block pays its staking share (see `Chain::push`).
        // // PoS issuance rides on this check because this is the one place that knows both facts it
        // // needs. A block pays only when it ADVANCES finality (its certificate is a different BFT
        // // block than its parent's -- compared by the cert's identity, the TFC hash, since
        // // two honest nodes can carry different signature sets for the same decision) and does so
        // // PROMPTLY (`gap <= sigma + FINALITY_LIVENESS_ALLOWANCE`).
        // //
        // // Both facts are objective functions of committed chain data, so every node reaches the
        // // same answer for the same block. See `FINALITY_LIVENESS_ALLOWANCE`.
        // let cert_advanced =
        // child_fat_pointer.points_at_block_hash() != parent_fat_pointer.points_at_block_hash();
        // pos_payout = cert_advanced && gap <= sigma + FINALITY_LIVENESS_ALLOWANCE;
        //
        // // One line per block recording the decision and the facts behind it. `debug!` would be
        // // the natural level, but the release binary is built with `release_max_level_info`, so
        // // anything below `info` is compiled out and would never be seen on a real node.
        // if cert_advanced && !pos_payout {
        // // The notable case: finality DID advance here, but so slowly that the block earns
        // // nothing. It is otherwise indistinguishable from a block that simply carried the
        // // same certificate as its parent, so it is spelled out.
        // tracing::info!(
        // "no PoS issuance at height {}: the certificate finalizes height {} \
        // (gap {}), beyond sigma {} + FINALITY_LIVENESS_ALLOWANCE {}",
        // pow_block_height.0, snapshot_height.0, gap, sigma, FINALITY_LIVENESS_ALLOWANCE,
        // );
        // } else {
        // tracing::info!(
        // "PoS payout decision at height {}: payout={} cert_advanced={} gap={} snapshot={} sigma={}",
        // pow_block_height.0, pos_payout, cert_advanced, gap, snapshot_height.0, sigma,
        // );
        // }
    }

    // The pointer is a certificate, not only a hash: the votes that decided the block, checked
    // against the roster and namespace of its height. Whether its signers are a quorum is PERMANENT:
    // the roster is fixed by the decided chain, and the signers by the block. The signatures are
    // this copy's alone. Checked after every deferral above, so a deferred block is not verified
    // again on each retry.
    if let Some(h) = child_index {
        let voting = chain.voting_rosters.get(h).expect("voting_rosters is indexed like blocks");
        if !names_quorum(child_fat_pointer, BftHeight64::from_index(h), voting) {
            return Some(CrosslinkVerdict::Reject);
        }
        match judge_pow_certificate(chain, child_fat_pointer, h) {
            Verdict::Valid => {}
            Verdict::Undetermined => return None,
            Verdict::Invalid => return Some(CrosslinkVerdict::RejectSignatures),
        }
    }

    Some(CrosslinkVerdict::Accept { pos_payout })
}

/// The fat pointer a block template at `proposed_pow_height` should carry, extending this node's
/// best tip.
///
/// Walks back from the tip to the highest TFC this PoW height may carry: one whose
/// `do_not_include_until_bc_height` allows it, AND whose snapshot block is known here.
///
/// The miner's duty to name a TFC that satisfies the rules (Determinability in the Trailing Finality ZIP) adds the further condition: the cited block's
/// snapshot has to lie on the chain the template extends, or Last Final Snapshot rejects the
/// block built from it.
///
/// The parent block's own context always qualifies -- it satisfied Last Final Snapshot against
/// the parent, and the template's chain contains the parent's -- so a template always has one.
/// Falling back to it rather than to the null pointer also keeps the Extension rule satisfied,
/// which reverting to null would not. The walk stops at the parent's TFC and takes the parent's
/// pointer for it, since admission rejects a block naming its parent's TFC by any other certificate.
/// `None` if this node holds the parent without its certificate's signatures: a block needs them.
pub fn fat_pointer_for_template(
    chain: &BftChain,
    read_state: &ReadState,
    proposed_pow_height: BlockHeight64,
    parent_hash: Option<Hash>,
) -> Option<FatPointerToTFC> {
    let parent_pointer = match parent_hash {
        Some(hash) => read_state.any_chain_citation(hash)?,
        None => FatPointerToTFC::null(),
    };
    let parent_index = if parent_pointer == FatPointerToTFC::null() {
        None
    } else {
        chain.hash_to_height.get(&parent_pointer.points_at_block_hash()).map(|h| h.index())
    };
    let mut suitable_one_based_height = None;
    // Only the held blocks are tried. When none of them suits, the template is for a chain far
    // from the BFT tip, and it keeps its parent's pointer, as below.
    for (i, b) in chain.blocks.held().rev() {
        // This node's certificate for the parent's TFC may have other signers than the parent's,
        // which admission rejects for good, and anything older regresses.
        if Some(i) == parent_index {
            break;
        }
        if b.headers.is_empty() || b.do_not_include_until_bc_height > proposed_pow_height {
            continue;
        }
        let snapshot_hash = Hash(b.snapshot_block_hash().0);
        if read_state.known_block(snapshot_hash).is_none() {
            continue;
        }
        let on_the_template_chain = match parent_hash {
            Some(parent_hash) => read_state.is_ancestor_of(snapshot_hash, parent_hash) == Some(true),
            // No tip to judge against, so there is no chain to be off: this is the GUI's display
            // query on an empty state.
            None => true,
        };
        if on_the_template_chain {
            let pointer = fat_pointer_to_block_at_height(chain, i as u64 + 1);
            let voting = chain.voting_rosters.get(i).expect("voting_rosters is indexed like blocks");
            if !pointer.is_some_and(|pointer| certificate_is_valid(&pointer, BftHeight64::from_index(i), voting)) {
                continue;
            }
            suitable_one_based_height = Some(i as u64 + 1);
            break;
        }
    }
    if let Some(one_based_height) = suitable_one_based_height {
        if let Some(pointer) = fat_pointer_to_block_at_height(chain, one_based_height) {
            return Some(pointer);
        }
    }
    parent_pointer.certificate.holds_signatures().then_some(parent_pointer)
}

/// How an imported decision is answered: `Ok` once stored, or why it was not. Tenderlink's own
/// decisions are not answered; it follows the published decided tip.
type ImportReply = tokio::sync::oneshot::Sender<Result<(), String>>;

/// What [`BftRunner::check_decided_height`] made of a decision for a height this node decided.
pub(super) enum DecidedCheck {
    /// The height is not decided here, or it is another genesis, which is derived and carries no
    /// quorum to check, or another block's certificate came without its signatures.
    NotChecked,
    /// The block this node decided there.
    Same,
    /// Another block with a valid certificate for that height: reported as a conflicting quorum.
    Conflict,
    /// Another block whose fat pointer names another block or is not a valid certificate.
    Invalid { why: String },
}

/// What [`BftRunner::feed_fetched`] did with a decision.
pub(super) enum FeedOutcome {
    Fed,
    /// Not the next height, its snapshot is not committed yet, a decision is parked, or
    /// validation cannot settle it yet: handed back to keep.
    NotReady(super::bft_sync::WireDecision),
    /// Not stored. `peer_fault`: the decision is wrong whatever this node's state (its
    /// certificate names another block, or it is labelled with the wrong height), which no honest
    /// peer sends. Otherwise the refusal may be this node's own state disagreeing.
    Refused { why: String, peer_fault: bool },
}

/// Where a decision comes from. It sets which checks `BftRunner::store_decision` gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    /// Fetched from a peer: nothing vouches for it but its certificate.
    Fetched,
    /// Supplied from outside (the test format's `LoadPoS`, an import file).
    Imported {
        /// Require a roster with stake.
        require_certificate: bool,
    },
    /// Decided by this node's tenderlink.
    Tenderlink,
    /// Stored by this node before it last stopped, at or above the height `restore` stopped at
    /// because this state no longer held that decision's snapshot. Taken in once it does.
    Stored,
}

/// What `BftRunner::store_decision` does with a decision, as bits. The low bits are the checks,
/// numbered in the order it runs them; a source starts from all of them and opts out of those an
/// assumption makes unnecessary, naming the assumption where it does. The high bits say how it
/// answers some outcomes.
type Admission = u32;

/// The fat pointer names the block it comes with.
const CHECK_NAMES_BLOCK: Admission = 1 << 0;
/// At a height already decided: the same block is decided already; another is checked as a
/// conflicting quorum (`check_decided_height`).
const CHECK_DECIDED_HEIGHT: Admission = 1 << 1;
/// A parked decision, one waiting for its snapshot or its row, holds the next height.
const CHECK_PARKED: Admission = 1 << 2;
/// Genesis is derived from the chain, never fetched, unless BFT is supplied.
const CHECK_GENESIS_NOT_FETCHED: Admission = 1 << 3;
/// It is for the next height.
const CHECK_NEXT_HEIGHT: Admission = 1 << 4;
/// The next height's roster has stake.
const CHECK_ROSTER_STAKE: Admission = 1 << 5;
/// Its certificate is valid before it may wait for its snapshot, checked once per decision.
const CHECK_CERTIFICATE_EARLY: Admission = 1 << 6;
/// Its snapshot is held: nothing else about it settles before.
const CHECK_SNAPSHOT_HELD: Admission = 1 << 7;
/// It links to the decided tip.
const CHECK_LINKS_TO_TIP: Admission = 1 << 8;
/// It carries headers.
const CHECK_HEADERS: Admission = 1 << 9;
/// Its fat pointer has no more signatures than the active roster has seats.
const CHECK_FITS_ROSTER: Admission = 1 << 10;
/// It passes the block rules against this node's chains (`validate_with_hash`).
const CHECK_BLOCK_RULES: Admission = 1 << 11;
/// Every signature its fat pointer carries verifies.
const CHECK_SIGNATURES: Admission = 1 << 12;
/// Its fat pointer is a valid certificate for the height: a quorum of the roster, every
/// signature verifying. Covers `CHECK_SIGNATURES`.
const CHECK_QUORUM: Admission = 1 << 13;
/// The genesis decision's snapshot has bonded stake: it is the next height's roster.
const CHECK_GENESIS_ROSTER: Admission = 1 << 14;
const CHECK_ALL: Admission = (1 << 15) - 1;

/// A fact that fails is a bug in this node, so it panics rather than refuses.
const FAULTS_ARE_BUGS: Admission = 1 << 16;
/// Block rules that cannot be settled yet park the decision rather than refuse it for now.
const PARK_UNSETTLED: Admission = 1 << 17;
/// Block rules that refuse it are reported: this node's own decision no longer passes them.
const REPORT_REFUSED_RULES: Admission = 1 << 18;
/// A snapshot it lacks is marked to be fetched: it is on the decided chain.
const MARK_MISSING_SNAPSHOT: Admission = 1 << 19;
/// Another block at a height already decided is refused, not taken as decided already.
const CONFLICT_REFUSES: Admission = 1 << 20;

/// Assumption: tenderlink decides a block only on a quorum of precommits it verified, at the
/// height it is at, with the roster it was given for it, so the checks a peer's decision gets for
/// its height, stake and certificate are not run. It does run the block rules again,
/// because the chain can move between its validation and its decision.
const ASSUME_TENDERLINK_DECIDES_ON_ITS_OWN_QUORUM: () = ();

/// What `BftRunner::store_decision` did with a decision it did not refuse.
enum Stored {
    Decided,
    AlreadyDecided,
    Parked,
}

/// Why a decision was not stored.
struct Refusal {
    why: String,
    kind: RefusalKind,
}

enum RefusalKind {
    /// The decision is wrong whatever this node's state (its certificate names another block):
    /// no honest peer sends it.
    Fault,
    /// Refused here, but the reason depends on this node's own state (its decided chain, roster,
    /// slashfork schedule), so the sender may be honest and this node the odd one out.
    Refused,
    /// Cannot be settled yet (BFT dropped, a decision parked, validation failed for a reason that may pass later).
    NotYet,
}

impl Refusal {
    fn fault(why: String) -> Self {
        Self { why, kind: RefusalKind::Fault }
    }
    fn refused(why: String) -> Self {
        Self { why, kind: RefusalKind::Refused }
    }
    fn not_yet(why: String) -> Self {
        Self { why, kind: RefusalKind::NotYet }
    }
}

/// Set once the zero-stake roster failure has been reported (`BftRunner::feed_fetched`).
static ZERO_STAKE_REPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How many decided BFT heights this node holds. `validate` admits only the next height, so the
/// decided chain has no gaps and its length is the next height to decide.
pub(super) fn decided_len() -> u64 {
    let chain = BFT_CHAIN.read().unwrap();
    debug_assert_eq!(chain.voting_rosters.len(), chain.blocks.len(), "voting_rosters is indexed like blocks");
    chain.blocks.len() as u64
}

/// The next height to decide: the decided chain's length, [`decided_len`].
pub(super) fn next_height() -> BftHeight64 {
    BftHeight64(decided_len())
}

/// The BFT side of the sync thread: answers tenderlink's requests against the writer's chains,
/// bootstraps BFT from the bc-chain, and persists decisions.
pub(super) struct BftRunner {
    rt: tokio::runtime::Handle,
    snapshot_trace: Option<SnapshotTrace>,
    /// The writer's read view, for the tenderlink validator thread: it validates off this thread.
    read_state: ReadState,
    /// What judging a block depends on besides the chains; the tenderlink validator thread holds a copy.
    pub(super) rules: BftRules,
    /// Held until BFT starts (a loaded chain, or the bootstrap genesis); `None` once tenderlink
    /// is spawned, or when this node runs no BFT at all.
    launch: Option<BftLaunch>,
    /// The launch's hot keys, kept for as long as the node runs, so that their newest version
    /// follows the decided chain before tenderlink starts and after (`publish_decided_hot_keys`).
    hot_keys: Option<tenderlink::engine::HotKeys>,
    /// How many verified co-signatures `bft.cosignatures_verified` last reported, so it reports
    /// each time the count doubles.
    cosignatures_logged: u64,
    /// The id of a bootstrap genesis that has been decided but whose commit has not finished yet, so
    /// tenderlink cannot be started from it. Waiting on the reply here would freeze the sync
    /// thread, which is the only thread that can retry the commit.
    pending_bootstrap: Option<TFCHash>,
    /// A decision whose re-validation failed for a missing block (a reason that may pass later): its snapshot was here when
    /// tenderlink validated the proposal and has been dropped from the non-finalized state since.
    /// The decision is final either way, so it is retried at the start of every tick until the
    /// snapshot is back, and answered only then. Also one of tenderlink's whose row could not be
    /// written, retried at `row_retry_at`.
    pub(super) parked_decision: Option<ParkedDecision>,
    /// When to try again to write the parked decision's row; `None` unless that is what failed last.
    row_retry_at: Option<std::time::Instant>,
    /// Set while `tick` retries the parked decision, so only the first park is a warning.
    next_diagnostic: std::time::Instant,
    /// Set by the sync loop while peers hold many more decided heights than this node. It fetches
    /// them as data then, and tenderlink would only crawl after them one height per exchange.
    pub(super) catching_up: bool,
    /// Tenderlink was due to start while catching up, or at or below `start_floor`. It starts from
    /// the stored chain once neither holds.
    pub(super) spawn_deferred: bool,
    /// The height that held tenderlink back, an import's last or `signing_floor`: it starts only
    /// above it.
    start_floor: Option<BftHeight64>,
    /// The last height this node's key may have signed at under the height's present vote
    /// namespace, in an image set aside when the slash fork rules changed
    /// (`recover_from_changed_slashforks`).
    signing_floor: Option<BftHeight64>,
    /// This node held a signing image beside its seed when it started, so it is never held
    /// back while catching up: tenderlink resumes from its image. Without one (a new node, or one whose
    /// key never signed) it is held back while catching up.
    has_signing_image: bool,
    /// The lock on this node's signing image (`signing_image::lock`), held from the start for as
    /// long as the node runs; `None` without a launch.
    image_lock: Option<Arc<std::fs::File>>,
    task: Option<tokio::task::JoinHandle<()>>,
    /// The height `restore` stopped at, below stored rows it could not take in because this
    /// state lacked a snapshot: `feed_stored` takes them in, one by one, as they become the next
    /// height with their snapshot held. `None` once no stored row is left above the chain.
    stored_from: Option<BftHeight64>,
    /// A fetched or stored decision waiting for its snapshot is retried on
    /// every PoW commit. Include the quorum requirement so a trusted legacy
    /// import can never screen a peer's certificate.
    screened_certificate: Option<(BftHeight64, bool, FatPointerToTFC)>,
}

/// How many blocks the best chain holds above `snapshot`, read from what a state answers: its
/// best tip, the height of a block it holds, and whether one block is another's ancestor. `None`
/// when the snapshot is not in the best chain, or the state cannot place it yet.
fn best_chain_depth(
    snapshot: Hash,
    best_tip: Option<(Height, Hash)>,
    height_of: impl FnOnce(Hash) -> Option<Height>,
    is_ancestor_of: impl FnOnce(Hash, Hash) -> Option<bool>,
) -> Option<u64> {
    let (tip_height, tip_hash) = best_tip?;
    let snapshot_height = height_of(snapshot)?;
    if is_ancestor_of(snapshot, tip_hash) != Some(true) {
        return None;
    }
    tip_height.0.checked_sub(snapshot_height.0).map(u64::from)
}

/// Whether the best chain holds a snapshot `sigma` deep above the final one, so that BFT height
/// `height` can decide something. The voting rule approves no valid proposal without one: a
/// proposal's snapshot lies above the final one and, for a vote, `sigma` deep in the best chain.
fn has_candidate(chain: &BftChain, best_tip: Option<Height>, sigma: u64, height: BftHeight64) -> bool {
    // The chain has moved past the height tenderlink asks about.
    if BftHeight64::from_index(chain.blocks.len()) != height {
        return true;
    }
    let Some(deep) = best_tip.and_then(|tip| u64::from(tip.0).checked_sub(sigma)) else {
        return false;
    };
    // An unknown final height rules nothing out.
    chain.bft_final_snapshot().and_then(|s| s.height).is_none_or(|h| deep > u64::from(h.0))
}

/// The node's fixed BFT rules: what validating a block reads besides the BFT and PoW chains.
/// Cloned into the tenderlink validator thread, which validates proposals off the sync thread.
#[derive(Clone)]
pub(super) struct BftRules {
    network: Network,
    params: ZcashCrosslinkParameters,
    slashforks: Arc<zebra_chain::parameters::SlashForkSchedule>,
}

impl BftRules {
    /// Whether this network's BFT genesis comes from peers. On a chain-bootstrapped network every
    /// node derives genesis itself (`bootstrap`), so it is never fetched.
    pub(super) fn fetches_genesis(&self) -> bool {
        !matches!(self.params.bootstrap, BftBootstrap::FromChain { .. })
    }

    /// The voting roster of the next height to decide, `chain.blocks.len()`: the one the last
    /// decision (or `restore`) stored in the tip and handed tenderlink. Before genesis, the roster
    /// genesis is decided by, built from `chain.roster` as it stands.
    fn next_voting_roster(&self, chain: &BftChain) -> Arc<VotingRoster> {
        next_voting(chain, &self.network, self.slashforks.rules())
    }

    fn validate(&self, chain: &BftChain, read_state: &ReadState, new_block: &TFC) -> (TMStatus, TMStatusReason) {
        self.validate_with_hash(chain, read_state, new_block, new_block.blake3_hash())
    }

    /// Crosslink's voting rule for an honest finalizer: it votes for a valid proposal only while
    /// the proposal's snapshot is in its own best chain with at least sigma blocks above it.
    ///
    /// This is the TFL Book's honest voting, which Crosslink takes beside the Book's honest
    /// proposal (`propose`): validity is what every node checks, and these two are what an honest
    /// finalizer does. Validity (`validate`) cannot hold the rule, because it is objective, the
    /// same verdict from every node for good, while best chains differ between nodes and move.
    /// A finalizer asks before every prevote and precommit for a proposal, since a snapshot can
    /// leave its best chain between the two. It never asks of a decision, which it accepts on
    /// its certificate wherever the snapshot lies.
    ///
    /// With the rule, two thirds of the stake vote for a snapshot only while it is sigma deep in
    /// their own best chains. A finalizer that withholds its vote lets the step time out and
    /// votes nil, so a height whose proposals keep landing off most best chains waits for a later
    /// round, or stalls, and decides nothing off them.
    ///
    /// `withheld_at` is the snapshot and best tip this last reported withholding a vote at.
    fn votes_for(&self, read_state: &ReadState, block: &TFC, withheld_at: &mut Option<(Hash, Option<Hash>)>) -> bool {
        // Before-fin is sampled before the actual best_tip read used below;
        // it is not claimed to be atomic with that read or with signing.
        let feedback_fin = network_trace::finality::feedback_enabled()
            .then(|| super::fin::fin().map(|(_, hash)| hash));
        let Some(deepest) = block.headers.first() else {
            if let Some(fin_before) = feedback_fin {
                let best_before = read_state.best_tip().map(|(_, hash)| hash);
                let (best_after, fin_after) = feedback_view(read_state);
                network_trace::finality::feedback(|| format!(
                    "Subjective {} - {} {} {} {} false",
                    block.blake3_hash(), feedback_hash(best_before), feedback_hash(fin_before),
                    feedback_hash(best_after), feedback_hash(fin_after),
                ));
            }
            return false;
        };
        let snapshot = Hash(deepest.prev_block.0);
        let best_tip = read_state.best_tip();
        let depth = best_chain_depth(
            snapshot,
            best_tip,
            |hash| read_state.known_block(hash).map(|known| known.height),
            |ancestor, descendant| read_state.is_ancestor_of(ancestor, descendant),
        );
        let votes = depth.is_some_and(|depth| depth >= self.params.bc_confirmation_depth_sigma);
        // The engine asks on every pass while it waits, so one line per snapshot and tip.
        let tip_hash = best_tip.map(|(_, hash)| hash);
        if !votes && *withheld_at != Some((snapshot, tip_hash)) {
            *withheld_at = Some((snapshot, tip_hash));
            tracing::info!(
                "not voting for the TFC proposed at BFT height {}: its snapshot {} is {} in this node's best chain, whose tip is {:?}",
                block.height,
                snapshot,
                depth.map_or("not".to_string(), |depth| format!("only {depth} deep")),
                best_tip,
            );
        }
        if let Some(fin_before) = feedback_fin {
            let (best_after, fin_after) = feedback_view(read_state);
            network_trace::finality::feedback(|| format!(
                "Subjective {} {} {} {} {} {} {votes}",
                block.blake3_hash(), snapshot, feedback_hash(tip_hash), feedback_hash(fin_before),
                feedback_hash(best_after), feedback_hash(fin_after),
            ));
        }
        votes
    }

    /// `validate`, for a caller that already has the block's hash: hashing re-serializes it.
    fn validate_with_hash(&self, chain: &BftChain, read_state: &ReadState, new_block: &TFC, new_block_hash: TFCHash) -> (TMStatus, TMStatusReason) {
        let feedback_before = network_trace::finality::feedback_enabled().then(|| feedback_view(read_state));
        let result = self.check_tfc(chain, read_state, new_block, new_block_hash);
        if let Some((best_before, fin_before)) = feedback_before {
            let (best_after, fin_after) = feedback_view(read_state);
            network_trace::finality::feedback(|| format!(
                "Objective {new_block_hash} {} {} {} {} {} {:?} {}",
                feedback_hash(new_block.headers.first().map(|header| Hash(header.prev_block.0))),
                feedback_hash(best_before), feedback_hash(fin_before),
                feedback_hash(best_after), feedback_hash(fin_after),
                result.0, feedback_reason(result.1),
            ));
        }
        network_trace::ancestry::record(|| {
            let verdict = match &result {
                (TMStatus::Pass, _) => "Accept",
                (_, reason) if reason.may_pass_later() => "Defer",
                _ => "Reject",
            };
            let parent = trace_pointer(&new_block.previous_block_fat_ptr);
            let snapshot = new_block.headers.first().map_or_else(
                || "-".to_owned(), |h| Hash(h.prev_block.0).to_string(),
            );
            format!("Check {new_block_hash} {parent} {snapshot} {verdict}")
        });
        result
    }

    fn check_tfc(&self, chain: &BftChain, read_state: &ReadState, new_block: &TFC, new_block_hash: TFCHash) -> (TMStatus, TMStatusReason) {
        let fail = (TMStatus::Fail, TMStatusReason::None);

        // Check the supported version before parent certificate or snapshot
        // checks can defer the proposal.
        if new_block.version != TFC_VERSION {
            tracing::warn!(version = new_block.version, "unsupported TFC version");
            return fail;
        }

        // A block already decided at its height is valid there. Tenderlink asks this while it
        // catches up behind decisions the sync loop fetched from peers. The hash covers the digest of
        // the parent's signatures, so the block carries the ones checked when it was decided.
        if chain.hash_to_height.get(&new_block_hash) == Some(&BftHeight64::from(new_block.height)) {
            return (TMStatus::Pass, TMStatusReason::None);
        }

        // On a chain-bootstrapped network genesis is the one block every node derives from its
        // own chain. Its nil roster lets any empty certificate pass, so nothing else would tell
        // a different height-0 block from it.
        if new_block.height == BftHeight(0) && !self.fetches_genesis() {
            match self.build_bootstrap_genesis(read_state) {
                None => return (TMStatus::Fail, TMStatusReason::GenesisNotDerivable),
                Some((genesis, _)) if genesis.blake3_hash() != new_block_hash => {
                    tracing::warn!("refusing a BFT genesis {} that is not this chain's {}", new_block_hash, genesis.blake3_hash());
                    return fail;
                }
                Some(_) => {}
            }
        }

        if !new_block.previous_block_fat_ptr.certificate.fits_active_roster(&self.params) {
            tracing::warn!(
                "Block's previous block fat pointer has a signer bitmap naming positions {:?}, past the {} seats of the active roster",
                new_block.previous_block_fat_ptr.certificate.positions().collect::<Vec<_>>(),
                self.params.active_roster_max_n,
            );
            return fail;
        }

        if !links_to_tip(chain, new_block) {
            tracing::warn!(
                "Block has invalid previous block fat pointer hash: was {} but should be {}",
                new_block.previous_block_fat_ptr.points_at_block_hash(),
                chain.tip_block_hash(),
            );
            return fail;
        }

        // The linkage check above guarantees the parent is the current tip, so this block will
        // occupy the next index -- which is its canonical 0-based height.
        let bft_height = BftHeight64::from_index(chain.blocks.len());
        if BftHeight64::from(new_block.height) != bft_height {
            tracing::warn!("TFC height {} does not match its chain position {}", new_block.height, bft_height);
            return fail;
        }

        // The proposal must carry exactly the slashforks this node has scheduled at this BFT
        // height -- byte-for-byte, in canonical (ascending pow_activation_height) order, and
        // none at all when none are scheduled -- and set its do_not_include_until_bc_height to
        // the greatest activation height among them (pointing at this block commits to every
        // certificate in it, so the strictest one governs).
        //
        // This runs before the generic do_not_include_until_bc_height monotonicity check below
        // so that a regression *caused by the slashfork activation* is reported as its own
        // distinct error rather than the generic one.
        let scheduled_slashforks: Vec<&SlashForkConfig> = self
            .slashforks
            .rules()
            .iter()
            .filter(|hf| hf.bft_certificate_height == bft_height)
            .collect();
        if !carries_scheduled_slashforks(self.slashforks.rules(), new_block) {
            tracing::warn!(
                "TFC at height {} must carry exactly the {} scheduled slashfork(s) byte-for-byte in schedule order, but does not",
                bft_height, scheduled_slashforks.len(),
            );
            return fail;
        }

        // Rules are sorted by PoW activation, so the last scheduled rule fixes
        // the required bound. Reject a mismatch before waiting for parent signatures.
        if let Some(last_scheduled) = scheduled_slashforks.last() {
            if new_block.do_not_include_until_bc_height != last_scheduled.pow_activation_height {
                tracing::warn!(
                    "BFT slashfork block at height {} must set do_not_include_until_bc_height to the greatest carried pow_activation_height {}, but it is {}",
                    bft_height, last_scheduled.pow_activation_height, new_block.do_not_include_until_bc_height,
                );
                return fail;
            }
        }

        // Tail Confirmation (Trailing Finality ZIP): `headers_bc` is a sigma-header proof-of-work
        // tail on the snapshot. The rule is objective -- it says nothing about this validator's
        // own best chain -- and has four parts: the count, the linkage, the snapshot being a
        // block this state holds, and each header's own proof of work.
        let sigma = self.params.bc_confirmation_depth_sigma as usize;
        if new_block.headers.len() != sigma {
            tracing::warn!(
                "TFC carries {} headers; Tail Confirmation requires exactly sigma = {}",
                new_block.headers.len(), sigma,
            );
            return fail;
        }
        for i in 1..new_block.headers.len() {
            let expected = BlockHash::from_header_data(&new_block.headers[i - 1]);
            if new_block.headers[i].prev_block != expected {
                tracing::warn!(
                    "TFC header {} does not follow header {}: its previous-block hash is {}, not {}",
                    i, i - 1, new_block.headers[i].prev_block, expected,
                );
                return fail;
            }
        }
        // The tail itself is checked from the headers alone: each extends the one below it
        // (above), the deepest extends the snapshot (by definition of the snapshot), and each
        // carries its own proof of work. The blocks behind the headers are never required. A
        // tail is the proposer's `bc_best` at proposal time and bc can orphan it afterwards;
        // nodes retain and serve only the blocks on their chains, so a node catching up on a
        // decided bft-block could never download an orphaned tail, and every bc-block whose fat
        // pointer names that bft-block would stay deferred.
        //
        // Trailing Finality makes an intrinsic failure final even when chain data is missing.
        // Do this before the parent certificate and snapshot checks can defer the verdict.
        let network = read_state.network();
        for (i, header) in new_block.headers.iter().enumerate() {
            if let Err(reason) = header_pow_is_valid(header, network) {
                tracing::warn!("TFC header {i} fails proof of work: {reason}");
                return fail;
            }
        }

        // The previous-block pointer must be a certificate for the parent and not only its hash:
        // once this block is decided, that pointer is what `fat_pointer_to_block_at_height` hands
        // miners for the parent.
        if let Some(parent_height) = bft_height.checked_sub(1) {
            // The parent is a decided block, so its height indexes `blocks`.
            let parent_voting = chain
                .voting_rosters
                .get(parent_height.index())
                .expect("voting_rosters is indexed like blocks, and the parent is decided");
            match judge_parent_certificate(chain, new_block, parent_height, parent_voting) {
                Verdict::Valid => {}
                Verdict::Undetermined => return (TMStatus::Fail, TMStatusReason::CertificateUnproven),
                Verdict::Invalid => {
                    tracing::warn!("TFC at height {} carries a previous-block pointer that is not a valid certificate", bft_height);
                    return fail;
                }
            }
        }

        let parent = chain.blocks.last();
        let parent_version = parent.map_or(0, |p| p.version);
        let parent_do_not_include = parent.map_or(BlockHeight64(0), |p| p.do_not_include_until_bc_height);

        // Version must be monotonic non-decreasing along the chain.
        if new_block.version < parent_version {
            tracing::warn!("TFC version {} is below its parent's version {}", new_block.version, parent_version);
            return fail;
        }

        // Without this cap one proposer could get a block above the version honest nodes
        // propose decided, after which every honest proposal fails the check above.
        if let Err(reason) = chain.checked_history(new_block) {
            tracing::warn!(reason, "invalid TFC certificate history");
            return fail;
        }

        // A scheduled activation must also preserve the parent's bound.
        if let Some(last_scheduled) = scheduled_slashforks.last() {
            if last_scheduled.pow_activation_height < parent_do_not_include {
                tracing::warn!(
                    "Slashfork pow_activation_height {} at BFT height {} is below the parent's do_not_include_until_bc_height {}; the slashfork activation regresses do_not_include_until_bc_height",
                    last_scheduled.pow_activation_height, bft_height, parent_do_not_include,
                );
                return fail;
            }
        }

        // Without a scheduled slashfork, do_not_include_until_bc_height must equal the parent's,
        // as honest proposers set it. Allowing it only to rise would let one proposer raise it
        // to u64::MAX, after which no PoW block could point at BFT again and the next slashfork
        // block would fail as a regression.
        if scheduled_slashforks.is_empty() && new_block.do_not_include_until_bc_height != parent_do_not_include {
            tracing::warn!(
                "TFC do_not_include_until_bc_height {} differs from its parent's {} with no slashfork scheduled",
                new_block.do_not_include_until_bc_height, parent_do_not_include,
            );
            return fail;
        }

        // The parent bft-block's snapshot; Linearity compares it against this block's snapshot
        // below. A parent carrying no headers is a placeholder from out-of-order ingest and
        // names no snapshot.
        let parent_snapshot_hash = parent
            .filter(|p| !p.headers.is_empty())
            .map(|p| Hash(p.snapshot_block_hash().0));

        // The `snapshot` this proposal finalizes: the parent of the deepest carried header.
        let new_final_hash = Hash(new_block.snapshot_block_hash().0);
        let Some(snapshot) = read_state.known_block(new_final_hash) else {
            tracing::warn!("Didn't have hash available for confirmation: {}", new_final_hash);
            return needs_pow_block(new_final_hash);
        };

        // Each header must also carry the difficulty its position requires, read from the
        // snapshot's own ancestry, so the check stays objective.
        if let Err(reason) = carried_headers_meet_required_difficulty(read_state, new_final_hash, snapshot.height, &new_block.headers) {
            tracing::warn!("TFC fails Tail Confirmation: {reason}");
            return fail;
        }

        // Strict Linearity (Trailing Finality ZIP): `snapshot(parent(B)) ≺bc snapshot(B)`. With BFT
        // Final Agreement this is what makes the snapshots of final bft-blocks bc-linear. The
        // block on the genesis TFC is exempt from the strictness: its snapshot may be genesis's.
        if let Some(parent_snapshot_hash) = parent_snapshot_hash {
            if parent_snapshot_hash == new_final_hash {
                if bft_height.index() != 1 {
                    tracing::warn!(
                        "TFC violates Strict Linearity: it repeats its parent's snapshot {}",
                        parent_snapshot_hash,
                    );
                    return fail;
                }
            } else {
                match read_state.is_ancestor_of(parent_snapshot_hash, new_final_hash) {
                    Some(true) => {}
                    Some(false) => {
                        tracing::warn!(
                            "TFC violates Linearity: its snapshot {} does not extend its parent's snapshot {}",
                            new_final_hash, parent_snapshot_hash,
                        );
                        return fail;
                    }
                    // One of the two is not placed on a chain here yet; ask again rather than
                    // reject, exactly as a missing snapshot does above.
                    None => {
                        return needs_pow_block(parent_snapshot_hash);
                    }
                }
            }
        }

        (TMStatus::Pass, TMStatusReason::None)
    }

    /// The deterministic BFT genesis block: the decision that finalizes the bootstrap roster
    /// height (h1), which every node constructs identically from its own PoW chain instead of
    /// receiving.
    ///
    /// It is shaped exactly as a proposer would shape it -- the sigma confirmation headers
    /// above h1, any slashforks scheduled at BFT height 0 -- so `validate` accepts it unchanged.
    /// Its fat pointer names the block at height 0, round 0, and carries no signatures: the
    /// validator set for genesis is nil and the decision is valid by construction. BFT height 1
    /// is the first real decision, and its previous-block pointer is this one.
    ///
    /// None until the chain has the headers (the caller only asks once the tip is at or past the
    /// finality height, more than the network's `finality_wait` above h1, so that the headers are
    /// the same on every node).
    fn build_bootstrap_genesis(&self, read_state: &ReadState) -> Option<(TFC, FatPointerToTFC)> {
        let params = &self.params;
        let roster_height = params.bootstrap.roster_height()?;
        // h1 is the snapshot, so the carried headers are the sigma blocks above it:
        // h1+1 ..= h1+sigma (see TFC).
        let mut headers: Vec<BcBlockHeader> = Vec::with_capacity(params.bc_confirmation_depth_sigma as usize);
        for h in roster_height + 1..=roster_height + params.bc_confirmation_depth_sigma as u32 {
            let (header, ..) = read_state.block_header(Height(h).into())?;
            headers.push(bc_hdr_to_lrz(&header));
        }
        let scheduled_slashforks: Vec<SlashForkConfig> = self
            .slashforks
            .rules()
            .iter()
            .filter(|hf| hf.bft_certificate_height == BftHeight64(0))
            .cloned()
            .collect();
        let do_not_include = scheduled_slashforks.last().map_or(BlockHeight64(0), |last| last.pow_activation_height);
        let mut block = match TFC::new(params, TFC_VERSION, BftHeight(0), FatPointerToTFC::null(), headers, scheduled_slashforks, do_not_include) {
            Ok(block) => block,
            Err(e) => {
                tracing::error!("Unable to build the bootstrap genesis TFC: {:?}", e);
                return None;
            }
        };
        block.set_parent_history(&History::new(Layer::Bft));
        let fat_pointer = FatPointerToTFC::from_parts(block.blake3_hash(), BftHeight64(0), 0, Certificate::EMPTY);
        Some((block, fat_pointer))
    }
}

/// The newest decided tip whose decision is stored: what tenderlink follows, read on its own task
/// (`ClosureToReadDecidedTip`). A live decision publishes it after its row is written and never
/// lowers it; `restore` replaces it with the chain it rebuilt, while tenderlink is not running.
static DECIDED_TIP: LazyLock<tokio::sync::watch::Sender<Option<Arc<DecidedTip>>>> =
    LazyLock::new(|| tokio::sync::watch::channel(None).0);

/// The finalizers who would vote if the next decision named our best PoW tip, each with the hot key
/// that roster would seat it with, and that tip and BFT height. It holds every stake change and hot
/// key already mined, so it shows a finalizer joining the roster before any decision seats it. The
/// prospective BFT height also selects slashfork exclusions.
static NEXT_ROSTER: Mutex<Option<((Hash, BftHeight64), Arc<[(PubKeyID, tenderlink::engine::PublicKey)]>)>> = Mutex::new(None);

fn publish_next_roster(rules: &BftRules, read_state: &ReadState, block_writer: &WriteBlockWorkerTask) {
    let Some((height, hash)) = read_state.best_tip() else { return };
    let bft_height = next_height().next();
    let key = (hash, bft_height);
    if NEXT_ROSTER.lock().unwrap().as_ref().is_some_and(|(at, _)| *at == key) {
        return;
    }
    let Ok(snapshot) = snapshot_roster(block_writer, hash) else { return };
    let (_, voting) = roster_for_bft_height(&rules.network, rules.slashforks.rules(), &snapshot.stakes, bft_height, Some(height));
    *NEXT_ROSTER.lock().unwrap() = Some((key, voting.roster.iter().map(|m| (m.pub_key, m.hot_key.clone())).collect()));
}

/// Notified at each published decided tip: how the STP visualizer feed learns of a new BFT
/// decision without polling.
pub fn decided_tip_rx() -> tokio::sync::watch::Receiver<Option<Arc<DecidedTip>>> {
    DECIDED_TIP.subscribe()
}

/// Publishes `tip` once its decision's row is written, unless a higher tip is published already.
fn publish_tip(tip: &Arc<DecidedTip>) {
    let () = ASSUME_TIP_PUBLISHED_AFTER_ROW;
    DECIDED_TIP.send_if_modified(|published| {
        if published.as_ref().is_some_and(|published| published.height >= tip.height) {
            return false;
        }
        *published = Some(Arc::clone(tip));
        true
    });
}

/// Read the newest held TFC independently of the snapshot cached on the tip.
/// The dropped-chain path already holds the chain lock when it publishes.
fn trace_snapshot(trace: &mut SnapshotTrace, chain: &BftChain, event: SnapshotEvent) {
    let Some(block) = chain.blocks.last() else {
        tracing::error!("missing held decision after publication");
        return;
    };
    let published = DECIDED_TIP.borrow().as_ref()
        .map(|tip| (tip.block_hash, Some(tip.final_snapshot.hash)));
    let result = trace.observe(
        event,
        block.height.0,
        block.blake3_hash(),
        Hash(block.headers[0].prev_block.0),
        chain.bft_final_snapshot().map(|s| s.hash),
        published,
    );
    if let Err(error) = result {
        tracing::error!(%error, "cannot record BFT snapshot");
    }
}

/// `tip` as tenderlink takes it.
fn host_tip_of(tip: &DecidedTip) -> tenderlink::HostTip {
    tenderlink::HostTip {
        height: tip.height,
        certificate: tip.certificate.clone(),
        next_roster: tip.next_roster.clone(),
        next_vote_namespace: tip.next_voting.vote_namespace,
    }
}

/// The published decided tip as tenderlink takes it, if it has reached `engine_height`.
fn host_tip(engine_height: BftHeight64) -> Option<tenderlink::HostTip> {
    DECIDED_TIP.borrow().as_deref().filter(|tip| tip.height >= engine_height).map(host_tip_of)
}

/// Hands the sync thread a decision as this node's tenderlink hands over one it reached (the test
/// format's `BFT_PUSH_CANDIDATE`). Nothing answers it; what became of it shows in the decided chain
/// and the published tip. False when there is no sync thread to take it.
pub fn push_candidate(block: TFC, fat_pointer: FatPointerToTFC) -> bool {
    send_request(BftRequest::Decided { block, fat_pointer })
}

/// Assumption, kept by `store_decision` and `restore`: a published tip's decision is stored, so
/// the TFC and certificate a tip names can be read back from the store.
const ASSUME_TIP_PUBLISHED_AFTER_ROW: () = ();

/// Assumption, kept by `store_decision`: a decision's row is written before the decision is
/// applied, and a height is admitted only on the height below it, so the stored rows are heights
/// 0 to the tip with no gap, and nothing the chain in memory shows (to the RPC, the GUI or peers'
/// `BFT_STATUS`) is missing from disk.
const ASSUME_ROW_BEFORE_APPLY: () = ();

/// How long a decision whose row could not be written waits before `tick` tries again. A try checks
/// every signature and makes a synced write on the sync thread, whose ticks can be milliseconds
/// apart.
const ROW_RETRY_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// Decision row writes still to fail, for the test format's `BFT_FAIL_DECISION_WRITES`.
static FAILING_DECISION_WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Makes the next `count` decision row writes fail, as a full or failing disk would.
pub fn fail_decision_writes(count: u64) {
    FAILING_DECISION_WRITES.store(count, std::sync::atomic::Ordering::SeqCst);
}

/// Assumption: only the sync thread writes `BFT_CHAIN` and the chain state, so what `store_decision` reads
/// from them before taking the chain lock (the snapshot, the stakes) still holds under it.
const ASSUME_SYNC_THREAD_SOLE_WRITER: () = ();

/// Assumption, kept by `apply_decision` and `restore`: the roster, namespace and quorum rule of the next
/// height to decide are the tip's, set once per decision; nothing derives them again.
const ASSUME_NEXT_ROSTER_IS_THE_TIPS: () = ();

fn traced_sequence(stakes: impl Iterator<Item = (PubKeyID, u64)>, canonical: bool) -> String {
    let mut rows: Vec<_> = stakes.map(|(key, power)| {
        let id = blake3::hash(&key.0).to_hex();
        format!("{id}:{power}")
    }).collect();
    if rows.is_empty() {
        return "-".to_owned();
    }
    if canonical {
        rows.sort();
    }
    rows.join(",")
}

fn traced_stakes(stakes: impl Iterator<Item = (PubKeyID, u64)>) -> String {
    traced_sequence(stakes, true)
}

fn traced_ranked(roster: &[SortedRosterMember]) -> String {
    traced_sequence(roster.iter().map(|m| (m.pub_key, m.stake)), false)
}

/// Supply the raw public-key ordering independently of the stake sorter. Digest order
/// and the byte-reversed Display representation both differ from the ZIP's key order.
fn traced_key_order(stakes: &[RosterMember]) -> String {
    if stakes.is_empty() {
        return "-".to_owned();
    }
    let mut keys: Vec<_> = stakes.iter().map(|m| m.pub_key.0).collect();
    keys.sort_unstable();
    keys.iter().map(|k| blake3::hash(k).to_hex().to_string()).collect::<Vec<_>>().join(",")
}

/// Capture the inputs under the block being processed, before any later lookup by TFC snapshot.
pub(crate) fn trace_stake_inputs(
    hash: Hash,
    height: Height,
    bonds: impl Iterator<Item = (PubKeyID, u64)>,
    banks: impl Iterator<Item = (PubKeyID, u64)>,
) {
    network_trace::roster::record(|| format!("Block {hash} {} {} {}", height.0, traced_stakes(bonds), traced_stakes(banks)));
}

fn traced_roster(stakes: &[RosterMember]) -> String {
    traced_stakes(stakes.iter().map(|member| (member.pub_key, member.voting_power)))
}

fn has_stake(stakes: &[RosterMember]) -> bool {
    stakes.iter().any(|member| member.voting_power > 0)
}

/// Adds an admitted decision to `chain` in one step: the block and `voted`, the roster that voted
/// on it; the stakes at its snapshot, or the previous roster carried forward when none have power
/// (the ghost roster); and a new tip holding the next height's roster, derived here and nowhere
/// else. `None` stakes are allowed only when replaying an already dropped historical chain.
/// Checks nothing cryptographic: the caller admitted the decision.
#[allow(clippy::too_many_arguments)]
fn apply_decision(
    chain: &mut BftChain,
    network: &Network,
    slashforks: &[SlashForkConfig],
    block: TFC,
    block_hash: TFCHash,
    fat_pointer: FatPointerToTFC,
    voted: Arc<VotingRoster>,
    stakes: Option<Vec<RosterMember>>,
    snapshot_height: Option<Height>,
) -> Arc<DecidedTip> {
    let () = ASSUME_ADMITTED_BEFORE_APPLY;
    // `height` is the 0-based canonical height, i.e. the chain index directly.
    let height = BftHeight64::from(block.height);
    let insert_i = height.index();
    assert_eq!(insert_i, chain.blocks.len(), "validate passed, so the block extends the tip");
    // The tip's hash is held, so linking is checked without hashing the previous block again.
    assert!(links_to_tip(chain, &block), "validate passed, so the block links to the tip");
    assert!(insert_i == 0 || block.previous_block_hash() != TFCHash([0u8; 32]));
    assert!(!block.headers.is_empty());
    let final_snapshot = BftFinalSnapshot { hash: Hash(block.snapshot_block_hash().0), height: snapshot_height };
    let roster_before = network_trace::roster::enabled().then(|| traced_roster(&chain.roster));
    let roster_source = roster_before.as_ref().map(|_| stakes.as_ref().map(|rows| traced_roster(rows)));
    // Only roster reconstruction can carry a height forward. It never supplies the B1 snapshot.
    let roster_watermark = snapshot_height.or_else(|| chain.tip.as_ref().and_then(|tip| tip.roster_watermark));
    assert_eq!(chain.voting_rosters.len(), insert_i, "voting_rosters is indexed like blocks");
    // Heights with the same voting roster share one entry.
    let voted = match chain.voting_rosters.last() {
        Some(last) if **last == *voted => Arc::clone(last),
        _ => voted,
    };
    chain.voting_rosters.push(voted);
    chain.hash_to_height.insert(block_hash, height);
    chain.blocks.push(block);
    network_trace::citation::history(|| {
        let held = chain.blocks.last().expect("just appended a TFC");
        let snapshot = snapshot_height.map_or_else(|| "?".to_owned(), |h| h.0.to_string());
        format!(
            "BFT {} {block_hash} {snapshot} {} {} {} {}",
            height.0, held.version, super::fin::trace_certificate(&held.previous_block_fat_ptr),
            super::fin::trace_history(&chain.certificate_history),
            hex::encode(held.fat_pointer_history_root),
        )
    });
    network_trace::citation::record(|| {
        let held = chain.blocks.last().expect("just appended a TFC");
        let parent = super::fin::pointer_id(&held.previous_block_fat_ptr);
        format!("TFC {} {block_hash} {} {parent}", height.0, final_snapshot.hash)
    });
    network_trace::ancestry::record(|| {
        let held = chain.blocks.last().expect("just appended a TFC");
        let parent = trace_pointer(&held.previous_block_fat_ptr);
        format!("Decide {block_hash} {parent} {}", final_snapshot.hash)
    });

    // VR1 counts only finalizers with positive stake, even in a mixed aggregate.
    let mut positive = stakes.unwrap_or_default();
    positive.retain(|member| member.voting_power > 0);
    if !positive.is_empty() {
        chain.roster = positive;
    } else {
        // No positive aggregated stake, having previously had real stake.
        //
        // This is legitimately reachable: unbonding every active bond drives total stake to
        // zero, and the chain has to keep running across that gap. Neither adopting the empty
        // set nor dying is right: an empty roster would leave BFT with no validators at all, and
        // that is not what the chain means. The last known-consistent validator set is still the
        // best available answer, so the previous roster is carried forward unchanged -- a "ghost"
        // roster -- until a new bond yields a fresh, consistent stake set, at which point the
        // branch above replaces it wholesale. Carrying over is implicit: `roster` is deliberately
        // NOT written here.
        //
        // Missing aggregates are refused before reaching here (except dropped historical replay).
        if chain.roster.iter().any(|val| val.voting_power > 1) {
            tracing::warn!(
                "No aggregated stakes for BFT height {} (snapshot {:?}); carrying the previous \
                 roster forward as a ghost roster ({} finalizers) until a new bond \
                 establishes a consistent stake set. Expected when every bond has been \
                 unbonded. If it persists once new bonds exist, the state cache is damaged: \
                 stop the node, delete the cache and sync again.",
                insert_i, final_snapshot, chain.roster.len(),
            );
        }
    }

    // The roster for the NEXT height (tenderlink advances to it after this decision): its index is
    // the new chain length. Exclude finalizers terminated at that height, inclusive, so they are
    // already out of the roster that will vote on a slashfork block scheduled there.
    let next_bft_height = BftHeight64::from_index(chain.blocks.len());
    let (next_roster, next_voting) =
        roster_for_bft_height(network, slashforks, &chain.roster, next_bft_height, roster_watermark);
    if let (Some(before), Some(source)) = (roster_before, roster_source) {
        network_trace::roster::record(|| {
            // Flatten each rule into one entry per affected key. Keep the full schedule,
            // including future and PoW-only rules, so replay determines eligibility itself.
            let mut rules = Vec::new();
            for rule in slashforks {
                for key in &rule.terminated_finalizers {
                    let id = blake3::hash(&key.0).to_hex();
                    rules.push(format!("{}:{}:{id}", rule.bft_certificate_height.0, rule.pow_activation_height.0));
                }
            }
            let schedule = if rules.is_empty() { "-".to_owned() } else { rules.join(",") };
            let cap = network.crosslink_parameters().active_roster_max_n;
            format!(
                "Decision {} {block_hash} {} {} {} {} {schedule} {} {} {cap} {} {}",
                height.0, final_snapshot.hash, source.as_deref().unwrap_or("?"), before,
                traced_roster(&chain.roster), traced_ranked(&next_roster),
                traced_key_order(&chain.roster), traced_ranked(&next_voting.roster),
                traced_ranked(&chain.voting_rosters[insert_i].roster),
            )
        });
    }
    // A decision no longer commits. It advances the final snapshot, which may name a block on a
    // chain that is not `bc_best`; `fin` moves only where the best chain changes, and only by the
    // Rule L1 of the Trailing Finality ZIP.
    let tip = Arc::new(DecidedTip {
        height,
        block_hash,
        certificate: fat_pointer,
        final_snapshot,
        roster_watermark,
        next_roster,
        next_voting: Arc::new(next_voting),
    });
    chain.tip = Some(Arc::clone(&tip));
    tip
}

/// The roster that votes on the next height to decide, `chain.blocks.len()`: the one the last
/// decision (or `restore`) stored in the tip. Before genesis, the roster genesis is decided by,
/// built from `chain.roster` as it stands; that is the only place it is built.
fn next_voting(chain: &BftChain, network: &Network, slashforks: &[SlashForkConfig]) -> Arc<VotingRoster> {
    let () = ASSUME_NEXT_ROSTER_IS_THE_TIPS;
    match &chain.tip {
        Some(tip) => Arc::clone(&tip.next_voting),
        None => Arc::new(roster_for_bft_height(network, slashforks, &chain.roster, BftHeight64(0), None).1),
    }
}

/// Whether `block`'s previous-block pointer names `chain`'s decided tip (the null pointer before
/// genesis): what validation requires of every new decision, and replay of every stored one.
fn links_to_tip(chain: &BftChain, block: &TFC) -> bool {
    block.previous_block_fat_ptr.points_at_block_hash() == chain.tip_block_hash()
}

/// Warns, as BFT starts, when the hot key the best chain last published for this node's identity is
/// not the one the node derives for that version: once a roster names that key the node would
/// observe and sign nothing: a node started from another secret than the one that certified it,
/// for one.
fn warn_if_published_hot_key_is_not_derived(read_state: &ReadState, hot_keys: &tenderlink::engine::HotKeys) {
    let identity = PubKeyID(hot_keys.identity());
    let Some(published) = read_state.published_hot_key(&identity) else {
        return;
    };
    let derived = hot_keys.public_key(published.key_version);
    if derived.as_ref() != Some(&published.hot_key) {
        tracing::warn!(
            name: "bft.hot_key_not_derived",
            identity = %identity,
            key_version = published.key_version,
            published = ?published.hot_key.scheme(),
            derived = ?derived.as_ref().map(|key| key.scheme()),
            "the chain names a hot key for this node's identity that this node does not derive: it will sign nothing while a roster names it",
        );
    }
}

/// The newest hot key of each staked identity that the decided BFT chain carries: those in force
/// at the newest PoW block whose header the decided tip holds (the top of the σ confirmations above
/// its snapshot), from that block's stake aggregate. With no decided tip, those the finalized
/// state holds. `None` when the tip's top block, or its aggregate, is not held here (a decision
/// fetched or imported while PoW lags): the caller keeps the keys it had rather than switch to
/// another set than its peers hold at the height (`ASSUME_DECIDED_TOP_HELD`).
///
/// Why the decided chain and not the best chain or the finalized state. The roster for BFT height
/// `h` names the keys in force at the snapshot decision `h - 1` finalizes, so a key is co-signed
/// with only between some node seeing its certificate and the decision that finalizes its block.
/// The best chain differs between nodes in that window, so a co-signature one node makes another
/// strips, and refusing by it would refuse the owner. The finalized state leaves no window at all:
/// the decision that finalizes the certificate's block is the one whose roster names the key.
/// What a decided block carries is the same on every node that decided it, and its headers were
/// checked against PoW blocks that node held, so co-signing, checking co-signatures and refusing
/// all read one set of keys from the window's second half: from the first decision whose headers
/// reach the certificate's block to the one whose snapshot does.
///
/// With the keys, the first BFT height whose votes they check: the one above the decided tip.
fn decided_hot_keys(block_writer: &WriteBlockWorkerTask) -> Option<(BftHeight64, Vec<(PubKeyID, zcash_primitives::bft::hot_key::PublishedHotKey)>)> {
    let (from_height, carried) = {
        let chain = BFT_CHAIN.read().unwrap();
        let tip = chain.tip.as_ref();
        let carried = tip
            .and_then(|tip| decided_block(&chain, tip.height.index()))
            .and_then(|block| block.headers.last().map(|header| Hash(BlockHash::from_header_data(header).0)));
        (tip.map_or(BftHeight64(0), |tip| tip.height.next()), carried)
    };
    let Some(top) = carried else {
        return Some((from_height, block_writer.finalized_state.db.all_finalizer_hot_keys()));
    };
    let aggregate = match block_writer.non_finalized_state.find_chain(|chain| chain.contains_block_hash(top)) {
        Some(chain) => chain.aggregated_snapshot_at(top),
        None => block_writer.finalized_state.db.aggregated_snapshot(&top),
    };
    aggregate.map(|AggregatedStakes(_, hot_keys)| {
        (from_height, hot_keys.into_iter().filter_map(|(identity, hot_key)| Some((identity, hot_key.kept()?.clone()))).collect())
    })
}

/// Assumption, kept where this node decides a height itself (it validated the proposal, so it
/// holds the PoW blocks its headers name) and otherwise only approximately: the decided tip's top
/// block, and its stake aggregate, are held here. When they are not, `publish_decided_hot_keys`
/// keeps the previous keys, and this node may co-sign, strip or refuse differently from its peers
/// at that height until the block arrives (each a lost vote at most, never a validity change).
const ASSUME_DECIDED_TOP_HELD: () = ();

/// Tells this node's tenderlink runtime, through its keys' watch, the newest hot key of each identity
/// that the decided chain carries (`decided_hot_keys`), which co-signatures are checked against
/// and old-key votes refused by (PoC shortcut S7); makes this node's own newest hot key, which it
/// co-signs with, the one that set holds for its identity (`own`); and logs the count of verified
/// co-signatures each time it doubles.
///
/// Called as each decision is applied, before its tip is published to tenderlink, so the engine
/// takes the next height with that height's keys on every node; and on every tick, which repeats
/// it. Signing a certificate, or mining it, moves nothing.
fn publish_decided_hot_keys(block_writer: &WriteBlockWorkerTask, own: Option<&tenderlink::engine::HotKeys>, cosignatures_logged: &mut u64) {
    // Without keys of its own the node runs no tenderlink runtime, so nothing co-signs or checks.
    let Some(own) = own else { return };
    let () = ASSUME_DECIDED_TOP_HELD;
    let Some((from_height, hot_keys)) = decided_hot_keys(block_writer) else {
        tracing::debug!("the decided tip's top PoW block or its stake aggregate is not held: the hot keys tenderlink co-signs and refuses by stay as they were");
        return;
    };
    let published = hot_keys.iter().find(|(identity, _)| identity.0 == own.identity()).map(|(_, hot_key)| hot_key);
    if let Some(before) = own.follow_published(published.map(|hot_key| (hot_key.key_version, &hot_key.hot_key))) {
        let tip_height = block_writer.non_finalized_state.best_chain()
            .map(|chain| chain.non_finalized_tip_height())
            .or_else(|| block_writer.finalized_state.db.finalized_tip_height());
        tracing::info!(
            name: "bft.hot_key_newest",
            identity = %PubKeyID(own.identity()),
            before,
            newest = own.newest(),
            published = ?published.map(|hot_key| hot_key.key_version),
            tip_height = tip_height.map_or(0, |height| height.0),
            bft_height = BFT_CHAIN.read().unwrap().tip.as_ref().map_or(0, |tip| tip.height.0),
            "this node's newest hot key, which it co-signs with while its roster names an older one, follows what the decided chain carries for its identity",
        );
    }
    let watch = own.watch();
    watch.set_published_hot_keys(
        from_height,
        hot_keys.into_iter().map(|(identity, hot_key)| (identity.0, hot_key.key_version, hot_key.hot_key)),
    );
    let verified = watch.cosignatures_verified();
    if verified > 0 && verified >= 2 * *cosignatures_logged {
        *cosignatures_logged = verified;
        let stripped = watch.cosignatures_stripped();
        tracing::info!(name: "bft.cosignatures_verified", count = verified, stripped, "co-signatures verified under published hot keys, and received ones dropped for not verifying");
    }
}

/// The exact snapshot and its available aggregate, resolved together from the live writer.
/// An empty aggregate or one with zero-power entries is known, unlike a missing aggregate.
struct SnapshotRoster {
    final_snapshot: (Height, Hash),
    stakes: Vec<RosterMember>,
}

fn snapshot_height(block_writer: &WriteBlockWorkerTask, snapshot: Hash) -> Option<Height> {
    block_writer.non_finalized_state.any_height_by_hash(snapshot)
        .or_else(|| block_writer.finalized_state.db.height(snapshot))
}

/// Assumption: the slash forks in force for a roster leave out at most `active_roster_max_n` of
/// the `2 * active_roster_max_n` finalizers whose key a snapshot row keeps (`snapshot_hot_keys`).
/// The row is the same on every node, whatever slash forks it is configured with, and a roster
/// built from it then seats only finalizers whose key it keeps, so it is exact. Slash forks that
/// leave out more can leave a seat to a finalizer whose row holds its key's version alone, which
/// then has no seat, and the roster is short of the one the full keys would give.
const ASSUME_SLASH_FORKS_LEAVE_KEPT_KEYS_FOR_A_ROSTER: () = ();
/// A dropped branch can contain several snapshots. The stored height belongs to just one.
fn dropped_snapshot_height(writer: &WriteBlockWorkerTask, snapshot: Hash, dropped: (Height, Hash)) -> Option<Height> {
    snapshot_height(writer, snapshot).or_else(|| (snapshot == dropped.1).then_some(dropped.0))
}

/// Resolve both facts from the same held chain, or from the finalized database. Only the sync
/// thread writes either, so the result stays coherent through decision application. A cached
/// `ReadState` advertising the hash is not sufficient authority for constructing a next roster.
fn snapshot_roster(block_writer: &WriteBlockWorkerTask, snapshot: Hash) -> Result<SnapshotRoster, Refusal> {
    let () = ASSUME_SLASH_FORKS_LEAVE_KEPT_KEYS_FOR_A_ROSTER;
    let (height, stakes) = if let Some(chain) = block_writer.non_finalized_state
        .find_chain(|chain| chain.contains_block_hash(snapshot))
    {
        (chain.height_by_hash(snapshot), chain.aggregated_snapshot_at(snapshot))
    } else {
        let db = &block_writer.finalized_state.db;
        (db.height(snapshot), db.aggregated_snapshot(&snapshot))
    };
    let height = height.ok_or_else(|| Refusal::not_yet(format!("snapshot {snapshot} is not held by the writer")))?;
    let AggregatedStakes(stakes, hot_keys) = stakes.ok_or_else(|| Refusal::not_yet(format!("snapshot {snapshot} has no available stake aggregate")))?;
    Ok(SnapshotRoster {
        final_snapshot: (height, snapshot),
        stakes: stakes.into_iter()
            .map(|(pub_key, voting_power)| RosterMember {
                pub_key,
                voting_power,
                txids: Vec::new(),
                finalizer_address: None,
                // A finalizer whose key the snapshot does not keep has its key's version alone there, and
                // no seat in any roster built from it (`ASSUME_SLASH_FORKS_LEAVE_KEPT_KEYS_FOR_A_ROSTER`).
                hot_key: hot_keys.iter().find(|(finalizer, _)| *finalizer == pub_key).and_then(|(_, hot_key)| hot_key.kept().cloned()),
            })
            .collect(),
    })
}

/// Replay relies on this node's prior block validation. Check the stored
/// pairing, linkage and signatures again before using a live voting roster.
const ASSUME_REPLAY_ROWS_ARE_THIS_NODES: () = ();

/// Assumption, kept by `store_decision`: `apply_decision` is given only decisions
/// `store_decision` checked in the same call, so it checks no signature, certificate or block
/// rule itself.
const ASSUME_ADMITTED_BEFORE_APPLY: () = ();

/// The conflicting quorums reported most recently, newest last, with the other block's
/// certificate, so each height and block is reported once, even when two of them alternate.
static CONFLICTING_QUORUMS_REPORTED: Mutex<VecDeque<(ConflictingQuorum, FatPointerToTFC)>> = Mutex::new(VecDeque::new());

/// When the known conflicting quorums were last reported, to report them again every
/// `DROPPED_BFT_REPORT_INTERVAL` while any is known.
static CONFLICTING_QUORUMS_LAST_REPORTED: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Publishes the known conflicting quorums in the recency status.
fn publish_conflicts(reported: &VecDeque<(ConflictingQuorum, FatPointerToTFC)>) {
    let conflicts: Vec<ConflictingQuorum> = reported.iter().map(|(conflict, _)| conflict.clone()).collect();
    RECENCY_STATUS.send_modify(|status| status.conflicts = conflicts);
}

/// How many conflicting quorums `CONFLICTING_QUORUMS_REPORTED` remembers.
const CONFLICTING_QUORUMS_REMEMBERED: usize = 16;

/// Reports, loudly and once per height and block, a quorum for block `other` at a height where
/// this node stored `stored`: finalizers precommitted both. The stored decision stands and BFT
/// keeps running: stopping it would let anyone holding finalizer keys from the past, which cost
/// nothing once unbonded, stop BFT on every node that sees such a quorum. `how` says where the
/// other quorum was seen.
fn report_conflicting_quorum(height: BftHeight64, stored: TFCHash, certificate: &FatPointerToTFC, other_signers: Vec<PubKeyID>, how: &str) {
    let other = certificate.points_at_block_hash();
    let mut reported = CONFLICTING_QUORUMS_REPORTED.lock().unwrap();
    if reported.iter().any(|(conflict, _)| (conflict.height, conflict.other) == (height, other)) {
        return;
    }
    if reported.len() == CONFLICTING_QUORUMS_REMEMBERED {
        reported.pop_front();
    }
    let conflict = ConflictingQuorum {
        height,
        stored,
        other,
        seen_as: how.to_string(),
        other_signers,
    };
    // Sync the evidence before publishing the conflict. A storage failure must
    // still leave the warning visible to the operator.
    if let (Some(db), Ok(db_height)) = (BFT_DB.read().unwrap().as_ref(), BftHeight::try_from(height)) {
        if let Err(err) = db.write_bft_conflicting_certificate(db_height, other, certificate) {
            tracing::error!("crosslink: could not store the certificate of the conflicting BFT quorum at height {height}: {err}");
        }
    }
    reported.push_back((conflict, certificate.clone()));
    publish_conflicts(&reported);
    *CONFLICTING_QUORUMS_LAST_REPORTED.lock().unwrap() = Some(std::time::Instant::now());
    metrics::counter!("state.crosslink.bft_conflicting_quorums").increment(1);
    let seen = CONFLICTING_QUORUMS_SEEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    RECENCY_STATUS.send_modify(|status| status.conflicting_quorums = seen);
    tracing::error!(
        "crosslink: CONFLICTING BFT QUORUM at height {height}. This node stored block {stored} as decided \
         there, and {how} block {other}: at least a third of that height's stake signed both. This node \
         keeps the stored decision and BFT keeps running. Report this with both block hashes.",
    );
}

/// The last TFC height an `import-chain` loads, set before the node starts. Tenderlink starts only above
/// it: the import decides those heights, and a TFC of this node's own there would race the
/// file's. Read at each tenderlink launch, not taken, so a relaunch keeps it.
pub static IMPORT_SIGNING_FLOOR: Mutex<Option<BftHeight>> = Mutex::new(None);

/// Whether `block` carries exactly the slash fork rules `rules` schedule at its height, in schedule
/// order.
fn carries_scheduled_slashforks(rules: &[SlashForkConfig], block: &TFC) -> bool {
    let height = BftHeight64::from(block.height);
    block.slashforks.iter().eq(rules.iter().filter(|hf| hf.bft_certificate_height == height))
}

/// What names the slash fork rules in force at `height` in the name of a signing image set aside:
/// the first 8 bytes of the vote namespace they give.
fn slashforks_tag(rules: &[SlashForkConfig], height: BftHeight64) -> u64 {
    namespace_tag(namespace_for_bft_height(rules, height).0)
}

fn namespace_tag(namespace: [u8; 32]) -> u64 {
    u64::from_be_bytes(namespace[..8].try_into().expect("8 bytes"))
}

/// Decisions this node stores, or holds parked, that were made under other slash fork rules than
/// the config schedules.
struct StaleSlashforks {
    /// The lowest BFT height whose TFC does not carry the rules scheduled there. The votes from
    /// there up were signed under another namespace, and those below were not.
    from: BftHeight,
    /// Each stored height that carries rules, with them, ascending.
    carried: Vec<(BftHeight64, Vec<SlashForkConfig>)>,
    /// The highest stored height.
    tip: BftHeight64,
}

impl StaleSlashforks {
    /// The tag at `from` of the rules a signing image at `height` was written under, if they are
    /// the ones the stored TFCs carry: those rules must give the image's `namespace` at its
    /// height. An image above the stored chain can also have been under a rule this node still
    /// schedules there.
    fn tag_signed_under(&self, rules: &[SlashForkConfig], height: BftHeight64, namespace: [u8; 32]) -> Option<u64> {
        let from = BftHeight64::from(self.from);
        if from > height {
            return None;
        }
        let mut made_under: Vec<SlashForkConfig> = self.carried.iter().flat_map(|(_, carried)| carried.iter().cloned()).collect();
        let gives_namespace = |made_under: &[SlashForkConfig]| namespace_for_bft_height(made_under, height).0 == namespace;
        if !gives_namespace(&made_under) {
            made_under.extend(rules.iter().filter(|hf| hf.bft_certificate_height > self.tip).cloned());
            if !gives_namespace(&made_under) {
                return None;
            }
        }
        Some(slashforks_tag(&made_under, from))
    }
}

/// Looks at every stored TFC, since a rule taken out of the config is named by nothing else. Fails
/// with the first height whose stored TFC is missing or cannot be read, unless a lower one is
/// stale: which rules that decision was made under is then unknown.
fn stale_slashforks(rules: &[SlashForkConfig], db: &ZebraDb) -> Result<Option<StaleSlashforks>, BftHeight> {
    let mut from: Option<BftHeight> = None;
    let mut carried = Vec::new();
    let mut tip = BftHeight64(0);
    let mut look = |block: &TFC| {
        let height = BftHeight64::from(block.height);
        tip = tip.max(height);
        if !block.slashforks.is_empty() {
            carried.push((height, block.slashforks.clone()));
        }
        if !carries_scheduled_slashforks(rules, block) {
            from = Some(from.map_or(block.height, |from| from.min(block.height)));
        }
    };
    let mut readable: Vec<u32> = Vec::new();
    db.for_each_bft_tfc(|block| {
        readable.push(block.height.0);
        look(block);
    });
    if let Some(parked) = db.bft_pending_decision() {
        look(&parked.block);
    }
    readable.sort_unstable();
    readable.dedup();
    let unbroken = (0u32..).zip(&readable).take_while(|(expected, height)| expected == *height).count();
    let unbroken = BftHeight(u32::try_from(unbroken).expect("no more heights than a u32 counts"));
    if db.bft_history_from(unbroken) && from.is_none_or(|from| unbroken < from) {
        return Err(unbroken);
    }
    // The parked TFC can also be stored.
    carried.sort_by_key(|(height, _)| *height);
    carried.dedup();
    Ok(from.map(|from| StaleSlashforks { from, carried, tip }))
}

/// The highest BFT height a proof-of-work block this node holds cites a TFC at. The tips say it
/// for their chains: a block cites no lower a TFC than its parent does (`admit_fat_pointer`). A
/// finalized tip that cannot be read may cite any, so it counts as citing the highest there is.
fn highest_cited_bft_height(db: &ZebraDb, non_finalized_state: &crate::service::non_finalized_state::NonFinalizedState) -> Option<BftHeight64> {
    let cited = |pointer: &FatPointerToTFC| (*pointer != FatPointerToTFC::null()).then(|| pointer.get_vote_template().height);
    let finalized = db.tip().and_then(|(height, _)| match db.block_prefix(height.into()) {
        Some((_, pointer)) => cited(&pointer),
        None => Some(BftHeight64(u64::MAX)),
    });
    non_finalized_state
        .chain_iter()
        .filter_map(|chain| chain.tip_block())
        .filter_map(|tip| cited(&tip.block.fat_pointer_to_tfc))
        .chain(finalized)
        .max()
}

/// Clears the record that this node dropped BFT where a slash fork rule has the decision it could
/// not follow decided again and this node never stored that decision: its stored chain ends just
/// below a height a rule names. Returns the height BFT resumes at.
///
/// Where the stored chain conflicts with the committed one all the same, following it drops BFT
/// again.
fn rejoin_bft_below_a_slashfork(rules: &[SlashForkConfig], db: &ZebraDb, cited: Option<BftHeight64>) -> std::io::Result<Option<BftHeight>> {
    if db.crosslink_bft_dropped().is_none() || db.bft_pending().is_some() {
        return Ok(None);
    }
    for height in rules.iter().filter_map(|hf| BftHeight::try_from(hf.bft_certificate_height).ok()) {
        let ends_below = height.0.checked_sub(1).is_some_and(|below| db.bft_decision(BftHeight(below)).is_some())
            && !db.bft_history_from(height);
        if ends_below && cited.is_none_or(|cited| cited < BftHeight64::from(height)) {
            db.drop_bft_decisions_from(height).map_err(std::io::Error::other)?;
            return Ok(Some(height));
        }
    }
    Ok(None)
}

/// The last BFT height this node's key may have signed at before under the namespace `rules` give
/// it, in an image that has been set aside since: signing there again could sign a second value
/// at one round. `None` when there is none.
///
/// Two sets of rules give one namespace at every height below the first at which they differ, and
/// different ones from there up. So any height known to have had another namespace bounds the
/// heights to hold back, as does a rule that image's rules lacked. An image under rules that have
/// come back holds back all of its heights, as does any image set aside whose files are missing.
fn signing_floor(rules: &[SlashForkConfig], aside: &super::signing_image::SetAsideImages) -> Option<BftHeight64> {
    aside.images.iter().filter_map(|image| {
        let (last, last_tag) = image.last;
        if slashforks_tag(rules, last) == last_tag {
            return Some(last);
        }
        let differs = [image.changed, image.last].into_iter()
            .filter(|&(height, tag)| slashforks_tag(rules, height) != tag)
            .map(|(height, _)| height);
        let lacked = rules.iter().map(|hf| hf.bft_certificate_height)
            .filter(|&height| height <= last && height.checked_sub(1).is_some_and(|below| slashforks_tag(rules, below) == last_tag));
        differs.chain(lacked).min().and_then(|height| height.checked_sub(1))
    }).chain(aside.incomplete_up_to).max()
}

/// The signing floor of a node that must not sign at any height.
const SIGNS_NOTHING: BftHeight64 = BftHeight64(u64::MAX);

/// This node's signing image: where it is, the finalizer key it is for, and its size.
struct SigningImage<'a> {
    path: &'a std::path::Path,
    key: [u8; 32],
    limits: tenderlink::engine::durable::Limits,
}

/// Why tenderlink cannot be given the signing image yet, or at all.
#[derive(Debug)]
enum ImageRefused {
    /// The key must not sign at this height or below.
    UpTo(BftHeight64),
    Image(tenderlink::engine::Error),
}

impl SigningImage<'_> {
    /// The image, for tenderlink to sign from at `height` and above. Refused at or below `floor`.
    fn open_at(&self, height: BftHeight64, floor: Option<BftHeight64>) -> Result<super::signing_image::SigningImageFile, ImageRefused> {
        if let Some(floor) = floor.filter(|&floor| height <= floor) {
            return Err(ImageRefused::UpTo(floor));
        }
        super::signing_image::SigningImageFile::open(self.path, self.key, self.limits).map_err(ImageRefused::Image)
    }
}

/// The bounds of every signing image on a network with these parameters.
fn signing_image_limits(params: &ZcashCrosslinkParameters) -> tenderlink::engine::durable::Limits {
    tenderlink::engine::durable::Limits { max_members: params.active_roster_max_n.max(1), max_body: tenderlink::PROPOSAL_MAX_SIZE }
}

/// Brings this node's stored BFT state in line with the slash fork rules it is configured with,
/// before `restore` reads the stored chain or tenderlink the signing image. Returns the height up
/// to which its key must not sign ([`signing_floor`]).
///
/// Decisions made under other rules go, from the first height that differs up. Tenderlink would
/// refuse an image written under other rules, so that is set aside. It goes first: a crash
/// between the two leaves the decisions, which say what the image's rules were and are found
/// again.
///
/// A proof-of-work block this node holds must not cite a TFC it no longer does, so where one
/// cites a TFC that would go (`cited` is the highest height cited), nothing is changed and the
/// key signs at no height ([`SIGNS_NOTHING`]). Signing on from there would write the configured
/// rules into the image over the ones it was signed under below. The same holds where a stored TFC
/// cannot be read: the decision may be valid, so it is kept, and it may be under other rules, so
/// the key does not sign. An image that cannot be read stops the key too, since a read that fails
/// only once would let tenderlink write over an image that should have been set aside.
fn recover_from_changed_slashforks(
    rules: &[SlashForkConfig],
    db: &ZebraDb,
    cited: Option<BftHeight64>,
    image: Option<&SigningImage<'_>>,
) -> std::io::Result<Option<BftHeight64>> {
    use super::signing_image::{last_signed, mend_floor, set_aside, set_aside_images, SetAside, ASIDE_PREFIX};

    if let Some(image) = image {
        mend_floor(image.path)?;
    }
    let stale = match stale_slashforks(rules, db) {
        Ok(stale) => stale,
        Err(height) => {
            tracing::error!(
                "crosslink: this node's stored BFT decision at height {height} is missing or cannot be read, so nothing tells \
                 whether it was made under the slash fork rules configured. Nothing is changed. This node signs nothing until \
                 it is started again with that decision whole: peers can supply it, and otherwise the node must be synced again.",
            );
            return Ok(Some(SIGNS_NOTHING));
        }
    };
    if let Some(stale) = &stale {
        if let Some(cited) = cited.filter(|&cited| cited >= BftHeight64::from(stale.from)) {
            tracing::error!(
                "crosslink: the slash fork rules configured for BFT height {} are not the ones this node's decision there was \
                 made under, and a proof-of-work block this node holds cites the TFC at BFT height {cited}. Nothing is \
                 changed. This node signs nothing, and cannot follow BFT under the configured rules, until it is synced again.",
                stale.from,
            );
            return Ok(Some(SIGNS_NOTHING));
        }
    }
    let mut image_is_unreadable = false;
    if let Some(image) = image {
        match last_signed(image.path, image.key, image.limits) {
            Ok(Some((height, namespace))) if namespace != namespace_for_bft_height(rules, height).0 => {
                let last = (height, namespace_tag(namespace));
                let changed = stale.as_ref()
                    .and_then(|stale| Some((BftHeight64::from(stale.from), stale.tag_signed_under(rules, height, namespace)?)))
                    .unwrap_or(last);
                let path = set_aside(image.path, image.key, image.limits, SetAside { changed, last })?;
                tracing::warn!(
                    "crosslink: this node's signing image is of BFT height {height}, under other slash fork rules than the ones \
                     configured. Moved it to {}. Keep it with the seed.",
                    path.display(),
                );
            }
            Ok(_) => {}
            Err(err) => {
                tracing::error!(
                    "crosslink: cannot read this node's signing image at {}: {err:?}. It is left in place, and this node signs \
                     nothing until it is started again and can read it.",
                    image.path.display(),
                );
                image_is_unreadable = true;
            }
        }
    }
    if let Some(stale) = &stale {
        db.drop_bft_decisions_from(stale.from).map_err(std::io::Error::other)?;
        tracing::warn!(
            "crosslink: this node's BFT decisions from height {} up were made under other slash fork rules than the ones \
             configured. Dropped them, and any record that BFT was dropped. BFT decides that height again.",
            stale.from,
        );
    }
    if let Some(height) = rejoin_bft_below_a_slashfork(rules, db, cited)? {
        tracing::warn!(
            "crosslink: this node dropped BFT over a decision it never stored, and a slash fork rule has BFT height {height} \
             decided again. Cleared the record that BFT was dropped.",
        );
    }
    let Some(image) = image else { return Ok(None) };
    if image_is_unreadable {
        return Ok(Some(SIGNS_NOTHING));
    }
    let aside = set_aside_images(image.path)?;
    if let Some(height) = aside.incomplete_up_to {
        tracing::error!(
            "crosslink: the {ASIDE_PREFIX}*.img files beside {} are not all the signing images this node set aside. It signs \
             nothing up to BFT height {height}, the highest its key signed at in any of them. Put back every missing one.",
            image.path.display(),
        );
    }
    Ok(signing_floor(rules, &aside))
}

pub(super) struct ParkedDecision {
    source: Source,
    block: TFC,
    fat_pointer: FatPointerToTFC,
    reply: Option<ImportReply>,
}

impl Drop for BftRunner {
    fn drop(&mut self) {
        // Also close output if the writer exits without awaiting shutdown.
        self.cancel_task();
    }
}

impl BftRunner {
    /// Restore the persisted chain and start tenderlink if it holds anything. Must run after
    /// genesis is committed: the restore resolves snapshots against the bc-chain.
    pub(super) fn new(
        launch: Option<BftLaunch>,
        config: &crate::config::Config,
        read_state: &ReadState,
        block_writer: &mut WriteBlockWorkerTask,
        rt: tokio::runtime::Handle,
    ) -> Self {
        let mut runner = BftRunner {
            rt,
            snapshot_trace: SnapshotTrace::from_env().unwrap_or_else(|error| {
                tracing::error!(%error, "cannot start BFT snapshot trace");
                None
            }),
            read_state: read_state.clone(),
            rules: BftRules {
                network: read_state.network().clone(),
                params: read_state.network().crosslink_parameters(),
                slashforks: config.slashfork_schedule.clone(),
            },
            hot_keys: launch.as_ref().map(|launch| launch.hot_keys.clone()),
            cosignatures_logged: 0,
            launch,
            pending_bootstrap: None,
            parked_decision: None,
            row_retry_at: None,
            next_diagnostic: std::time::Instant::now(),
            catching_up: false,
            spawn_deferred: false,
            start_floor: None,
            signing_floor: None,
            has_signing_image: false,
            image_lock: None,
            task: None,
            stored_from: None,
            screened_certificate: None,
        };
        metrics::gauge!("state.crosslink.bft_dropped").set(0.0);
        *BFT_DB.write().unwrap() = Some(block_writer.finalized_state.db.clone());
        block_writer.restore_crosslink_fin();
        if let Some(launch) = runner.launch.as_ref() {
            let image_path = &launch.image_path;
            let lock = super::signing_image::lock(image_path).unwrap_or_else(|err| {
                panic!("cannot lock this node's signing image at {}: {err}; two nodes on one image would sign a height twice", image_path.display())
            });
            runner.image_lock = Some(Arc::new(lock));
        }
        let image = runner.launch.as_ref().map(|launch| SigningImage {
            path: &launch.image_path,
            key: launch.hot_keys.identity(),
            limits: signing_image_limits(&runner.rules.params),
        });
        let cited = highest_cited_bft_height(&block_writer.finalized_state.db, &block_writer.non_finalized_state);
        runner.signing_floor = recover_from_changed_slashforks(runner.rules.slashforks.rules(), &block_writer.finalized_state.db, cited, image.as_ref())
            .unwrap_or_else(|err| panic!("cannot bring this node's BFT state in line with its slash fork rules: {err}"));
        // A pending certified decision constrains local finality even on a
        // node that has no Tenderlink signing key to restore.
        let db = &block_writer.finalized_state.db;
        if runner.launch.is_none() && db.crosslink_bft_dropped().is_some() {
            stop_bft("This database previously stopped BFT.".to_owned(), db.path());
        } else if db.bft_pending().is_some() && db.crosslink_bft_dropped().is_none() {
            PARTICIPATION.suspend();
        }
        if let Some(launch) = runner.launch.as_ref() {
            // Either file counts, whatever it holds: a damaged image is no fresh key. An image just
            // set aside does not, so the node hears from its peers before it signs.
            runner.has_signing_image = super::signing_image::exists(&launch.image_path);
        }
        // Before `restore` can start tenderlink, and again once it has loaded the decided chain
        // (`start_from_tip`): a node restarted mid-rotation co-signs with the key its decided chain
        // carries from its first signature, not with the version its keys began with.
        publish_decided_hot_keys(block_writer, runner.hot_keys.as_ref(), &mut runner.cosignatures_logged);
        if runner.launch.is_some() {
            // A chain-bootstrapped node restarting with a stored chain and no signing image holds
            // tenderlink back until the sync loop has heard from peers whether it is behind
            // (`set_catching_up`); it is started by `tick` then. One with an image, and a
            // supplied-BFT network, starts it here.
            runner.catching_up = !runner.rules.fetches_genesis() && !runner.has_signing_image;
            runner.restore(read_state, block_writer);
        }
        // Conflicting quorums seen before this start, from the certificates the state keeps.
        {
            let chain = BFT_CHAIN.read().unwrap();
            let mut reported = CONFLICTING_QUORUMS_REPORTED.lock().unwrap();
            for (height, other, certificate) in block_writer.finalized_state.db.bft_conflicting_certificates() {
                let Some(stored) = decided_block(&chain, BftHeight64::from(height).index()).map(|block| block.blake3_hash()) else { continue };
                if reported.len() == CONFLICTING_QUORUMS_REMEMBERED {
                    reported.pop_front();
                }
                let conflict = ConflictingQuorum {
                    height: BftHeight64::from(height),
                    stored,
                    other,
                    seen_as: "a certificate kept before this start is for".to_string(),
                    // The certificate was checked against the decided chain's roster at its height.
                    other_signers: chain.voting_rosters.get(BftHeight64::from(height).index())
                        .map(|voting| voting.signer_identities(&certificate.certificate))
                        .unwrap_or_default(),
                };
                reported.push_back((conflict, certificate));
            }
            if !reported.is_empty() {
                let seen = u32::try_from(reported.len()).unwrap_or(u32::MAX);
                CONFLICTING_QUORUMS_SEEN.store(seen, std::sync::atomic::Ordering::Relaxed);
                RECENCY_STATUS.send_modify(|status| status.conflicting_quorums = seen);
                publish_conflicts(&reported);
                // Reported again on the interval, starting now.
                *CONFLICTING_QUORUMS_LAST_REPORTED.lock().unwrap() = Some(std::time::Instant::now() - DROPPED_BFT_REPORT_INTERVAL);
            }
        }
        runner
    }

    /// Checks a decision for a height this node has already decided against the roster that voted
    /// there. Another block with a valid certificate means at least a third of that height's stake
    /// signed two blocks: it is reported loudly, and the stored decision stands; BFT never stops
    /// for it, since stopping would let anyone holding old finalizer keys stop BFT on every node
    /// (decisions table, 2026-11-19). `how` says where the other block was seen, for the report.
    /// The same block costs a hash; a conflict reported already is not verified again.
    pub(super) fn check_decided_height(&self, block: &TFC, fat_pointer: &FatPointerToTFC, how: &str) -> DecidedCheck {
        let height = BftHeight64::from(block.height);
        let chain = BFT_CHAIN.read().unwrap();
        if height >= BftHeight64::from_index(chain.blocks.len()) {
            return DecidedCheck::NotChecked;
        }
        let block_hash = block.blake3_hash();
        if chain.hash_to_height.get(&block_hash) == Some(&height) {
            return DecidedCheck::Same;
        }
        if height == BftHeight64(0) {
            return DecidedCheck::NotChecked;
        }
        if fat_pointer.points_at_block_hash() != block_hash {
            return DecidedCheck::Invalid { why: format!("the fat pointer for BFT height {height} names another block") };
        }
        // Evidence of a conflicting quorum is its signatures.
        if !fat_pointer.certificate.holds_signatures() {
            return DecidedCheck::NotChecked;
        }
        // Reported already: its certificate was found valid then, so it need not be verified again.
        if CONFLICTING_QUORUMS_REPORTED.lock().unwrap().iter().any(|(conflict, _)| (conflict.height, conflict.other) == (height, block_hash)) {
            return DecidedCheck::Conflict;
        }
        let Some(voting) = chain.voting_rosters.get(height.index()).cloned() else {
            return DecidedCheck::NotChecked;
        };
        let stored = decided_block(&chain, height.index()).map(|stored| stored.blake3_hash());
        drop(chain);
        if !fat_pointer.certificate.fits_active_roster(&self.rules.params) || !certificate_is_valid(fat_pointer, height, &voting) {
            return DecidedCheck::Invalid { why: format!("the fat pointer is not a valid certificate for BFT height {height}") };
        }
        let Some(stored) = stored else { return DecidedCheck::NotChecked };
        report_conflicting_quorum(height, stored, fat_pointer, voting.signer_identities(&fat_pointer.certificate), how);
        DecidedCheck::Conflict
    }

    /// Takes in the rows `restore` stopped at, in order, each once it is the next height and its
    /// snapshot is held. Never overwrite an unresolved stored decision from a peer.
    pub(super) fn feed_stored(&mut self, read_state: &ReadState, block_writer: &mut WriteBlockWorkerTask) -> usize {
        let mut taken = 0;
        while self.stored_from.is_some() {
            let next = next_height();
            let decision = BftHeight::try_from(next).ok().and_then(|height| block_writer.finalized_state.db.bft_decision(height));
            let Some(StoredDecision { block, fat_pointer }) = decision else {
                self.stored_from = None;
                if BftHeight::try_from(next).is_ok_and(|h| block_writer.finalized_state.db.bft_history_from(h)) {
                    tracing::error!("crosslink: incomplete or inconsistent stored BFT decision at height {next}, holding participation for repair");
                    PARTICIPATION.suspend();
                    return taken;
                }
                resume_if_reconstructed(block_writer);
                return taken;
            };
            match self.store_decision(Source::Stored, &block, &fat_pointer, None, read_state, block_writer) {
                Ok(Stored::Decided) => taken += 1,
                Ok(Stored::AlreadyDecided | Stored::Parked) => {
                    self.stored_from = None;
                    return taken;
                }
                Err(Refusal { kind: RefusalKind::NotYet, .. }) => {
                    self.stored_from = Some(next);
                    PARTICIPATION.suspend();
                    return taken;
                }
                Err(refusal) => {
                    tracing::error!(
                        "crosslink: the stored BFT decision at height {next} failed replay ({}), holding participation for repair",
                        refusal.why,
                    );
                    PARTICIPATION.suspend();
                    self.stored_from = None;
                    return taken;
                }
            }
        }
        taken
    }

    /// Store a decided height fetched from a peer, if it is the next one and its snapshot is
    /// committed, through `store_decision`. Its certificate must carry a quorum of the height's
    /// roster whatever the upgrade: no tenderlink round vouches for it.
    pub(super) fn feed_fetched(&mut self, decision: super::bft_sync::WireDecision, read_state: &ReadState, block_writer: &mut WriteBlockWorkerTask) -> FeedOutcome {
        // The message's own label, before anything about the decision: no honest peer mislabels.
        if BftHeight64::from(decision.block.height) != decision.height {
            return FeedOutcome::Refused {
                why: format!("a block for BFT height {} sent as height {}", decision.block.height, decision.height),
                peer_fault: true,
            };
        }
        let () = super::bft_sync::ASSUME_TFC_HAS_HEADERS;
        debug_assert!(!decision.block.headers.is_empty());
        match self.store_decision(Source::Fetched, &decision.block, &decision.fat_pointer, None, read_state, block_writer) {
            Ok(Stored::Decided | Stored::AlreadyDecided | Stored::Parked) => FeedOutcome::Fed,
            Err(Refusal { kind: RefusalKind::NotYet, .. }) => FeedOutcome::NotReady(decision),
            Err(Refusal { why, kind: RefusalKind::Fault }) => FeedOutcome::Refused { why, peer_fault: true },
            Err(Refusal { why, kind: RefusalKind::Refused }) => FeedOutcome::Refused { why, peer_fault: false },
        }
    }

    /// Whether `decision`, for the next height, waits for a proof of a certificate it carries or for
    /// that certificate's signatures.
    pub(super) fn lacks_signatures(&self, decision: &super::bft_sync::WireDecision) -> bool {
        // One that has its signatures is not judged here: this runs every tick.
        let own = !decision.fat_pointer.certificate.holds_signatures();
        let parents = !decision.block.previous_block_fat_ptr.certificate.holds_signatures();
        if !own && !parents {
            return false;
        }
        let chain = BFT_CHAIN.read().unwrap();
        let own_is_undetermined =
            || judge(&decision.fat_pointer, decision.height, &self.rules.next_voting_roster(&chain)) == Verdict::Undetermined;
        let parents_is_undetermined = || {
            let Some(parent_height) = decision.height.checked_sub(1) else { return false };
            chain.voting_rosters.get(parent_height.index()).is_some_and(|voting| {
                judge_parent_certificate(&chain, &decision.block, parent_height, voting) == Verdict::Undetermined
            })
        };
        (own && own_is_undetermined()) || (parents && parents_is_undetermined())
    }

    /// Whether the certificates of the next height can be proven at all.
    pub(super) fn next_height_is_provable(&self) -> bool {
        super::proof_sync::is_provable(&self.rules.next_voting_roster(&BFT_CHAIN.read().unwrap()))
    }

    /// Work that runs at the start of every tick.
    pub(super) fn tick(&mut self, read_state: &ReadState, block_writer: &mut WriteBlockWorkerTask) {
        publish_decided_hot_keys(block_writer, self.hot_keys.as_ref(), &mut self.cosignatures_logged);
        publish_next_roster(&self.rules, read_state, block_writer);

        // Tenderlink is not running but decisions are stored: held back while catching up or below
        // a height its key signed at before tenderlink or an import loads, or the genesis (or more)
        // arrived from peers or an import before bootstrap could decide it, so bootstrap never
        // starts it. Start it from everything stored once nothing holds it back. Where BFT is
        // supplied, only once held back: tenderlink starts at construction there, and starting it
        // here would race later imports.
        if !bft_is_suspended() && self.launch.is_some()
            && (!self.rules.fetches_genesis() || self.spawn_deferred)
            && !self.catching_up
            && self.pending_bootstrap.is_none()
            && decided_len() > 0
            && self.start_floor.is_none_or(|floor| {
                BFT_CHAIN.read().unwrap().tip.as_ref().is_some_and(|tip| tip.height.next() > floor)
            })
        {
            // The chain is in memory, so tenderlink starts from its tip; rows `restore` stopped at
            // are taken in by `feed_stored`. A start that cannot read the tip's round waits for the
            // next decision.
            self.start_from_tip(block_writer);
        }

        // Crosslink bootstrap: the first accepted PoW block at the finality height (h2)
        // finalizes h1 through a deterministic genesis decision, and BFT starts at height 1 with
        // h1's roster. A network whose BFT is supplied has no finality height and never
        // bootstraps.
        self.finish_bootstrap(block_writer);
        if let (Some(_), Some(finality_height)) = (self.launch.as_ref(), self.rules.params.bootstrap.finality_height()) {
            if read_state.best_tip().is_some_and(|(tip, _)| tip.0 >= finality_height) {
                self.bootstrap(read_state, block_writer);
            }
        }

        if self.stored_from.is_none() && self.row_retry_at.is_none_or(|at| super::clock() >= at) {
            if let Some(ParkedDecision { source, block, fat_pointer, reply }) = self.parked_decision.take() {
                // With BFT dropped, the refusal answers the reply as it would have been answered.
                let result = self.store_decision(source, &block, &fat_pointer, reply, read_state, block_writer);
                // A transient write failure leaves this decision outstanding.
                // During recovery no signer is running to offer it again.
                if matches!(result, Err(Refusal { kind: RefusalKind::NotYet, .. })) && !bft_is_dropped() {
                    self.parked_decision = Some(ParkedDecision { source, block, fat_pointer, reply: None });
                }
                if self.parked_decision.is_none() {
                    self.row_retry_at = None;
                }
                publish_parked_decision_height(self.parked_decision.as_ref().map(|parked| BftHeight64::from(parked.block.height)));
            }
        }

        if self.next_diagnostic.elapsed() >= DIAGNOSTIC_INTERVAL {
            self.next_diagnostic = std::time::Instant::now();
            let latest_final = BFT_CHAIN.read().unwrap().bft_final_snapshot().and_then(|s| s.height);
            if let (Some((tip_height, _)), Some(final_height)) = (read_state.best_tip(), latest_final) {
                if tip_height < final_height {
                    tracing::info!("Our PoW tip is {} blocks away from the latest final block.", final_height - tip_height);
                } else if tip_height - final_height > 512 {
                    tracing::warn!("WARNING! BFT-Finality is falling behind the PoW chain. Current gap to tip is {:?} blocks.", tip_height - final_height);
                }
            }
        }

    }

    /// Serves one of tenderlink's requests, on the sync thread (see `SyncWakes`).
    pub(super) fn handle(&mut self, request: BftRequest, read_state: &ReadState, block_writer: &mut WriteBlockWorkerTask) {
        // `send_request` counted the request in once, wrapped or not, so it is taken off once.
        // Handling the unwrapped request by calling `handle` again took it off twice, and the
        // count wrapped to u32::MAX at tenderlink's first proposal request.
        let _handled = RequestHandled;
        // Queued capacity is released only after handling: `_permit` lives to the end.
        let (request, _permit) = match request {
            BftRequest::Bounded { request, permit } => (*request, Some(permit)),
            request => (request, None),
        };
        match request {
            BftRequest::Bounded { .. } => unreachable!("bounded requests are not nested"),
            BftRequest::Propose { reply } => {
                if !reply.is_closed() {
                    let feedback_before = network_trace::finality::feedback_enabled().then(|| feedback_view(read_state));
                    let mut candidate = None;
                    let proposal = if bft_is_dropped() { None } else { self.propose(read_state, &mut candidate) };
                    if let Some((best_before, fin_before)) = feedback_before {
                        let (best_after, fin_after) = feedback_view(read_state);
                        network_trace::finality::feedback(|| {
                            let (value, height, snapshot, parent) = proposal.as_ref().map_or_else(
                                || ("-".to_owned(), "-".to_owned(), "-".to_owned(), "-".to_owned()),
                                |block| (block.blake3_hash().to_string(), block.height.to_string(),
                                    feedback_hash(block.headers.first().map(|header| Hash(header.prev_block.0))),
                                    trace_pointer(&block.previous_block_fat_ptr)),
                            );
                            format!("Construct {value} {height} {snapshot} {parent} {} {} {} {} {}",
                                feedback_hash(best_before), feedback_hash(fin_before),
                                feedback_hash(best_after), feedback_hash(fin_after),
                                if proposal.is_some() { "Some" } else { "None" })
                        });
                    }
                    block_writer.trace_finality(network_trace::finality::Event::Proposal(
                        candidate,
                        proposal.as_ref().map(|block| Hash(block.snapshot_block_hash().0)),
                    ));
                    let _ = reply.send(proposal);
                }
            }
            BftRequest::Validate { block, reply } => {
                if bft_is_dropped() {
                    let _ = reply.send((TMStatus::Fail, TMStatusReason::BftDropped));
                    return;
                }
                let chain = BFT_CHAIN.read().unwrap();
                let _ = reply.send(self.rules.validate(&chain, read_state, &block));
            }
            BftRequest::Decided { block, fat_pointer } => {
                let _ = self.store_decision(Source::Tenderlink, &block, &fat_pointer, None, read_state, block_writer);
            }
            BftRequest::ForceFeed { block, fat_pointer, require_certificate, reply } => {
                let source = Source::Imported { require_certificate };
                let _ = self.store_decision(source, &block, &fat_pointer, Some(reply), read_state, block_writer);
            }
        }
    }

    fn propose(&self, read_state: &ReadState, candidate: &mut Option<Hash>) -> Option<TFC> {
        if PARTICIPATION.proposals_paused() {
            return None;
        }
        let params = &self.rules.params;
        let sigma = params.bc_confirmation_depth_sigma;
        let (tip_height, _) = read_state.best_tip()?;
        if (tip_height.0 as u64) < sigma {
            tracing::info!("not enough blocks to enforce finality; tip height: {}", tip_height.0);
            return None;
        }
        // `tip - sigma` is the `snapshot`: the block this proposal finalizes. The certificate
        // carries the sigma headers F+1 ..= tip, the confirmations above the snapshot, and the
        // highest carried header is the tip itself. The snapshot is not carried: it is named by
        // `TFC::snapshot_block_hash()` (`parent(headers[0])`), and `find_block_headers`
        // returns the headers starting AFTER its anchor, which is exactly the window above the
        // snapshot.
        //
        // Guarding on the snapshot height keeps one TFC per PoW block: the tip advancing
        // by one advances the snapshot by one, so each new PoW block is proposable at once.
        let finality_candidate_height = Height(tip_height.0 - sigma as u32);

        let chain = BFT_CHAIN.read().unwrap();
        let final_height = match chain.bft_final_snapshot() {
            None => None,
            // A historical tip with an unknown height cannot justify a proposal.
            Some(snapshot) => Some(snapshot.height?),
        };
        // The parent bft-block's snapshot, for the Linearity check below. A parent carrying no
        // headers is a placeholder from out-of-order ingest and names no snapshot.
        let parent_snapshot_hash = chain
            .blocks
            .last()
            .filter(|b| !b.headers.is_empty())
            .map(|b| Hash(b.snapshot_block_hash().0));
        // 0-based canonical height = the chain index this block will occupy.
        let bft_height = BftHeight64::from_index(chain.blocks.len());
        let fat_ptr = chain.fat_pointer_to_tip();
        if !fat_ptr.certificate.holds_signatures() {
            tracing::info!("not proposing: this node took the tip's certificate on a proof and has no signatures to carry");
            return None;
        }
        let history = chain.next_history(&fat_ptr).ok()?;
        // Parent (current tip) do_not_include, carried forward so the value never regresses.
        let parent_do_not_include = chain.blocks.last().map_or(BlockHeight64(0), |p| p.do_not_include_until_bc_height);
        drop(chain);

        let is_improved_final = final_height.map_or(true, |h| finality_candidate_height > h);
        if !is_improved_final {
            tracing::info!(
                "candidate block can't be final: height {}, final height: {:?}",
                finality_candidate_height.0, final_height
            );
            return None;
        }

        // The +40 candidate clamp. This is a Zebra Crosslink design heuristic, not part of the
        // Crosslink 2 specification, and where it binds the proposal departs from honest
        // proposal (Honest proposal in the Trailing Finality ZIP): `headers_bc` is then a window of `bc_best` ending below
        // its tip rather than its tail. The window still satisfies Tail Confirmation, which is
        // what block validity actually requires, so the departure costs finality speed rather
        // than validity.
        let finality_candidate_height = Height(
            finality_candidate_height.0.min(final_height.map_or(u32::MAX, |h| h.0 + 40)),
        );

        let Some(candidate_hash) = read_state.best_chain_block_hash(finality_candidate_height) else {
            tracing::info!("not proposing: no best-chain block at height {}", finality_candidate_height.0);
            return None;
        };

        *candidate = Some(candidate_hash);

        // Strict Linearity (Trailing Finality ZIP): a proposal whose snapshot is not above the parent
        // bft-block's snapshot on its chain is invalid, so there is no point proposing it. The
        // common cause is a bc reorganization onto a branch that forks below the parent's
        // snapshot, which resolves on its own once a chain containing that snapshot is best
        // again.
        if let Some(parent_snapshot_hash) = parent_snapshot_hash {
            if parent_snapshot_hash == candidate_hash
                || read_state.is_ancestor_of(parent_snapshot_hash, candidate_hash) != Some(true)
            {
                tracing::info!(
                    "not proposing: candidate snapshot {} is not above the parent bft-block's snapshot {}",
                    candidate_hash, parent_snapshot_hash,
                );
                return None;
            }
        }

        let mut headers: Vec<BcBlockHeader> = read_state
            .find_block_headers(vec![candidate_hash], None)
            .into_iter()
            .map(|ch| bc_hdr_to_lrz(&ch.header))
            .collect();
        headers.truncate(sigma as usize);

        // The tip and the headers are two reads of a chain another commit on this thread
        // cannot have moved, but the reads still see the same branch only if the candidate is
        // on it. Tail Confirmation would reject our own proposal otherwise, so check the same
        // thing here and decline instead.
        if headers.len() != sigma as usize {
            tracing::info!(
                "not proposing: the chain returned {} headers above the candidate, not sigma = {}",
                headers.len(), sigma,
            );
            return None;
        }
        let tail_links_to_candidate = headers[0].prev_block == BlockHash(candidate_hash.0)
            && headers
                .windows(2)
                .all(|w| w[1].prev_block == BlockHash::from_header_data(&w[0]));
        if !tail_links_to_candidate {
            tracing::info!("not proposing: the headers above the candidate do not form a chain");
            return None;
        }
        if let Err(reason) = carried_headers_meet_required_difficulty(read_state, candidate_hash, finality_candidate_height, &headers) {
            tracing::info!("not proposing: the headers above the candidate fail Tail Confirmation: {reason}");
            return None;
        }

        // The user-led slashforks scheduled at this BFT height (several rules may share one
        // certificate height). The schedule is canonical, so this filter preserves canonical
        // (ascending pow_activation_height) order -- the same order `validate` requires
        // byte-for-byte.
        let scheduled_slashforks: Vec<SlashForkConfig> = self
            .rules.slashforks
            .rules()
            .iter()
            .filter(|hf| hf.bft_certificate_height == bft_height)
            .cloned()
            .collect();

        // A slashfork block sets do_not_include to the greatest activation height it carries
        // (pointing at this block commits to every certificate in it, so the strictest one
        // governs); otherwise the parent's carries forward so it never regresses (both as
        // `validate` requires).
        let do_not_include = scheduled_slashforks.last().map_or(parent_do_not_include, |last| last.pow_activation_height);
        let Ok(block_height) = BftHeight::try_from(bft_height) else {
            tracing::warn!("Unable to create TFC to propose: BFT height {bft_height} does not fit a block's u32 height");
            return None;
        };
        match TFC::new(params, TFC_VERSION, block_height, fat_ptr, headers, scheduled_slashforks, do_not_include) {
            Ok(mut block) => {
                block.set_parent_history(&history);
                Some(block)
            }
            Err(e) => {
                tracing::warn!("Unable to create TFC to propose, Error={:?}", e);
                None
            }
        }
    }

    /// Keep a final decision pending without changing the chain or publishing a next roster.
    fn park_decision(&mut self, decision: ParkedDecision, reason: &str, db: &ZebraDb) -> Stored {
        let height = BftHeight64::from(decision.block.height);
        let block_hash = decision.block.blake3_hash();
        let pending = (decision.block.height, block_hash);
        match db.bft_pending() {
            Some(saved) if saved == pending => {}
            None => {
                if let Err(err) = db.write_bft_pending(&decision.block, &decision.fat_pointer) {
                    tracing::error!("crosslink: could not durably record pending BFT decision {block_hash}: {err}");
                    std::process::abort();
                }
                if db.bft_pending() != Some(pending) {
                    tracing::error!("crosslink: pending BFT decision {block_hash} was not recorded");
                    std::process::abort();
                }
            }
            Some(saved) => {
                tracing::error!("crosslink: unresolved BFT decision {saved:?} was replaced by {pending:?}");
                std::process::abort();
            }
        }
        if *PARKED_DECISION_HEIGHT.lock().unwrap() == Some(height) {
            tracing::debug!("decided TFC {block_hash} at height {height} is still parked: {reason}");
        } else {
            tracing::warn!("parking decided TFC {block_hash} at height {height}: {reason}");
        }
        publish_parked_decision_height(Some(height));
        self.parked_decision = Some(decision);
        self.row_retry_at = None;
        Stored::Parked
    }

    /// Every decision this node stores comes through here: tenderlink's own, one fetched from a
    /// peer, one supplied from outside, or one it stored before it restarted. Its source sets
    /// which checks it gets and how some outcomes are answered (`Admission`); they run as one
    /// pipeline, and nothing is written until they pass. Then its row is written, it is applied to
    /// the chain in one step (`apply_decision`), and its tip published. A row that cannot be
    /// written applies nothing: tenderlink's decision is parked and tried again every
    /// `ROW_RETRY_INTERVAL`, any other is refused and taken when it comes again.
    /// A decision can advance the BFT-final snapshot (Rule B1 of the Trailing Finality ZIP).
    /// Local finality advances through the best chain under Rule L1.
    /// Only an import has a `reply`, answered here whatever happens: `Ok`, or why it was refused.
    /// Tenderlink follows the published tip instead. Tenderlink's own decision can still panic
    /// here on a broken internal invariant; a conflict, block-rule failure or signature failure
    /// is reported, never a halt or a crash.
    fn store_decision(
        &mut self,
        source: Source,
        block: &TFC,
        fat_pointer: &FatPointerToTFC,
        reply: Option<ImportReply>,
        read_state: &ReadState,
        block_writer: &mut WriteBlockWorkerTask,
    ) -> Result<Stored, Refusal> {
        // Stored rows restore an earlier decision. Only sample new decisions,
        // and emit a row only if this attempt reaches publication.
        let before = if source == Source::Stored { None } else { block_writer.decision_state() };
        let admitted: Result<(TFCHash, Arc<VotingRoster>, SnapshotRoster, History), Refusal> = 'admit: {
            if bft_is_dropped() {
                break 'admit Err(Refusal::not_yet("BFT is dropped on this node".to_string()));
            }
            let height = BftHeight64::from(block.height);
            // Who votes at the next height: the tip's roster for it.
            let voting = self.rules.next_voting_roster(&BFT_CHAIN.read().unwrap());

            let (opt_out, answers, seen_as) = match source {
                // Nothing vouches for it but its certificate. Heights below the next are checked by
                // the sync loop (`check_decided_height`); linkage and headers are block rules here.
                Source::Fetched => (
                    CHECK_DECIDED_HEIGHT | CHECK_LINKS_TO_TIP | CHECK_HEADERS | CHECK_GENESIS_ROSTER,
                    0,
                    "a peer served",
                ),
                // Supplied from outside, for any height and answered at once. Linkage and headers are
                // block rules here.
                Source::Imported { require_certificate } => (
                    CHECK_GENESIS_NOT_FETCHED | CHECK_NEXT_HEIGHT | CHECK_CERTIFICATE_EARLY
                        | CHECK_ROSTER_STAKE * Admission::from(!require_certificate)
                        | CHECK_SNAPSHOT_HELD | CHECK_LINKS_TO_TIP | CHECK_HEADERS,
                    CONFLICT_REFUSES,
                    "an import carried",
                ),
                Source::Tenderlink => {
                    let () = ASSUME_TENDERLINK_DECIDES_ON_ITS_OWN_QUORUM;
                    (
                        CHECK_PARKED | CHECK_GENESIS_NOT_FETCHED | CHECK_NEXT_HEIGHT | CHECK_ROSTER_STAKE
                            | CHECK_CERTIFICATE_EARLY | CHECK_SNAPSHOT_HELD | CHECK_LINKS_TO_TIP | CHECK_HEADERS
                            | CHECK_FITS_ROSTER | CHECK_QUORUM | CHECK_GENESIS_ROSTER,
                        FAULTS_ARE_BUGS | PARK_UNSETTLED | REPORT_REFUSED_RULES,
                        "this node's tenderlink decided",
                    )
                }
                // A row this node stored: it gets the checks `restore` gives the rows it replays.
                Source::Stored => {
                    let () = ASSUME_REPLAY_ROWS_ARE_THIS_NODES;
                    (
                        CHECK_NAMES_BLOCK | CHECK_DECIDED_HEIGHT | CHECK_GENESIS_NOT_FETCHED | CHECK_ROSTER_STAKE
                            | CHECK_FITS_ROSTER | CHECK_BLOCK_RULES | CHECK_GENESIS_ROSTER,
                        MARK_MISSING_SNAPSHOT,
                        "this node stored",
                    )
                }
            };
            let admission = (CHECK_ALL & !opt_out) | answers;
            let does = |what: Admission| admission & what != 0;
            // A broken fact: the sender's fault, or a bug in this node.
            let fault = |why: String| {
                if does(FAULTS_ARE_BUGS) {
                    panic!("{why}");
                }
                Refusal::fault(why)
            };

            // Hashing re-serializes the block, so it is done once.
            let block_hash = block.blake3_hash();
            if source != Source::Stored && self.stored_from.is_some() && bft_is_suspended() {
                break 'admit Err(Refusal::not_yet("restoring an earlier stored BFT decision".to_string()));
            }
            // Only fully checked external decisions can repair the public history.
            // Deterministic bootstrap genesis can also be reconstructed locally.
            let db = &block_writer.finalized_state.db;
            if source != Source::Stored && bft_is_suspended() && db.bft_history_from(block.height) {
                let certified = matches!(source, Source::Fetched | Source::Imported { require_certificate: true });
                let bootstrap = source == Source::Tenderlink && height == BftHeight64(0) && !self.rules.fetches_genesis();
                if height != next_height() || !(certified || bootstrap) || !db.bft_repair_matches(block.height, block_hash, fat_pointer) {
                    break 'admit Err(Refusal::refused(format!("cannot establish the original BFT decision at height {height}")));
                }
            }
            if let Some((pending_height, pending_hash)) = block_writer.finalized_state.db.bft_pending() {
                if height >= BftHeight64::from(pending_height)
                    && (block.height != pending_height || block_hash != pending_hash)
                {
                    break 'admit Err(Refusal::not_yet(format!(
                        "recovering certified BFT decision {pending_hash} at height {} before another decision",
                        pending_height.0,
                    )));
                }
            }
            if does(CHECK_NAMES_BLOCK) && fat_pointer.points_at_block_hash() != block_hash {
                break 'admit Err(fault(format!(
                    "Fat Pointer hash does not match block hash. fp: {} block: {}",
                    fat_pointer.points_at_block_hash(), block_hash,
                )));
            }
            // Tenderlink decides one height at a time, so it can be at a height the sync loop has
            // decided from peers since; the stored decision stands. Another block there needs a
            // conflicting quorum: finalizers equivocated, which is reported, never a halt.
            if does(CHECK_DECIDED_HEIGHT) && height < next_height() {
                match self.check_decided_height(block, fat_pointer, seen_as) {
                    DecidedCheck::Invalid { why } => {
                        if does(FAULTS_ARE_BUGS) {
                            tracing::error!(
                                height = height.0,
                                %block_hash,
                                %why,
                                certificate = %hex::encode(fat_pointer.to_bytes()),
                                "crosslink: this node's tenderlink decision has an invalid certificate for an \
                                 already-decided height. It is not stored; the decided chain is unchanged.",
                            );
                        }
                        break 'admit Err(Refusal::refused(why));
                    }
                    DecidedCheck::Conflict if does(CONFLICT_REFUSES) => break 'admit Err(Refusal::refused(format!(
                        "BFT height {height} is decided already with another block; this one's certificate is valid, \
                         so it is reported as a conflicting quorum",
                    ))),
                    DecidedCheck::NotChecked if does(CONFLICT_REFUSES) => {
                        break 'admit Err(Refusal::refused(format!("BFT height {height} is decided already with another block")));
                    }
                    DecidedCheck::Same | DecidedCheck::Conflict | DecidedCheck::NotChecked => {
                        // An import is accepted once; saying so beats a roster check of the wrong
                        // height that would refuse it for a reason that is not true.
                        if let Some(reply) = reply {
                            let _ = reply.send(Err(format!("BFT height {} is decided already with this block", block.height)));
                        }
                        return Ok(Stored::AlreadyDecided);
                    }
                }
            }
            // A parked decision at the next height is final already and waits only to be stored;
            // storing another one there would fork the chain under it.
            if does(CHECK_PARKED) && source != Source::Stored && self.parked_decision.is_some() {
                break 'admit Err(Refusal::not_yet("a decided TFC is waiting to be stored".to_string()));
            }
            // Judged by our bootstrap config, so not the sender's fault.
            if does(CHECK_GENESIS_NOT_FETCHED) && height == BftHeight64(0) && !self.rules.fetches_genesis() {
                break 'admit Err(Refusal::refused("genesis is derived from the chain, never fetched".to_string()));
            }
            if does(CHECK_NEXT_HEIGHT) && height != next_height() {
                break 'admit Err(Refusal::not_yet(format!("BFT height {height} is not the next height to decide")));
            }
            // Past genesis, a roster with no stake has no honest decision to accept: the chain has
            // failed, and only an operator can move it on (an import). Hold the decision, say so once.
            if does(CHECK_ROSTER_STAKE) && height > BftHeight64(0) && voting.roster.iter().map(|member| member.stake).sum::<u64>() == 0 {
                if !ZERO_STAKE_REPORTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    tracing::error!(
                        "crosslink: BFT height {} has no stake in its roster, so no decision there is accepted from peers. \
                         BFT cannot continue without manual intervention.",
                        height,
                    );
                }
                break 'admit Err(Refusal::not_yet(format!("BFT height {height} has no stake in its roster")));
            }
            if does(CHECK_LINKS_TO_TIP) && !links_to_tip(&BFT_CHAIN.read().unwrap(), block) {
                break 'admit Err(Refusal::refused(format!("the stored decision at BFT height {height} does not link to the decided tip")));
            }
            if does(CHECK_HEADERS) && block.headers.is_empty() {
                break 'admit Err(Refusal::refused(format!("BFT height {height} is stored without headers")));
            }
            // Screen before occupying a fetch slot or marking a snapshot as
            // decided. A corrupt row must go to repair even if its snapshot
            // is missing. Recheck peer certificates before storing them.
            let quorum = does(CHECK_QUORUM);
            if does(CHECK_CERTIFICATE_EARLY) && !self.screened_certificate.as_ref()
                .is_some_and(|(h, q, p)| *h == height && *q == quorum && p == fat_pointer)
            {
                let verdict = if source == Source::Stored && !fat_pointer.certificate.holds_signatures() {
                    // A proof covered it when the row was written.
                    let () = ASSUME_REPLAY_ROWS_ARE_THIS_NODES;
                    if names_quorum(fat_pointer, height, &voting) { Verdict::Valid } else { Verdict::Invalid }
                } else if quorum {
                    judge(fat_pointer, height, &voting)
                } else if voting.signatures_are_valid(fat_pointer) {
                    Verdict::Valid
                } else {
                    Verdict::Invalid
                };
                match verdict {
                    Verdict::Valid => {}
                    Verdict::Undetermined => {
                        break 'admit Err(Refusal::not_yet(format!("the certificate for BFT height {height} has neither its signatures nor a proof")));
                    }
                    Verdict::Invalid => {
                        break 'admit Err(Refusal::refused(format!("the fat pointer is not a valid certificate for BFT height {height}")));
                    }
                }
                self.screened_certificate = Some((height, quorum, fat_pointer.clone()));
            }
            // Nothing about it settles before its snapshot is committed. Checking that first keeps a
            // decision waiting in the fetch window from being verified again on every PoW commit.
            if does(CHECK_SNAPSHOT_HELD) {
                let snapshot = Hash(block.snapshot_block_hash().0);
                if snapshot_height(block_writer, snapshot).is_none() {
                    if does(MARK_MISSING_SNAPSHOT) {
                        // On the decided chain: fetched whatever height a peer alleges, and never expired.
                        mark_decided_missing(snapshot);
                        block_writer.trace_finality(network_trace::finality::Event::Need(snapshot));
                    }
                    break 'admit Err(Refusal::not_yet(format!("the snapshot of BFT height {height} is not held yet")));
                }
            }
            if does(CHECK_FITS_ROSTER) && !fat_pointer.certificate.fits_active_roster(&self.rules.params) {
                break 'admit Err(Refusal::refused(format!(
                    "the fat pointer has a signer bitmap naming positions {:?}, past the {} seats of the active roster",
                    fat_pointer.certificate.positions().collect::<Vec<_>>(),
                    self.rules.params.active_roster_max_n,
                )));
            }
            if does(CHECK_BLOCK_RULES) {
                let (status, reason) = self.rules.validate_with_hash(&BFT_CHAIN.read().unwrap(), read_state, block, block_hash);
                match status {
                    TMStatus::Pass => {}
                    // Tenderlink decides only on a Pass from this node, so the block this
                    // re-validation lacks was here then and has been dropped from the non-finalized
                    // state since. The decision is final regardless; it is recorded once that block is
                    // back. Recording it now with the last roster would guess the next height's
                    // validator set, which is the stake at a snapshot this node does not hold.
                    // `may_pass_later` tells such a Fail from one the block rules settle.
                    TMStatus::Fail if reason.may_pass_later() && does(PARK_UNSETTLED) => {
                        if let TMStatusReason::NeedsBlock { hash } = &reason {
                            // The proposal holds a decision's worth of precommits, so the block it
                            // needs is on the decided chain: fetched whatever height a peer alleges,
                            // and BFT is dropped if it turns out to conflict with a committed block.
                            mark_decided_missing(Hash(hash.0));
                            block_writer.trace_finality(network_trace::finality::Event::Need(Hash(hash.0)));
                        }
                        return Ok(self.park_decision(ParkedDecision {
                            source,
                            block: block.clone(),
                            fat_pointer: fat_pointer.clone(),
                            reply,
                        }, &format!("{reason:?}"), &block_writer.finalized_state.db));
                    }
                    // A fetched decision waits in the fetch window; an import is answered at once.
                    TMStatus::Fail if reason.may_pass_later() => {
                        break 'admit Err(Refusal::not_yet(format!("PoS validation = {status:?}: {reason:?}")));
                    }
                    TMStatus::Fail => {
                        // Tenderlink validated the proposal against this node's chain when it arrived,
                        // so a rule that refuses it now means that chain moved under it. Not stored and
                        // not a crash: tenderlink waits at this height until the tip passes it.
                        if does(REPORT_REFUSED_RULES) {
                            metrics::counter!("state.crosslink.bft_own_decisions_refused").increment(1);
                            tracing::error!(
                                "crosslink: this node's tenderlink decided TFC {} at height {}, which now fails this \
                                 node's block rules ({reason:?}). It is not stored; tenderlink waits until that height is \
                                 decided from peers.",
                                block_hash, block.height,
                            );
                        }
                        break 'admit Err(Refusal::refused(format!("PoS validation = {status:?}: {reason:?}")));
                    }
                }
            }
            // Vote namespacing: the precommit signatures were made at this block's height with that
            // height's namespace folded in, so they are verified with the same namespace. Without the
            // quorum check, a node would hand miners, as the tip's certificate, a pointer its own
            // admission refuses.
            if source != Source::Stored && quorum {
                match judge(fat_pointer, height, &voting) {
                    Verdict::Valid => {}
                    // The proof was here for the first check and has been pushed out since.
                    Verdict::Undetermined => {
                        self.screened_certificate = None;
                        break 'admit Err(Refusal::not_yet(format!("the certificate for BFT height {height} has neither its signatures nor a proof")));
                    }
                    Verdict::Invalid => {
                        break 'admit Err(Refusal::refused(format!("the fat pointer is not a valid certificate for BFT height {height}")));
                    }
                }
            } else if source != Source::Stored
                && does(CHECK_SIGNATURES)
                // Nobody signs the genesis decision a node derives.
                && !(height == BftHeight64(0) && fat_pointer.certificate.is_empty())
                && !voting.signatures_are_valid(fat_pointer)
            {
                if does(FAULTS_ARE_BUGS) {
                    // Preserve the certificate and local context without accepting the decision.
                    // Tenderlink waits for a valid decided tip, as on a block-rule refusal.
                    tracing::error!(
                        height = height.0,
                        %block_hash,
                        vote_namespace = %hex::encode(voting.vote_namespace),
                        roster = ?voting.roster.iter().map(|member| (member.pub_key.to_string(), member.stake)).collect::<Vec<_>>(),
                        certificate = %hex::encode(fat_pointer.to_bytes()),
                        "crosslink: this node's tenderlink decision has invalid certificate signatures. \
                         It is not stored; tenderlink waits until that height is decided from peers.",
                    );
                }
                break 'admit Err(Refusal::refused(format!(
                    "the fat pointer for BFT height {height} carries a signature that does not verify",
                )));
            }
            // Mandatory for every authoritative source, including bootstrap and stored replay:
            // block-rule success from a read view cannot substitute for the writer's aggregate.
            let snapshot_hash = Hash(block.snapshot_block_hash().0);
            let snapshot = match snapshot_roster(block_writer, snapshot_hash) {
                Ok(snapshot) => snapshot,
                Err(refusal) => {
                    if snapshot_height(block_writer, snapshot_hash).is_none()
                        && (does(MARK_MISSING_SNAPSHOT) || does(PARK_UNSETTLED))
                    {
                        mark_decided_missing(snapshot_hash);
                        block_writer.trace_finality(network_trace::finality::Event::Need(snapshot_hash));
                    }
                    if does(PARK_UNSETTLED) {
                        return Ok(self.park_decision(ParkedDecision {
                            source, block: block.clone(), fat_pointer: fat_pointer.clone(), reply,
                        }, &refusal.why, &block_writer.finalized_state.db));
                    }
                    break 'admit Err(refusal);
                }
            };
            // The stake at the genesis decision's snapshot is the next height's roster, so it must
            // have some, or BFT could never decide again (the bootstrap refuses to start tenderlink
            // on such a roster).
            if does(CHECK_GENESIS_ROSTER) && height == BftHeight64(0) && !has_stake(&snapshot.stakes) {
                break 'admit Err(Refusal::refused(format!(
                    "the BFT genesis finalizes {}, where nothing is bonded, so BFT would have no roster",
                    snapshot.final_snapshot.1,
                )));
            }
            // Stored decisions bypass live block validation. Verify their exact
            // predecessor histories too, before writing, publishing or resuming.
            let history = match BFT_CHAIN.read().unwrap().checked_history(block) {
                Ok(history) => history,
                Err(reason) => break 'admit Err(Refusal::refused(format!("BFT height {height}: {reason}"))),
            };
            Ok((block_hash, voting, snapshot, history))
        };
        let (block_hash, voted, snapshot, history) = match admitted {
            Ok(admitted) => admitted,
            Err(refusal) => {
                if let Some(reply) = reply {
                    let _ = reply.send(Err(refusal.why.clone()));
                }
                return Err(refusal);
            }
        };

        let height = BftHeight64::from(block.height);

        // The row first, outside the chain lock, so readers never wait on a disk write. A stored
        // row is the one it was read from. A crash after the row lands, while the snapshot is still
        // only in the non-finalized state, leaves a row whose snapshot the next run may not hold;
        // `restore` holds output until that row and its successors are replayed.
        if source != Source::Stored
            || block_writer.finalized_state.db.bft_pending() == Some((block.height, block_hash))
        {
            use std::sync::atomic::Ordering::SeqCst;
            let written = if FAILING_DECISION_WRITES.fetch_update(SeqCst, SeqCst, |n| n.checked_sub(1)).is_ok() {
                Err("a test made this write fail".to_string())
            } else {
                block_writer.finalized_state.db
                    .write_bft_decision(block.height, block, fat_pointer)
                    .map_err(|err| err.to_string())
            };
            if let Err(err) = written {
                metrics::counter!("state.crosslink.bft_decision_writes_failed").increment(1);
                // The engine hands each decision over once, so its own is kept for `tick` to try
                // again. Genesis is not the engine's: `bootstrap` derives it again. Kept in memory
                // only: the disk that refused the row would refuse a pending one, and a node that
                // stops before the row is written takes the height from peers.
                if source == Source::Tenderlink && height > BftHeight64(0) {
                    if self.row_retry_at.is_none() {
                        tracing::error!("could not store BFT decision at height {height}: {err}; it is not applied, and is tried again every {ROW_RETRY_INTERVAL:?}");
                    }
                    self.row_retry_at = Some(super::clock() + ROW_RETRY_INTERVAL);
                    publish_parked_decision_height(Some(height));
                    self.parked_decision = Some(ParkedDecision {
                        source, block: block.clone(), fat_pointer: fat_pointer.clone(), reply,
                    });
                    return Ok(Stored::Parked);
                }
                tracing::error!(
                    "could not store BFT decision at height {height}: {err}; it is not applied, and is taken when it comes again",
                );
                let refusal = Refusal::not_yet(format!("BFT height {} could not be stored: {err}", block.height));
                if let Some(reply) = reply {
                    let _ = reply.send(Err(refusal.why.clone()));
                }
                return Err(refusal);
            }
        }
        let () = ASSUME_ROW_BEFORE_APPLY;
        // The writer supplied both the exact snapshot height and its aggregate before any
        // chain mutation. Read before the lock, still true under it; so are the checks above.
        let () = ASSUME_SYNC_THREAD_SOLE_WRITER;

        let tip = {
            let mut chain = BFT_CHAIN.write().unwrap();
            chain.certificate_history = history;
            apply_decision(
                &mut chain, &self.rules.network, self.rules.slashforks.rules(), block.clone(), block_hash, fat_pointer.clone(),
                Arc::clone(&voted), Some(snapshot.stakes), Some(snapshot.final_snapshot.0),
            )
        };
        // The keys the next height co-signs, checks and refuses by, before tenderlink can take the
        // tip and start that height. While `restore` replays stored rows tenderlink is not running
        // (`launch` is still held), and `start_from_tip` sets them once the chain is loaded; a
        // stored row taken in later (`feed_stored`, with tenderlink running) sets them here.
        if source != Source::Stored || self.launch.is_none() {
            publish_decided_hot_keys(block_writer, self.hot_keys.as_ref(), &mut self.cosignatures_logged);
        }
        let () = ASSUME_TIP_PUBLISHED_AFTER_ROW;
        publish_tip(&tip);
        if network_trace::finality::feedback_enabled() {
            let origin = match source {
                Source::Tenderlink => "Engine",
                Source::Fetched => "Fetched",
                Source::Imported { require_certificate: true } => "CertifiedImport",
                Source::Imported { require_certificate: false } => "Import",
                Source::Stored => "Stored",
            };
            network_trace::finality::feedback(|| format!(
                "Decided {origin} {} {block_hash} {} {}", block.height.0,
                Hash(block.snapshot_block_hash().0), super::fin::pointer_id(fat_pointer)
            ));
        }
        // Give the regtest observer the committed engine decision even when the
        // branch recorder is disabled or failed to open.
        if source == Source::Tenderlink && block.height.0 != 0 && self.rules.network.is_regtest() {
            if let Some(root) = std::env::var_os("BFT_FEEDBACK_EXPORT") {
                use std::io::Write;
                let packet = super::bft_sync::bft_decisions_packet([(BftHeight64(block.height.0.into()), block, fat_pointer)]);
                let path = std::path::PathBuf::from(root).join(format!("decision-{}.bin", block.height.0));
                if let Err(error) = std::fs::File::create_new(path).and_then(|mut f| f.write_all(&packet)) {
                    tracing::error!(%error, "cannot export regtest feedback decision");
                    network_trace::finality::feedback(|| format!("ExportFailed {}", error.kind()));
                }
            }
        }
        // A repair may have filled a hole below many durable decisions.
        // Resume replay before authorizing any new output.
        if source != Source::Stored && bft_is_suspended()
            && BftHeight::try_from(next_height()).is_ok_and(|h| block_writer.finalized_state.db.bft_history_from(h))
        {
            self.stored_from = Some(next_height());
        }
        resume_if_reconstructed(block_writer);
        if let Some(trace) = &mut self.snapshot_trace {
            let event = if source == Source::Stored { SnapshotEvent::Restored } else { SnapshotEvent::Applied };
            trace_snapshot(trace, &BFT_CHAIN.read().unwrap(), event);
        }
        if source == Source::Stored {
            // The writer starts tracing at Boot, after initial replay. A
            // later replay can change the tip without a new BFT decision.
            block_writer.trace_finality(network_trace::finality::Event::Replay(Hash(block_hash.0)));
        } else {
            block_writer.trace_finality(network_trace::finality::Event::Decision);
        }
        if let Some(before) = before {
            block_writer.trace_decision(before, &tip);
        }
        if source == Source::Stored {
            tracing::debug!(name: "bft.certificate_restored", height = block.height.0);
            return Ok(Stored::Decided);
        }
        let finalized_hash = tracing::field::display(tip.final_snapshot.hash);
        if source == Source::Tenderlink {
            tracing::info!(name: "bft.certificate_committed", height = block.height.0, finalized_hash);
            log_pq_stats(block.height.0, &fat_pointer, &voted, self.hot_keys.as_ref());
        } else {
            tracing::debug!(name: "bft.certificate_committed", height = block.height.0, finalized_hash);
        }
        if let Some(reply) = reply {
            let _ = reply.send(Ok(()));
        }
        Ok(Stored::Decided)
    }

    /// Replay the persisted chain into the store, and start tenderlink at its next height if it
    /// holds anything, at startup only. An empty store means no genesis is stored: BFT genesis is
    /// built once the PoW chain is at or above the finality height (see `tick`), which may
    /// already be the case. Each stored decision goes through `store_decision` as
    /// `Source::Stored`. Hold output until every stored snapshot and roster is available.
    ///
    /// Rosters are recomputed from the bonds at each height's snapshot, never read back as
    /// stored bytes: a roster that disagreed with the stored votes would re-index every one of
    /// them through seats that never voted.
    fn restore(&mut self, read_state: &ReadState, block_writer: &mut WriteBlockWorkerTask) {
        let restores = BFT_RESTORES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        RECENCY_STATUS.send_modify(|status| status.bft_restores = restores);
        // The stored chain is taken in one decision at a time, and only its newest blocks are kept
        // (`HeldBlocks`), so it is never all in memory.
        let stored = |height: BftHeight| block_writer.finalized_state.db.bft_decision(height);

        // A tip past the finality height does not mean genesis was stored. Genesis is decided
        // at the start of a tick and the same tick's commit loop can carry the tip past
        // that height. On bootstrap networks the first tick can derive genesis
        // from the headers above h1. A gap below later rows instead suspends
        // participation until a matching repair can replay the stored suffix.
        if stored(BftHeight(0)).is_none() {
            if let (Some(finality_height), Some((tip, _))) =
                (self.rules.params.bootstrap.finality_height(), read_state.best_tip())
            {
                if tip.0 >= finality_height {
                    tracing::info!(
                        "crosslink restore: tip {} is at or above the BFT finality height {} and no \
                         BFT chain is stored; BFT genesis will be derived from the chain on the first tick",
                        tip.0, finality_height,
                    );
                }
            }
        }

        let db = &block_writer.finalized_state.db;
        // Dropping BFT outlives a restart (Rule B4 of the Trailing Finality ZIP). Only
        // `recover_from_changed_slashforks`, before this, takes it back.
        if let Some((dropped_height, dropped_hash)) = db.crosslink_bft_dropped() {
            stop_bft(
                format!(
                    "It was dropped before this node last stopped: following Π_bft needed block \
                     {dropped_hash} at height {}, which conflicts with this node's committed chain.",
                    dropped_height.0,
                ),
                block_writer.finalized_state.db.path(),
            );
            self.load_dropped_chain(block_writer, (dropped_height, dropped_hash));
            return;
        }
        if let Some(StoredDecision { block, fat_pointer }) = db.bft_pending_decision() {
            PARTICIPATION.suspend();
            tracing::warn!(
                "crosslink: pausing BFT output and local finality while recovering certified TFC {} at height {}",
                block.blake3_hash(), block.height.0,
            );
            publish_parked_decision_height(Some(BftHeight64::from(block.height)));
            self.parked_decision = Some(ParkedDecision { source: Source::Tenderlink, block, fat_pointer, reply: None });
        }

        // Every stored decision comes in through `store_decision`, oldest first, as any other
        // decision does. It stops at the first one whose snapshot this state lacks: the next
        // height's roster is the stake there. `feed_stored` takes it and the rest in later.
        self.stored_from = Some(BftHeight64(0));
        self.feed_stored(read_state, block_writer);
        let decided_n = next_height();
        if self.stored_from.is_some() {
            // A decision's row is written before its snapshot is durable: the snapshot can still
            // be only in the non-finalized state, which a crash, a lost backup or a disabled one
            // does not bring back. The decision is still final; it is taken in once PoW sync has
            // the snapshot again.
            let snapshot = BftHeight::try_from(decided_n).ok()
                .and_then(|height| block_writer.finalized_state.db.bft_decision(height))
                .map(|decision| Hash(decision.block.snapshot_block_hash().0));
            if let Some(snapshot) = snapshot {
                tracing::warn!(
                    "crosslink restore: BFT height {decided_n} finalizes {snapshot}, whose snapshot or stake aggregate \
                     is unavailable; waiting to reconstruct that height",
                );
            }
        }
        if block_writer.crosslink_at_commit_boundary() {
            PARTICIPATION.suspend();
            tracing::warn!("crosslink: recovering a fork at the reorganization boundary, holding BFT until the next PoW selection");
        }
        if bft_is_suspended() {
            self.spawn_deferred = true;
            publish_tenderlink_held(true);
            return;
        }
        let Some(tip) = BFT_CHAIN.read().unwrap().tip.clone() else { return };
        tracing::info!(
            "crosslink restore: resuming BFT at height {}, finalizing bc height {}",
            decided_n, tip.final_snapshot.height.expect("live decisions have a snapshot height").0,
        );
        self.start_from_tip(block_writer);
    }

    /// Loads a chain whose BFT was dropped before this node last stopped: nothing is decided from
    /// it, but bc-blocks cite it, so it is loaded whole, checking only that each decision links to
    /// the one before. Each TFC still names its own snapshot.
    fn load_dropped_chain(&mut self, block_writer: &WriteBlockWorkerTask, dropped: (Height, Hash)) {
        assert!(bft_is_dropped(), "historical fallback requires BFT to be permanently stopped");
        let slashforks = Arc::clone(&self.rules.slashforks);
        let slashforks = slashforks.rules();
        let db = &block_writer.finalized_state.db;
        let mut chain = BFT_CHAIN.write().unwrap();
        while let Some(StoredDecision { block, fat_pointer, .. }) = BftHeight::try_from(BftHeight64::from_index(chain.blocks.len())).ok().and_then(|height| db.bft_decision(height)) {
            let () = ASSUME_REPLAY_ROWS_ARE_THIS_NODES;
            if !links_to_tip(&chain, &block) || block.headers.is_empty() {
                break;
            }
            let snapshot = Hash(block.snapshot_block_hash().0);
            // Historical-reference fallback ONLY: PoW blocks still cite this dropped chain.
            // BFT is stopped before replay; these carried rosters cannot authorize new decisions
            // or restart signing. Live/bootstrap/ordinary stored decisions must resolve both facts.
            let (height, stakes) = match snapshot_roster(block_writer, snapshot) {
                Ok(held) => (Some(held.final_snapshot.0), Some(held.stakes)),
                Err(_) => (dropped_snapshot_height(block_writer, snapshot, dropped), None),
            };
            // Voted on by the roster the chain holds for its height, as when it was decided.
            let voted = next_voting(&chain, &self.rules.network, slashforks);
            let block_hash = block.blake3_hash();
            // This path cannot sign. A missing snapshot must not fabricate
            // a verified frontier from the carried-forward fallback roster.
            match chain.checked_history(&block) {
                Ok(history) => chain.certificate_history = history,
                Err(reason) => {
                    tracing::warn!(reason, height = block.height.0,
                        "cannot establish the dropped chain's certificate history, retaining verified prefix");
                    break;
                }
            }
            let tip = apply_decision(&mut chain, &self.rules.network, slashforks, block, block_hash, fat_pointer, voted, stakes, height);
            let () = ASSUME_TIP_PUBLISHED_AFTER_ROW;
            publish_tip(&tip);
            if let Some(trace) = &mut self.snapshot_trace {
                trace_snapshot(trace, &chain, SnapshotEvent::Dropped);
            }
        }
    }

    /// Starts tenderlink at the height after the decided tip held in memory. False, starting
    /// nothing, when there is no tip or the tip's own decision cannot be read back (every applied
    /// decision's row was written, so only a read that fails): a later decision publishes a tip
    /// that can be.
    fn start_from_tip(&mut self, block_writer: &WriteBlockWorkerTask) -> bool {
        publish_decided_hot_keys(block_writer, self.hot_keys.as_ref(), &mut self.cosignatures_logged);
        let Some(tip) = BFT_CHAIN.read().unwrap().tip.clone() else { return false };
        let db = &block_writer.finalized_state.db;
        if BftHeight::try_from(tip.height).ok().and_then(|height| db.bft_decision(height)).is_none() {
            tracing::warn!(
                "crosslink: the BFT decision at the tip, height {}, cannot be read back from the store; \
                 tenderlink starts once a later height is decided",
                tip.height,
            );
            return false;
        }
        self.spawn_tenderlink(tip.next_roster.clone(), tip.height.next(), tip.next_voting.vote_namespace);
        true
    }

    /// Decide genesis (finalizing h1 on the PoW side and taking h1's aggregated stakes as the
    /// roster for height 1) and start tenderlink at height 1.
    fn bootstrap(&mut self, read_state: &ReadState, block_writer: &mut WriteBlockWorkerTask) {
        let bootstrap = self.rules.params.bootstrap;
        let (Some(roster_height), Some(finality_height)) = (bootstrap.roster_height(), bootstrap.finality_height()) else {
            return;
        };
        // Genesis is decided exactly once. `apply_decision` asserts the block it is given validates
        // against the chain, and a genesis already at index 0 fails that assert -- which under
        // `panic = abort` takes the node down.
        // A genesis below the held blocks was decided and stored, so it is a real block.
        let genesis_decided = {
            let chain = BFT_CHAIN.read().unwrap();
            chain.blocks.base() > 0 || chain.blocks.get(0).is_some_and(|b| !b.headers.is_empty())
        };
        if genesis_decided {
            return;
        }
        // A parked genesis is decided already and waits only for its snapshot. With BFT dropped
        // nothing is decided, so trying every tick would only log the refusal every tick.
        if self.parked_decision.is_some() || bft_is_dropped() {
            return;
        }
        let Some((genesis, fat_pointer)) = self.rules.build_bootstrap_genesis(read_state) else {
            return;
        };
        tracing::info!(
            "crosslink bootstrap: PoW reached height {}; deciding BFT genesis {} which finalizes height {}",
            finality_height, genesis.blake3_hash(), roster_height,
        );
        match self.store_decision(Source::Tenderlink, &genesis, &fat_pointer, None, read_state, block_writer) {
            Ok(_) => {
                self.pending_bootstrap = Some(genesis.blake3_hash());
                self.finish_bootstrap(block_writer);
            }
            Err(refusal) => tracing::error!("crosslink bootstrap: genesis could not be finalized: {}", refusal.why),
        }
    }

    /// Start tenderlink once the bootstrap genesis decision has committed. Genesis finalizes a
    /// block every chain at the finality height holds, so this normally succeeds on the tick
    /// that decided it.
    fn finish_bootstrap(&mut self, block_writer: &mut WriteBlockWorkerTask) {
        if self.pending_bootstrap.is_none() {
            return;
        }
        // Stored once the chain has a tip; a parked genesis waits for its snapshot.
        let Some(tip) = BFT_CHAIN.read().unwrap().tip.clone() else { return };
        self.pending_bootstrap = None;
        if tip.height > BftHeight64(0) {
            // More than genesis was decided while it waited: start from the tip as any start does.
            self.start_from_tip(block_writer);
            return;
        }
        self.spawn_tenderlink(tip.next_roster.clone(), tip.height.next(), tip.next_voting.vote_namespace);
    }

    /// Start tenderlink at `initial_height` with `roster`, and mark BFT active. Refuses
    /// an empty roster: BFT height 1's roster is fixed by the stakes at h1, so nothing would ever
    /// change. Dropping the launch on that path is what stops the caller retrying: genesis is
    /// already decided and stored, and `store_decision` refuses to store it twice.
    fn spawn_tenderlink(&mut self, roster: Vec<SortedRosterMember>, initial_height: BftHeight64, vote_namespace: VoteNamespace) {
        if bft_is_suspended() {
            self.spawn_deferred = true;
            publish_tenderlink_held(true);
            return;
        }
        if roster.is_empty() {
            tracing::error!(
                "BFT height {} has an empty roster: no stake was bonded by the bootstrap roster height ({:?}). BFT will not run on this chain.",
                initial_height, self.rules.params.bootstrap,
            );
            self.launch = None;
            return;
        }
        if bft_is_dropped() {
            self.launch = None;
            return;
        }
        // A node with a signing image beside its seed is never held back (see `has_signing_image`).
        if self.catching_up && !self.has_signing_image {
            if !self.spawn_deferred {
                tracing::info!("holding tenderlink back until the decided BFT chain is caught up with peers");
            }
            // `tick` starts it from the decided tip once caught up.
            self.spawn_deferred = true;
            publish_tenderlink_held(true);
            return;
        }
        let Some(launch) = &self.launch else { return };
        // Tenderlink does not know the heights an `import-chain` is still loading
        // (`IMPORT_SIGNING_FLOOR`): a vote of its own at one of them could race the import's. It
        // starts only above them, and above any height its key may have signed at in an image set
        // aside (`signing_floor`). The node follows its peers' decisions meanwhile.
        let import_floor = IMPORT_SIGNING_FLOOR.lock().unwrap().map(BftHeight64::from);
        let image = SigningImage {
            path: &launch.image_path,
            key: launch.hot_keys.identity(),
            limits: signing_image_limits(&self.rules.params),
        };
        let backend = match image.open_at(initial_height, import_floor.max(self.signing_floor)) {
            Ok(backend) => backend,
            Err(ImageRefused::UpTo(floor)) => {
                if !self.spawn_deferred {
                    if floor == SIGNS_NOTHING {
                        tracing::error!("holding tenderlink back: this node signs nothing, for the reason logged when it started");
                    } else if self.signing_floor == Some(floor) {
                        tracing::error!(
                            "holding tenderlink back until the decided BFT chain passes height {floor}: this node's key may have \
                             signed up to there, in a signing image set aside when the slash fork rules changed. Where the \
                             finalizers all took one rule out of their config, all are held back, and BFT stays at height \
                             {initial_height}. A new slash fork rule with bft_certificate_height = {initial_height}, in the config of each, lets them sign.",
                        );
                    } else {
                        tracing::info!("holding tenderlink back until the decided BFT chain passes height {floor}, the last an import loads");
                    }
                }
                // `tick` starts it from the decided tip once the chain is past it.
                self.spawn_deferred = true;
                self.start_floor = Some(floor);
                publish_tenderlink_held(true);
                return;
            }
            Err(ImageRefused::Image(error)) => {
                tracing::error!("tenderlink signing image limits are invalid: {error:?}");
                self.launch = None;
                return;
            }
        };
        let launch = self.launch.take().expect("checked above");
        self.spawn_deferred = false;
        self.start_floor = None;
        let Some(network) = launch.network else {
            tracing::error!("tenderlink requires the node's shared STP transport; BFT was not started");
            return;
        };
        let mut config = tenderlink::engine::runtime::RuntimeConfig::new(
            initial_height, roster, vote_namespace.0, self.rules.params.active_roster_max_n,
            network.transport, network.seeds,
        );
        config.participation = PARTICIPATION.clone();
        config.max_bft_addresses = launch.max_bft_addresses;
        config.payload_mode = launch.payload_mode;
        config.persistent_payload_repair = network.public_peer_policy;
        config.fair_receive_admission = network.public_peer_policy;
        config.metrics = Some(Arc::clone(&TENDERLINK_METRICS));
        launch.hot_keys.watch().log_evidence_to(launch.evidence_log.clone());
        warn_if_published_hot_key_is_not_derived(&self.read_state, &launch.hot_keys);
        config.next_roster = tenderlink::engine::runtime::NextRoster(Arc::new(|| {
            NEXT_ROSTER.lock().unwrap().as_ref().map_or_else(|| Arc::from([]), |(_, roster)| Arc::clone(roster))
        }));
        let image_path = launch.image_path.clone();
        let size = tenderlink::engine::AtomicBlockStore::block_size(&backend);
        publish_tenderlink_held(false);
        tracing::info!("starting tenderlink at BFT height {initial_height} (durable image {size} bytes, {:?} payloads)", config.payload_mode);
        BFT_CHAIN.write().unwrap().is_activated = true;
        let rules = self.rules.clone();
        let read_state = self.read_state.clone();
        let host = tenderlink::engine::runtime::HostCallbacks {
            propose: tenderlink::ClosureToProposeNewBlock(Arc::new(move || {
                Box::pin(async move {
                    let permit = Arc::clone(&BFT_HOST_REQUESTS).acquire_owned().await.expect("tenderlink host budget is never closed");
                    let (reply, rx) = tokio::sync::oneshot::channel();
                    if !send_request(bounded_request(BftRequest::Propose { reply }, permit)) {
                        return None;
                    }
                    rx.await.ok().flatten().map(|block| {
                        let bytes = block.to_proposal_bytes().expect("a proposal carries the tip's certificate with its signatures");
                        network_trace::finality::feedback(|| format!(
                            "Submit {} {} {} {}",
                            zcash_primitives::bft::tfc_body_id(&bytes), block.height,
                            feedback_hash(block.headers.first().map(|header| Hash(header.prev_block.0))),
                            trace_pointer(&block.previous_block_fat_ptr),
                        ));
                        BlockValue(bytes)
                    })
                })
            })),
            validate: tenderlink::ClosureToValidateProposedBlock(Arc::new(move |block| {
                // Tenderlink calls this on its own validator thread, one body at a time
                // (tenderlink `engine::validator`), so it validates right here: not
                // on the sync thread, not behind the sync queue.
                Box::pin(std::future::ready(validate_proposal_body(&rules, &read_state, &block.0)))
            })),
            votes_for: tenderlink::engine::runtime::VotesFor(Arc::new({
                let (rules, read_state) = (self.rules.clone(), self.read_state.clone());
                let withheld_at = std::sync::Mutex::new(None);
                move |bytes| {
                    !bft_is_dropped()
                        && TFC::from_proposal_bytes(bytes)
                            .is_some_and(|block| rules.votes_for(&read_state, &block, &mut withheld_at.lock().unwrap()))
                }
            })),
            has_candidate: tenderlink::engine::runtime::HasCandidate(Arc::new({
                let (sigma, read_state) = (self.rules.params.bc_confirmation_depth_sigma, self.read_state.clone());
                move |height| has_candidate(&BFT_CHAIN.read().unwrap(), read_state.best_tip().map(|(tip, _)| tip), sigma, height)
            })),
            push_decided: tenderlink::ClosureToPushDecidedBlock(Arc::new(move |block, fat_pointer| {
                Box::pin(async move {
                    let permit = Arc::clone(&BFT_HOST_REQUESTS).acquire_owned().await.expect("tenderlink host budget is never closed");
                    let block = TFC::from_proposal_bytes(&block.0).expect("tenderlink decides only bodies that validation took");
                    let height = BftHeight64::from(block.height);
                    // Subscribe before the hand-off. The existing host admission and
                    // ledger transition remain the sole path for all decisions.
                    let mut tips = DECIDED_TIP.subscribe();
                    if !send_request(bounded_request(BftRequest::Decided { block, fat_pointer }, permit)) {
                        return std::future::pending().await;
                    }
                    loop {
                        let reached = tips.borrow_and_update().as_deref().filter(|tip| tip.height >= height).map(host_tip_of);
                        if let Some(tip) = reached {
                            return tip;
                        }
                        if tips.changed().await.is_err() {
                            return std::future::pending().await;
                        }
                    }
                })
            })),
            update_peers: tenderlink::ClosureToUpdatePeers(Arc::new(move |all_peers| {
                let mut peer_strings = Vec::with_capacity(all_peers.len());
                for peer in &all_peers {
                    peer_strings.push(format!(
                        "{} {} ({})",
                        peer.root_public_bft_key.map_or_else(|| "unknown peer".to_string(), |k| k.to_string()),
                        if peer.connected { "connected" } else { "disconnected" },
                        peer.latest_status_request_height,
                    ));
                }
                *BFT_PEER_STRINGS.lock().unwrap() = peer_strings;
                Box::pin(async {})
            })),
            access: tenderlink::engine::runtime::AccessEngine(Arc::new(publish_engine_status)),
            read_tip: tenderlink::ClosureToReadDecidedTip(Arc::new(host_tip)),
        };
        // The backend can still be writing when the sync thread exits or aborts the task.
        let image_lock = self.image_lock.clone().expect("a launch owns the signing image");
        let task = self.rt.spawn(async move {
            let _image_lock = image_lock;
            if let Err(error) = tenderlink::engine::runtime::run(launch.hot_keys, backend, config, host).await {
                publish_tenderlink_held(true);
                tracing::error!(
                    "tenderlink stopped without further signing: {error}; keep its signing image, {}, with the seed, since it is what keeps the key from signing twice",
                    image_path.display(),
                );
            }
        });
        *TENDERLINK_TASK.lock().unwrap() = Some(task.abort_handle());
        self.task = Some(task);
    }

    fn cancel_task(&mut self) -> Option<tokio::task::JoinHandle<()>> {
        let task = self.task.take()?;
        PARTICIPATION.shutdown();
        TENDERLINK_TASK.lock().unwrap().take();
        task.abort();
        Some(task)
    }

    /// Finish any synchronous work before the writer releases the signing image.
    pub(super) async fn shutdown(&mut self) {
        if let Some(task) = self.cancel_task() {
            if let Err(error) = task.await {
                if !error.is_cancelled() {
                    tracing::error!("Tenderlink task failed during shutdown: {error}");
                }
            }
        }
    }
}

/// How often the log repeats that tenderlink waits for the height in its signing image.
const IMAGE_WAIT_LOG_INTERVAL: std::time::Duration = std::time::Duration::from_secs(600);

/// When the log last said that tenderlink waits for the height in its signing image. `None` while it
/// does not wait.
static IMAGE_WAIT_LOGGED_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Whether to log now that tenderlink waits: when the wait starts, and at each interval after.
fn image_wait_is_due(logged_at: &mut Option<std::time::Instant>, waits: bool, now: std::time::Instant) -> bool {
    if !waits {
        *logged_at = None;
        return false;
    }
    let due = logged_at.is_none_or(|at| now.saturating_duration_since(at) >= IMAGE_WAIT_LOG_INTERVAL);
    if due {
        *logged_at = Some(now);
    }
    due
}

/// Logs that this finalizer signs nothing because its image is of a height its chain has not reached.
/// That passes by itself when the chain was lost or is still syncing. When the seed was used on an
/// earlier chain it may last for months, and nothing else shows it. The image names no chain, so the
/// node cannot tell the two apart.
fn log_image_wait(snapshot: &tenderlink::engine::runtime::Snapshot<'_>) {
    let next = if snapshot.catching_up { next_height() } else { snapshot.height };
    let waits = snapshot.height > next;
    if image_wait_is_due(&mut IMAGE_WAIT_LOGGED_AT.lock().unwrap(), waits, std::time::Instant::now()) {
        tracing::warn!(
            name: "bft.signing_image_ahead", image_height = snapshot.height.0, next_height = next.0,
            "this finalizer does not vote: its signing image is of BFT height {}, and this chain is at {next}. \
            If the node lost its chain or is still syncing, it votes again once the chain gets there. \
            If its seed was used on an earlier chain, that can take very long: see FINALIZER_RECOVERY.md",
            snapshot.height,
        );
    }
}

/// Publish tenderlink's live view through the existing monitoring structure.
/// No historical round bank or new chain-facing structure is introduced.
fn publish_engine_status(snapshot: &tenderlink::engine::runtime::Snapshot<'_>, addresses: &BftAddressMap) {
    use tenderlink::engine::{Status, Step};
    log_image_wait(snapshot);
    if let Some(config) = snapshot.engine_config {
        network_trace::roster::live(snapshot.height.0, snapshot.round, config.hash(), || {
            traced_sequence(config.members().iter().map(|m| (PubKeyID(m.identity), m.weight)), false)
        });
    }
    let now_utc = chrono::Utc::now().timestamp();
    let active = &snapshot.roster[..snapshot.roster.len().min(snapshot.active_roster_max_n)];
    let finalizer_statuses = active.iter().enumerate().map(|(index, member)| {
        let mut status = FinalizerRecencyStatus::default();
        for (kind, row) in [snapshot.prevotes, snapshot.precommits].iter().enumerate() {
            if let Some(Some(vote)) = row.get(index) {
                status.no_yes_votes_in_my_height[kind][usize::from(vote.content.id.is_some())] = 1;
                status.highest_round_vote = u32::try_from(vote.content.round).unwrap_or(u32::MAX);
            }
        }
        status.last_direct_connection_utc = if member.pub_key == snapshot.public_key {
            Some(now_utc)
        } else {
            addresses.last_packet_utcs.get(&member.pub_key).copied()
        };
        (member.pub_key, status)
    }).collect();
    if let Some(pending) = &snapshot.pending {
        let pending_height = pending.height;
        // This is retained, fully verified decision evidence, not an untrusted
        // status or an incomplete certificate. Reuse the existing missing-block path.
        if let (Status::Invalid, TMStatusReason::NeedsBlock { hash }) = (pending.validity, &pending.reason) {
            promote_requested_block(Hash(hash.0));
        }
        let stored = {
            let chain = BFT_CHAIN.read().unwrap();
            decided_block(&chain, pending_height.index())
                .map(|block| block.blake3_hash())
        };
        if let Some(stored) = stored.filter(|stored| stored.0 != pending.id) {
            if let Ok(round) = u32::try_from(pending.round) {
                let signatures: Option<Vec<_>> = pending.certificate.votes.iter().map(|vote| {
                    let signature = zcash_primitives::bft::scheme::TaggedSignature::from_bytes(vote.signature.as_bytes())?;
                    Some((vote.content.signer as usize, signature))
                }).collect();
                if let Some(signatures) = signatures.and_then(Certificate::from_signers) {
                    let certificate = FatPointerToTFC::from_parts(
                        TFCHash(pending.id), pending_height, round, signatures,
                    );
                    let voting = VotingRoster {
                        roster: active.to_vec(), vote_namespace: VoteNamespace(snapshot.namespace),
                    };
                    if certificate_is_valid(&certificate, pending_height, &voting) {
                        report_conflicting_quorum(pending_height, stored, &certificate, voting.signer_identities(&certificate.certificate), "tenderlink holds a decision quorum for");
                    }
                }
            }
        }
    }
    RECENCY_STATUS.send_replace(TFLRecencyStatus {
        now_utc, my_height: snapshot.height,
        my_round: u32::try_from(snapshot.round).unwrap_or(u32::MAX),
        my_step: match snapshot.step {
            Step::PreRound | Step::Propose => 0,
            Step::Prevote => 1,
            Step::Precommit | Step::Decided => 2,
        },
        my_locked_round: snapshot.locked_round.and_then(|r| i64::try_from(r).ok()).unwrap_or(-1),
        my_valid_round: snapshot.valid_round.and_then(|r| i64::try_from(r).ok()).unwrap_or(-1),
        finalizer_statuses,
        parked_decision_height: *PARKED_DECISION_HEIGHT.lock().unwrap(),
        bft_restores: BFT_RESTORES.load(std::sync::atomic::Ordering::Relaxed),
        tenderlink_held: snapshot.catching_up,
        // The lock on the reports is held to the end of this statement, and the count is raised only
        // under it, so the count must be read after the reports.
        conflicts: CONFLICTING_QUORUMS_REPORTED.lock().unwrap().iter().map(|(conflict, _)| conflict.clone()).collect(),
        conflicting_quorums: CONFLICTING_QUORUMS_SEEN.load(std::sync::atomic::Ordering::Relaxed),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seconds at which the log says that tenderlink waits for its image's height, when it waits
    /// from second 0 to `until`, runs for a second, and waits again to second 2000.
    fn image_wait_logs(until: u64) -> Vec<u64> {
        let start = std::time::Instant::now();
        let mut logged_at = None;
        (0..2000)
            .filter(|&second| {
                let now = start + std::time::Duration::from_secs(second);
                image_wait_is_due(&mut logged_at, second != until, now)
            })
            .collect()
    }

    #[test]
    fn a_wait_for_the_signing_images_height_is_logged_at_its_start_and_every_ten_minutes() {
        assert_eq!(image_wait_logs(700), [0, 600, 701, 1301, 1901]);
    }

    /// As `a_wait_for_the_signing_images_height_is_logged_at_its_start_and_every_ten_minutes`, when
    /// tenderlink runs from the start, and waits later.
    #[test]
    fn a_wait_for_the_signing_images_height_is_logged_at_its_start_and_every_ten_minutes_control() {
        assert_eq!(image_wait_logs(0), [1, 601, 1201, 1801]);
    }

    /// The hot key the test node signs with.
    fn test_signing_key() -> zcash_primitives::bft::scheme::SecretKey {
        test_hot_key(19)
    }

    /// A hot key derived from `seed`'s byte repeated, as a test finalizer's only key.
    fn test_hot_key(seed: u8) -> zcash_primitives::bft::scheme::SecretKey {
        zcash_primitives::bft::scheme::SecretKey::derive(zcash_primitives::bft::hot_key::NODE_HOT_KEY_SCHEME, &[seed; 32], 0)
            .expect("a hot key derives from any seed")
    }

    mod replay;
    mod tail_pow;

    fn test_bft_launch() -> BftLaunch {
        // Each launch has a directory of its own, kept to the end of the test process, since a
        // runner holds its signing image locked.
        let seed_dir = tempfile::tempdir().unwrap();
        let image_path = seed_dir.path().join(super::super::signing_image::IMAGE_FILE_NAME);
        std::mem::forget(seed_dir);
        BftLaunch {
            max_bft_addresses: 0,
            payload_mode: Default::default(),
            hot_keys: tenderlink::engine::HotKeys::single(test_signing_key()),
            public_address: "127.0.0.1:0".to_owned(),
            network: None,
            image_path,
            evidence_log: None,
        }
    }

    #[test]
    fn exported_certificates_pass_the_host_rules() {
        use ed25519_zebra::{SigningKey, VerificationKeyBytes};
        use tenderlink::engine::{self, CertKind, Group, Header, Member, Proposal, ProposalContent,
            Timeouts, Vote, VoteContent, VoteKind, Votes};
        let keys = [SigningKey::from([1; 32]), SigningKey::from([2; 32])];
        let members: Vec<_> = keys.iter().zip([7, 5]).map(|(key, weight)| {
            Member::single_ed25519(VerificationKeyBytes::from(key).into(), weight)
        }).collect();
        let roster: Vec<_> = members.iter().scan(0, |cumulative, member| {
            *cumulative += member.weight;
            Some(SortedRosterMember { hot_key: member.hot_key.clone(), key_version: 0, pub_key: PubKeyID(member.identity), stake: member.weight,
                cumulative_stake: *cumulative })
        }).collect();
        let block = test_block(0);
        let body = block.to_proposal_bytes().unwrap();
        let height = BftHeight64::from(block.height);
        for namespace in [[0; 32], [31; 32]] {
            let config = engine::Config::crosslink(namespace, members.clone(), tenderlink::PROPOSAL_MAX_SIZE,
                500, Timeouts { propose: 30, prevote: 10, precommit: 20,
                    inc_propose: 3, inc_prevote: 1, inc_precommit: 2 }).unwrap();
            let id = config.body_id(&body);
            assert_eq!(id, block.blake3_hash().0);
            let proposer = config.proposer(height, 0);
            let header = Header::try_sign(&config, &keys[proposer], ProposalContent {
                height, round: 0, valid_round: None, id, signer: proposer as u32,
            }).unwrap();
            let votes: Vec<_> = keys.iter().enumerate().map(|(i, key)| Vote::try_sign(&config, key,
                VoteContent { height, round: 0, kind: VoteKind::Precommit, id: Some(id), signer: i as u32 })
                .unwrap()).collect();
            let proposal = Proposal { header: &header, body: &body };
            let certificate = Group { kind: CertKind::Decision { round: 0, id }, votes: Votes::Dense(&votes) };
            let pointer = engine::chain::decision_fat_pointer(&config, 12, height, proposal, certificate).unwrap();
            let mut voting = VotingRoster { roster: roster.clone(), vote_namespace: VoteNamespace(namespace) };
            assert!(certificate_is_valid(&pointer, height, &voting));
            assert_eq!(pointer.certificate.signer_bitmap(), &[0b11, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            assert_eq!(pointer.certificate.signatures()[0].as_bytes(), votes[0].signature.as_bytes());
            assert_eq!(pointer.certificate.signatures()[1].as_bytes(), votes[1].signature.as_bytes());
            // The same bits with the signatures swapped name each signature's signer wrongly.
            let mut swapped = pointer.clone();
            let reversed: Vec<_> = pointer.certificate.signatures().iter().rev().cloned().collect();
            swapped.certificate = Certificate::from_parts(*pointer.certificate.signer_bitmap(), reversed).unwrap();
            assert!(!certificate_is_valid(&swapped, height, &voting));
            // Seven of twelve is more than half and less than two thirds.
            let mut short = pointer.clone();
            short.certificate = Certificate::from_signers([(0, pointer.certificate.signatures()[0].clone())]).unwrap();
            assert!(!certificate_is_valid(&short, height, &voting));
            let weak = Group { kind: certificate.kind, votes: Votes::Dense(&votes[..1]) };
            assert!(engine::chain::decision_fat_pointer(&config, 12, height, proposal, weak).is_err());
            voting.vote_namespace.0[0] ^= 1;
            assert!(!certificate_is_valid(&pointer, height, &voting));
        }
    }

    #[test]
    fn bft_host_requests_keep_capacity_after_response_cancellation() {
        let budget = Arc::new(tokio::sync::Semaphore::new(BFT_HOST_REQUEST_LIMIT));
        let (tx, rx) = std::sync::mpsc::channel();
        // Cancellation before enqueue releases the owned request and permit.
        let permit = budget.clone().try_acquire_owned().unwrap();
        let (reply, response) = tokio::sync::oneshot::channel();
        drop(bounded_request(BftRequest::Propose { reply }, permit));
        drop(response);
        assert_eq!(budget.available_permits(), BFT_HOST_REQUEST_LIMIT);
        // A busy sync thread retains bodies even after every runtime waiter is
        // cancelled. Their four permits must remain charged to the queued work.
        for _ in 0..BFT_HOST_REQUEST_LIMIT {
            let permit = budget.clone().try_acquire_owned().unwrap();
            let (reply, response) = tokio::sync::oneshot::channel();
            let request = bounded_request(BftRequest::Validate { block: test_block(0), reply }, permit);
            assert!(tx.send(request).is_ok());
            drop(response);
        }
        for _ in 0..1000 { assert!(budget.clone().try_acquire_owned().is_err()); }
        let BftRequest::Bounded { request, permit } = rx.recv().unwrap() else { panic!("bounded request"); };
        assert_eq!(budget.available_permits(), 0);
        drop(request); // the handler consumes the body before releasing its permit
        assert_eq!(budget.available_permits(), 0);
        drop(permit);
        assert_eq!(budget.available_permits(), 1);
        let remaining: Vec<_> = rx.try_iter().collect();
        assert_eq!(remaining.len(), BFT_HOST_REQUEST_LIMIT - 1);
        drop(remaining);
        assert_eq!(budget.available_permits(), BFT_HOST_REQUEST_LIMIT);
        // Failed enqueue owns the request until the error itself is dropped.
        drop(rx);
        let permit = budget.clone().try_acquire_owned().unwrap();
        let (reply, _response) = tokio::sync::oneshot::channel();
        let failed = tx.send(bounded_request(BftRequest::Propose { reply }, permit));
        assert!(failed.is_err());
        assert_eq!(budget.available_permits(), BFT_HOST_REQUEST_LIMIT - 1);
        drop(failed);
        assert_eq!(budget.available_permits(), BFT_HOST_REQUEST_LIMIT);
    }

    fn bft_test_state() -> crate::service::finalized_state::FinalizedState {
        crate::service::finalized_state::FinalizedState::new(
            &crate::Config::ephemeral(),
            &Network::Mainnet,
        ).expect("an ephemeral database opens")
    }

    /// The hot key of each identity in `stakes`, at version 0, as a snapshot names it: a test hot
    /// key's (`test_hot_key`, the signing key's among them) for its identity (`identity_of_key`),
    /// which signs these tests' votes, and for any other identity a hot key derived from the
    /// identity's own bytes, which no test signs with. Each key is derived once and kept.
    fn published_hot_keys(stakes: &[(PubKeyID, u64)]) -> Vec<(PubKeyID, zcash_primitives::bft::hot_key::PublishedHotKey)> {
        use zcash_primitives::bft::scheme::{PublicKey, SecretKey};
        static KEYS: std::sync::Mutex<std::collections::BTreeMap<[u8; 32], PublicKey>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
        let mut keys = KEYS.lock().unwrap();
        if keys.is_empty() {
            keys.extend((1..=32).map(test_hot_key).map(|signer| (identity_of_key(&signer).0, signer.public_key())));
        }
        stakes
            .iter()
            .map(|&(identity, _)| {
                let hot_key = keys
                    .entry(identity.0)
                    .or_insert_with(|| {
                        SecretKey::derive(zcash_primitives::bft::hot_key::NODE_HOT_KEY_SCHEME, &identity.0, 0)
                            .expect("a hot key derives from any seed")
                            .public_key()
                    })
                    .clone();
                (identity, zcash_primitives::bft::hot_key::PublishedHotKey { key_version: 0, hot_key })
            })
            .collect()
    }

    /// [`published_hot_keys`] as a snapshot row holds them, every key kept.
    fn kept_hot_keys(stakes: &[(PubKeyID, u64)]) -> Vec<(PubKeyID, crate::service::finalized_state::disk_format::SnapshotHotKey)> {
        published_hot_keys(stakes)
            .into_iter()
            .map(|(identity, published)| (identity, crate::service::finalized_state::disk_format::SnapshotHotKey::Kept(published)))
            .collect()
    }

    #[test]
    fn pending_decision_warning_survives_reopen_until_decision_is_stored() {
        let _init = zebra_test::init();
        let temp = tempfile::tempdir().unwrap();
        let config = crate::Config { cache_dir: temp.path().to_owned(), ..crate::Config::default() };
        let block = with_parent_certificate(TFC { height: BftHeight(7), ..test_block(0) });
        let id = block.blake3_hash();
        let open = || crate::service::finalized_state::FinalizedState::new(
            &config,
            &Network::Mainnet,
        ).unwrap();
        {
            let db = open().db;
            assert_eq!(db.crosslink_bft_dropped(), None);
            let pointer = FatPointerToTFC::from_parts(id, BftHeight64(7), 0, Certificate::EMPTY);
            db.write_bft_pending(&block, &pointer).unwrap();
            assert_eq!(db.bft_pending(), Some((BftHeight(7), id)));
        }
        {
            let db = open().db;
            assert_eq!(db.bft_pending(), Some((BftHeight(7), id)));
            assert_eq!(db.crosslink_bft_dropped(), None);
            let parked = db.bft_pending_decision().unwrap();
            assert_eq!(parked.block, block);
            assert_eq!(parked.fat_pointer.points_at_block_hash(), id);
            let other = with_parent_certificate(TFC { height: BftHeight(7), ..test_block(1) });
            let other_pointer = FatPointerToTFC::from_parts(other.blake3_hash(), BftHeight64(7), 0, Certificate::EMPTY);
            db.write_bft_decision(BftHeight(7), &other, &other_pointer).unwrap();
            assert_eq!(db.bft_pending(), Some((BftHeight(7), id)), "another TFC cannot clear the warning");
            let pointer = FatPointerToTFC::from_parts(block.blake3_hash(), BftHeight64(7), 0, Certificate::EMPTY);
            db.write_bft_decision(BftHeight(7), &block, &pointer).unwrap();
            assert_eq!(db.bft_pending(), None);
        }
        let db = open().db;
        assert_eq!(db.bft_pending(), None);
        assert!(db.bft_decision(BftHeight(7)).is_some());
    }

    #[test]
    fn host_pending_recovery_pauses_until_the_exact_decision_is_stored() {
        isolated_host_test("host_pending_recovery_pauses_until_the_exact_decision_is_stored", || {
            let _init = zebra_test::init();
            let mut fixture = HostFixture::new(2);
            fixture.aggregate(0, Some(host_stakes(10)));
            let decision = fixture.decision(0, 0);
            let id = decision.0.blake3_hash();
            fixture.writer.finalized_state.db.write_bft_pending(&decision.0, &decision.1).unwrap();
            fixture.runner = BftRunner::new(None, &crate::Config::default(), &fixture.read,
                &mut fixture.writer, fixture.runtime.handle().clone());
            assert!(bft_is_suspended());
            assert!(!bft_is_dropped());
            let mut other = decision.clone();
            other.0.do_not_include_until_bc_height = BlockHeight64(1);
            assert!(matches!(fixture.store(Source::Tenderlink, &other), Err(Refusal { kind: RefusalKind::NotYet, .. })));
            assert!(bft_is_suspended());
            assert_eq!(fixture.writer.finalized_state.db.bft_pending(), Some((BftHeight(0), id)));
            // Restart with a configured engine. It must reconstruct the pending
            // input before it starts the engine, even on a supplied network.
            fixture.runner = BftRunner::new(Some(test_bft_launch()), &crate::Config::default(),
                &fixture.read, &mut fixture.writer, fixture.runtime.handle().clone());
            assert!(fixture.runner.parked_decision.is_some());
            assert!(!has_tenderlink_task());
            // After a transient failure there is no running engine to re-offer this
            // decision. Retain it for the next tick without advancing either tip.
            fail_decision_writes(1);
            fixture.runner.tick(&fixture.read, &mut fixture.writer);
            assert!(bft_is_suspended());
            assert_eq!(decided_len(), 0);
            assert_eq!(fixture.writer.finalized_state.db.bft_pending(), Some((BftHeight(0), id)));
            assert!(fixture.runner.parked_decision.is_some());
            fixture.runner.tick(&fixture.read, &mut fixture.writer);
            assert_eq!(decided_len(), 1);
            assert!(fixture.runner.parked_decision.is_none());
            assert!(!bft_is_suspended());
            assert_eq!(fixture.writer.finalized_state.db.bft_pending(), None);
            assert!(fixture.writer.finalized_state.db.bft_decision(BftHeight(0)).is_some());
        });
    }

    /// Isolated lookup rows only: no network, votes, or full decision history is exercised.
    fn snapshot_test_writer(height: Option<Height>, stakes: Option<Vec<(PubKeyID, u64)>>) -> WriteBlockWorkerTask {
        use crate::service::{chain_tip::ChainTipSender, finalized_state::TypedColumnFamily, non_finalized_state::NonFinalizedState};


        let state = bft_test_state();
        if let Some(height) = height {
            TypedColumnFamily::<Hash, Height>::new(state.db.db(), "height_by_hash").unwrap()
                .new_batch_for_writing().zs_insert(&hash(1), &height).write_batch().unwrap();
        }
        if let Some(stakes) = stakes {
            state.db.aggregated_stakes_by_hash_cf().new_batch_for_writing()
                .zs_insert(&hash(1), &AggregatedStakes(stakes.clone(), kept_hot_keys(&stakes))).write_batch().unwrap();
        }
        let non_finalized = NonFinalizedState::new(&Network::Mainnet, Default::default());
        let (sender, _) = tokio::sync::watch::channel(non_finalized.clone());
        let (chain_tip, _, _) = ChainTipSender::new(None, &Network::Mainnet);
        WriteBlockWorkerTask::new(state, non_finalized, chain_tip, sender, None, None)
    }

    /// The authoritative application boundary: resolve before mutating any part of the chain.
    fn apply_snapshot_fixture(chain: &mut BftChain, writer: &WriteBlockWorkerTask) -> Result<Arc<DecidedTip>, Refusal> {
        let snapshot = snapshot_roster(writer, hash(1))?;
        let mut block = test_block(0);
        block.height = BftHeight(u32::try_from(chain.blocks.len()).unwrap());
        block.previous_block_fat_ptr = chain.fat_pointer_to_tip();
        let block_hash = block.blake3_hash();
        let pointer = FatPointerToTFC::from_parts(block_hash, BftHeight64::from(block.height), 0, Certificate::EMPTY);
        let voted = next_voting(chain, &Network::Mainnet, &[]);
        Ok(apply_decision(chain, &Network::Mainnet, &[], block, block_hash, pointer, voted,
            Some(snapshot.stakes), Some(snapshot.final_snapshot.0)))
    }

    #[test]
    fn dropped_snapshot_height_requires_an_exact_hash() {
        let _init_guard = zebra_test::init();
        let writer = snapshot_test_writer(Some(Height(10)), None);
        let dropped = (Height(13), hash(2));
        assert_eq!(dropped_snapshot_height(&writer, hash(1), dropped), Some(Height(10)));
        assert_eq!(dropped_snapshot_height(&writer, hash(2), dropped), Some(Height(13)));
        assert_eq!(dropped_snapshot_height(&writer, hash(3), dropped), None);
    }

    /// The salt state file these tests' cold keys sign with.
    fn test_cold_salt() -> std::path::PathBuf {
        std::env::temp_dir().join("zebra-state-test-blincs.salt")
    }

    /// A node's keys certify its hot keys: the identity is the chain's identity
    /// of a BLINCS cold key and intent secret derived from the same secret. Each certificate passes
    /// the checks consensus makes, speaks for that identity and names the key tenderlink signs with for a
    /// roster entry of that version; it becomes the newest only once published, not when signed.
    /// The node's own cold key signs only requests the node prepares: a well-formed request for
    /// the node's identity naming a hot key it does not hold is refused, though a custody holding
    /// the cold seed, asked by its owner, would sign it.
    #[test]
    fn node_cold_key_signs_only_requests_for_its_own_hot_keys() {
        use zcash_primitives::bft::{
            cold_sign::{ColdSignKind, ColdSignRequest, ColdSigner},
            hot_key::NODE_HOT_KEY_SCHEME,
            scheme::SecretKey,
        };
        const SECRET: [u8; 32] = [0x35; 32];
        const CHAIN: [u8; 32] = [0x36; 32];
        let keys = NodeFinalizerKeys::from_secret(&SECRET, CHAIN, test_cold_salt());
        let own = keys.prepare_hot_key_certificate(4).unwrap();
        assert!(keys.sign_own_cold_request(&own).is_ok());

        let ColdSignKind::HotKeyCertificate(mut foreign) = own.kind.clone();
        foreign.hot_key = SecretKey::derive(NODE_HOT_KEY_SCHEME, &[0x37; 32], 4).unwrap().public_key();
        let foreign = ColdSignRequest::hot_key_certificate(foreign);
        assert_eq!(foreign.check(), Ok(()));
        let refused = keys.sign_own_cold_request(&foreign).unwrap_err();
        assert!(refused.contains("signs only a request the node prepares"), "{refused}");
        assert!(keys.cold_signer.sign_request(&foreign).is_ok(), "the custody itself checks only the key and identity");
    }

    /// A node prepares a certificate only for a version above the one its decided chain carries,
    /// at most `HOT_KEY_VERSION_STEP_MAX` above (from 0 while it carries none), whoever asks.
    #[test]
    fn node_prepares_only_versions_just_above_the_one_in_force() {
        const SECRET: [u8; 32] = [0x38; 32];
        const CHAIN: [u8; 32] = [0x39; 32];
        let keys = NodeFinalizerKeys::from_secret(&SECRET, CHAIN, test_cold_salt());
        let prepares = |version: u64| keys.prepare_hot_key_certificate(version).is_ok();
        assert!(prepares(0) && prepares(HOT_KEY_VERSION_STEP_MAX));
        assert!(!prepares(HOT_KEY_VERSION_STEP_MAX + 1) && !prepares(u64::MAX));

        let three = keys.hot_keys.public_key(3).unwrap();
        keys.hot_keys.follow_published(Some((3, &three)));
        assert!(!prepares(0) && !prepares(3), "at or below the version in force");
        assert!(prepares(4) && prepares(3 + HOT_KEY_VERSION_STEP_MAX));
        assert!(!prepares(4 + HOT_KEY_VERSION_STEP_MAX) && !prepares(u64::MAX));
        let refused = keys.prepare_hot_key_certificate(3).unwrap_err();
        assert!(refused.contains("version 3 is in force"), "{refused}");
    }

    #[test]
    fn node_keys_certify_hot_keys() {
        use zcash_primitives::bft::{hot_key, identity};
        const SECRET: [u8; 32] = [0x31; 32];
        const CHAIN: [u8; 32] = [0x32; 32];
        let scheme = hot_key::NODE_HOT_KEY_SCHEME;
        {
            let keys = NodeFinalizerKeys::from_secret(&SECRET, CHAIN, test_cold_salt());
            let derived = identity::ColdIdentity::derive(&hot_key::node_cold_seed(&SECRET), &CHAIN, &keys.cold_signer.key().public_key());
            assert_eq!((keys.cold_identity, keys.identity()), (derived, PubKeyID(derived.identity)), "{scheme:?}");
            // A kept counter gives the same keys; a wrong one is ground again.
            for counter in [derived.intent_counter, derived.intent_counter + 1] {
                let kept = NodeFinalizerKeys::from_secret_counted(&SECRET, CHAIN, test_cold_salt(), Some(counter));
                assert_eq!(kept.cold_identity, derived, "{scheme:?}, counter {counter}");
            }
            for version in [0, 1] {
                let certificate = keys.certify(version).unwrap();
                assert_eq!(certificate.identity(), keys.identity().0);
                assert_eq!(certificate.check(&CHAIN), Ok(()), "{scheme:?} version {version}");
                assert_eq!(certificate.hot_key.scheme(), scheme);
                // Signing the certificate leaves the newest where it was; the certificate carried
                // by the decided chain moves it.
                keys.hot_keys.follow_published(None);
                assert_eq!(keys.hot_keys.newest(), 0, "{scheme:?}: newest before the certificate is mined");
                keys.hot_keys.follow_published(Some((version, &certificate.hot_key)));
                assert_eq!(keys.hot_keys.newest(), version, "{scheme:?}: newest once it is");
                let member = tenderlink::engine::Member {
                    identity: certificate.identity(),
                    hot_key: certificate.hot_key.clone(),
                    key_version: version,
                    weight: 1,
                };
                assert!(keys.hot_keys.signs_as(&member), "{scheme:?} version {version}");
            }
        }
        // The identity is the cold key's, never one named after a hot key.
        let keys = NodeFinalizerKeys::from_secret(&SECRET, CHAIN, test_cold_salt());
        assert!(!keys.hot_keys.signs_as(&tenderlink::engine::Member::single(keys.hot_keys.public_key(0).unwrap(), 1)));
        // Another chain, another identity.
        let other = NodeFinalizerKeys::from_secret(&SECRET, [0x33; 32], test_cold_salt());
        assert_ne!(other.identity(), keys.identity());
    }

    #[test]
    fn snapshot_roster_refuses_missing_aggregate_without_changing_chain() {
        let _init_guard = zebra_test::init();
        let writer = snapshot_test_writer(Some(Height(10)), None);
        assert_eq!(snapshot_height(&writer, hash(1)), Some(Height(10)));
        let mut chain = BftChain::new();
        chain.roster = vec![RosterMember { pub_key: PubKeyID([9; 32]), voting_power: 10, ..Default::default() }];
        let refusal = apply_snapshot_fixture(&mut chain, &writer).err().expect("an absent aggregate is unavailable, not empty");
        assert!(matches!(refusal.kind, RefusalKind::NotYet));
        assert!(refusal.why.contains("no available stake aggregate"));
        assert!(chain.blocks.is_empty() && chain.voting_rosters.is_empty() && chain.hash_to_height.is_empty());
        assert!(chain.tip.is_none());
        assert_eq!((chain.roster[0].pub_key, chain.roster[0].voting_power), (PubKeyID([9; 32]), 10));
    }

    #[test]
    fn snapshot_roster_refuses_aggregate_without_exact_height() {
        let _init_guard = zebra_test::init();
        let writer = snapshot_test_writer(None, Some(Vec::new()));
        assert!(writer.finalized_state.db.aggregated_stakes(&hash(1)).unwrap().is_empty());
        let refusal = snapshot_roster(&writer, hash(1)).err().expect("an aggregate alone is not a held snapshot");
        assert!(matches!(refusal.kind, RefusalKind::NotYet));
        assert!(refusal.why.contains("not held by the writer"));
    }

    #[test]
    fn snapshot_roster_accepts_known_empty_and_carries_ghost_roster() {
        let _init_guard = zebra_test::init();
        let writer = snapshot_test_writer(Some(Height(10)), Some(Vec::new()));
        let mut chain = BftChain::new();
        chain.roster = vec![RosterMember { pub_key: PubKeyID([9; 32]), voting_power: 10, hot_key: published_hot_keys(&[(PubKeyID([9; 32]), 10)]).pop().map(|(_, key)| key), ..Default::default() }];
        let tip = apply_snapshot_fixture(&mut chain, &writer).unwrap_or_else(|refusal| panic!("{}", refusal.why));
        assert_eq!(chain.blocks.len(), 1);
        assert_eq!(tip.final_snapshot, BftFinalSnapshot { hash: hash(1), height: Some(Height(10)) });
        assert_eq!((chain.roster[0].pub_key, chain.roster[0].voting_power), (PubKeyID([9; 32]), 10));
        assert_eq!(tip.next_roster.len(), 1);
        assert_eq!((tip.next_roster[0].pub_key.0, tip.next_roster[0].stake), ([9; 32], 10));
        assert!(Arc::ptr_eq(chain.tip.as_ref().unwrap(), &tip));
    }

    // The live host uses process-global state. Each boundary test runs in its own test
    // process, so it neither needs to weaken production ownership nor races other tests.
    fn isolated_host_test(name: &str, test: impl FnOnce()) {
        if std::env::var("ZEBRA_BFT_HOST_TEST").as_deref() == Ok(name) {
            test();
            return;
        }
        // Also own the config's unused temporary path reservations and crash residues.
        let directory = tempfile::Builder::new().prefix("zebra-host-boundary-").tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("new_network::bft::tests::{name}"), "--nocapture", "--test-threads=1"])
            .env("ZEBRA_BFT_HOST_TEST", name)
            // The current-thread Tokio host runs on the libtest worker. Give
            // this isolated process the same 16 MiB stack as the node.
            .env("RUST_MIN_STACK", "16777216")
            .env("TMPDIR", directory.path())
            .output().expect("isolated host test starts");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && stdout.contains("1 passed; 0 failed;"),
            "isolated host test did not execute and pass exactly once:\n{}\n{}",
            stdout, String::from_utf8_lossy(&output.stderr));
    }

    struct HostFixture {
        runner: BftRunner,
        writer: WriteBlockWorkerTask,
        read: ReadState,
        latest_tip: crate::service::chain_tip::LatestChainTip,
        runtime: tokio::runtime::Runtime,
    }

    impl HostFixture {
        fn new(finalized_height: u32) -> Self {
            Self::with_bootstrap(finalized_height, BftBootstrap::Supplied)
        }

        fn with_bootstrap(finalized_height: u32, bootstrap: BftBootstrap) -> Self {
            use crate::service::{chain_tip::ChainTipSender, non_finalized_state::NonFinalizedState};
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            let config = crate::Config::ephemeral();
            let network = host_network(bootstrap);
            let state = crate::service::finalized_state::FinalizedState::new(&config, &network).unwrap();
            let non_finalized = NonFinalizedState::new(&network, Default::default());
            let (sender, receiver) = tokio::sync::watch::channel(non_finalized.clone());
            let read = ReadState::new(&state, None, crate::service::watch_receiver::WatchReceiver::new(receiver));
            let (chain_tip, latest_tip, _) = ChainTipSender::new(None, &network);
            let mut writer = WriteBlockWorkerTask::new(state, non_finalized, chain_tip, sender, None, None);
            for height in 0..=finalized_height {
                writer.commit_checkpoint_verified(host_pow_block(height).into()).unwrap();
            }
            let runner = BftRunner::new(None, &config, &read, &mut writer, runtime.handle().clone());
            Self { runner, writer, read, latest_tip, runtime }
        }

        fn aggregate(&self, height: u32, stakes: Option<Vec<(PubKeyID, u64)>>) {

            let hash = host_pow_block(height).hash();
            let cf = self.writer.finalized_state.db.aggregated_stakes_by_hash_cf();
            match stakes {
                Some(stakes) => cf.new_batch_for_writing().zs_insert(&hash, &AggregatedStakes(stakes.clone(), kept_hot_keys(&stakes))).write_batch(),
                None => cf.new_batch_for_writing().zs_delete(&hash).write_batch(),
            }.unwrap();
        }

        fn block(&self, height: u32, snapshot: u32) -> TFC {
            let sigma = u32::try_from(self.runner.rules.params.bc_confirmation_depth_sigma).unwrap();
            let chain = BFT_CHAIN.read().unwrap();
            let parent = chain.fat_pointer_to_tip();
            let history = chain.next_history(&parent).unwrap();
            let mut block = TFC::new(&self.runner.rules.params, TFC_VERSION, BftHeight(height), parent,
                (snapshot + 1..=snapshot + sigma).map(|h| bc_hdr_to_lrz(&host_pow_block(h).header)).collect(),
                Vec::new(), BlockHeight64(0)).unwrap();
            block.set_parent_history(&history);
            block
        }

        fn decision(&self, height: u32, snapshot: u32) -> (TFC, FatPointerToTFC) {
            self.certify_block(self.block(height, snapshot))
        }

        fn certify_block(&self, block: TFC) -> (TFC, FatPointerToTFC) {
            let height = block.height.0;
            let mut pointer = FatPointerToTFC::from_parts(block.blake3_hash(), BftHeight64(u64::from(height)), 0, Certificate::EMPTY);
            if height > 0 {
                let voting = self.runner.rules.next_voting_roster(&BFT_CHAIN.read().unwrap());
                let key = test_signing_key();
                pointer = certificate(pointer.vote_for_block_without_finalizer_public_key, std::slice::from_ref(&key), &[0], &voting.vote_namespace);
                assert!(certificate_is_valid(&pointer, BftHeight64(u64::from(height)), &voting));
            }
            (block, pointer)
        }

        fn store(&mut self, source: Source, decision: &(TFC, FatPointerToTFC)) -> Result<Stored, Refusal> {
            self.runner.store_decision(source, &decision.0, &decision.1, None, &self.read, &mut self.writer)
        }

        fn genesis(&mut self) {
            self.aggregate(0, Some(host_stakes(10)));
            let genesis = self.decision(0, 0);
            assert!(matches!(self.store(Source::Tenderlink, &genesis), Ok(Stored::Decided)));
        }
    }

    #[test]
    fn scheduled_activation_respects_the_decided_parent_bound() {
        const NAME: &str = "scheduled_activation_respects_the_decided_parent_bound";
        isolated_host_test(NAME, || {
            let _init = zebra_test::init();
            let mut fixture = HostFixture::new(2);
            let rule = |height, activation| SlashForkConfig {
                bft_certificate_height: BftHeight64(height),
                pow_activation_height: BlockHeight64(activation),
                terminated_finalizers: vec![PubKeyID([0x51; 32])],
            };
            let parent_rule = rule(0, 300);
            let schedule = |rules| Arc::new(zebra_chain::parameters::SlashForkSchedule::new(rules));
            fixture.runner.rules.slashforks = schedule(vec![parent_rule.clone(), rule(1, 450)]);
            fixture.aggregate(0, Some(host_stakes(10)));
            let mut parent = fixture.block(0, 0);
            parent.do_not_include_until_bc_height = parent_rule.pow_activation_height;
            parent.slashforks = vec![parent_rule.clone()];
            assert_eq!(fixture.runner.rules.validate(&BFT_CHAIN.read().unwrap(), &fixture.read, &parent),
                       (TMStatus::Pass, TMStatusReason::None));
            let parent_hash = parent.blake3_hash();
            let certificate = FatPointerToTFC::from_parts(parent_hash, BftHeight64(0), 0, Certificate::EMPTY);
            assert!(matches!(fixture.store(Source::Tenderlink, &(parent, certificate)), Ok(Stored::Decided)));

            for activation in [150, 300, 450] {
                let child_rule = rule(1, activation);
                // The fixed schedule is consistent with the decided parent in the rising
                // case. A lower or equal new activation cannot follow a prior rule in
                // one canonical schedule. Supply the same previously admitted parent
                // under a different child schedule to exercise these guard boundaries.
                let rules = if activation > 300 {
                    vec![parent_rule.clone(), child_rule.clone()]
                } else {
                    vec![child_rule.clone()]
                };
                fixture.runner.rules.slashforks = schedule(rules);
                let mut child = fixture.block(1, 1);
                child.slashforks = vec![child_rule];
                child.do_not_include_until_bc_height = child.slashforks[0].pow_activation_height;
                let chain = BFT_CHAIN.read().unwrap();
                let parent = chain.blocks.last().unwrap();
                assert_eq!(parent.blake3_hash(), child.previous_block_hash());
                assert_eq!(parent.blake3_hash(), parent_hash);
                let actual = fixture.runner.rules.validate(&chain, &fixture.read, &child);
                let expected = if activation < 300 { TMStatus::Fail } else { TMStatus::Pass };
                assert_eq!(actual, (expected, TMStatusReason::None));
                println!("P121 ParentBound {} {} {} {} {} {:?}",
                         parent_hash, parent.do_not_include_until_bc_height.0, child.blake3_hash(),
                         child.slashforks[0].pow_activation_height.0, child.do_not_include_until_bc_height.0,
                         actual.0);
            }
            if let Some(finish) = network_trace::finality::seal_feedback() {
                finish.wait().expect("complete the host verdict trace");
            }
        });
    }

    #[test]
    fn slash_fork_citation_obeys_immutable_activation_height() {
        const NAME: &str = "slash_fork_citation_obeys_immutable_activation_height";
        isolated_host_test(NAME, || {
            // A fixed height that `host_pow_block` has a block for. A staking period can be longer than
            // that chain, and nothing under test reads the calendar.
            let activation: u32 = 150;
            let mut fixture = HostFixture::new(activation);
            let rule = SlashForkConfig {
                bft_certificate_height: BftHeight64(1),
                pow_activation_height: BlockHeight64(u64::from(activation)),
                terminated_finalizers: vec![PubKeyID([0x51; 32])],
            };
            fixture.runner.rules.slashforks = Arc::new(zebra_chain::parameters::SlashForkSchedule::new(vec![rule.clone()]));
            fixture.genesis();
            fixture.aggregate(1, Some(host_stakes(10)));
            let mut block = fixture.block(1, 1);
            block.do_not_include_until_bc_height = rule.pow_activation_height;
            block.slashforks = vec![rule];
            let decision = fixture.certify_block(block);
            let (block, pointer) = &decision;

            for known in [false, true] {
                if known {
                    assert_eq!(fixture.runner.rules.validate(&BFT_CHAIN.read().unwrap(), &fixture.read, block),
                               (TMStatus::Pass, TMStatusReason::None));
                    assert!(matches!(fixture.store(Source::Tenderlink, &decision), Ok(Stored::Decided)));
                }
                let chain = BFT_CHAIN.read().unwrap();
                let cited = decided_block_by_hash(&chain, pointer.points_at_block_hash());
                assert_eq!(cited.is_some(), known);
                let bound = cited.map(|cited| cited.do_not_include_until_bc_height.0);
                for height in activation - 1..=activation + 1 {
                    let parent_hash = host_pow_block(height - 1).hash();
                    let actual = admit_fat_pointer(&chain, &fixture.runner.rules.params, &fixture.read, parent_hash,
                                                   &FatPointerToTFC::null(), pointer, Height(height));
                    let verdict = match actual {
                        None => "Defer",
                        Some(CrosslinkVerdict::Reject | CrosslinkVerdict::RejectSignatures) => "Reject",
                        Some(CrosslinkVerdict::Accept { .. }) => "Accept",
                    };
                    let expected = if !known { "Defer" } else if height < activation { "Reject" } else { "Accept" };
                    assert_eq!(verdict, expected, "citation at height {height}, known {known}");
                    println!("P121 Citation {} {} {} {} {}", pointer.points_at_block_hash(), parent_hash, height,
                             bound.map_or_else(|| "-".to_owned(), |value| value.to_string()), verdict);
                }
            }
        });
    }

    #[test]
    fn prospective_roster_refreshes_when_bft_height_changes() {
        isolated_host_test("prospective_roster_refreshes_when_bft_height_changes", || {
            let mut fixture = HostFixture::new(2);
            let key = host_stakes(10)[0].0;
            fixture.runner.rules.slashforks = Arc::new(
                zebra_chain::parameters::SlashForkSchedule::new(vec![SlashForkConfig {
                    bft_certificate_height: BftHeight64(3),
                    pow_activation_height: BlockHeight64(150),
                    terminated_finalizers: vec![key],
                }]),
            );
            fixture.aggregate(1, Some(host_stakes(10)));
            fixture.aggregate(2, Some(host_stakes(10)));
            fixture.genesis();
            assert_eq!(next_height().next(), BftHeight64(2));
            let best = fixture.read.best_tip();
            publish_next_roster(&fixture.runner.rules, &fixture.read, &fixture.writer);
            assert!(NEXT_ROSTER.lock().unwrap().as_ref().unwrap().1.iter().any(|(identity, _)| *identity == key));

            let decision = fixture.decision(1, 1);
            assert!(matches!(fixture.store(Source::Tenderlink, &decision), Ok(Stored::Decided)));
            assert_eq!(fixture.read.best_tip(), best, "only BFT height changes");
            assert_eq!(next_height().next(), BftHeight64(3));
            publish_next_roster(&fixture.runner.rules, &fixture.read, &fixture.writer);
            assert!(!NEXT_ROSTER.lock().unwrap().as_ref().unwrap().1.iter().any(|(identity, _)| *identity == key),
                "prospective roster must apply the newly reached certificate height");
            let cached = Arc::clone(&NEXT_ROSTER.lock().unwrap().as_ref().unwrap().1);
            publish_next_roster(&fixture.runner.rules, &fixture.read, &fixture.writer);
            assert!(Arc::ptr_eq(&cached, &NEXT_ROSTER.lock().unwrap().as_ref().unwrap().1),
                "unchanged PoW tip and BFT height reuse the cached roster");
        });
    }

    impl Drop for HostFixture {
        fn drop(&mut self) {
            // The global handle would otherwise retain this temporary database to process exit.
            assert!(TENDERLINK_TASK.lock().unwrap().is_none(), "fixtures never launch an engine");
            *BFT_DB.write().unwrap() = None;
            *BFT_CHAIN.write().unwrap() = BftChain::new();
            DECIDED_TIP.send_replace(None);
            publish_parked_decision_height(None);
            MISSING.lock().unwrap().decided.clear();
        }
    }

    // Ordinary local test-network blocks, not a PoW/ledger verification fixture. The
    // explicit network API disables PoW, as in the existing test-format harness; v5
    // headers carry the Crosslink null pointer and hash identically in both libraries.
    fn host_pow_block(height: u32) -> Arc<zebra_chain::block::Block> {
        static BLOCKS: LazyLock<Vec<Arc<zebra_chain::block::Block>>> = LazyLock::new(|| {
            use crate::tests::FakeChainHelper;
            let mut blocks: Vec<Arc<zebra_chain::block::Block>> = Vec::new();
            let mut network = None;
            for height in 0..=crate::constants::MAX_BLOCK_REORG_HEIGHT + 6 {
                let mut block = if height <= 10 {
                    Arc::<zebra_chain::block::Block>::zcash_deserialize(zebra_test::vectors::MAINNET_BLOCKS[&height]).unwrap()
                } else {
                    blocks.last().unwrap().make_fake_child()
                };
                let block_data = Arc::make_mut(&mut block);
                if height > 0 {
                    // The nonfinalized writer accepts Sapling-or-later transactions.
                    // Retain the fixture coinbase data, but encode it for this network.
                    for tx in &mut block_data.transactions {
                        if tx.version() == 1 {
                            let lock_time = tx.lock_time().unwrap_or(zebra_chain::transaction::LockTime::unlocked());
                            *tx = Arc::new(zebra_chain::transaction::Transaction::test_v4(
                                tx.inputs(), tx.outputs(), lock_time, Height(0),
                            ));
                        }
                    }
                }
                let root = block_data.transactions.iter().map(|tx| tx.hash()).collect();
                let header = Arc::make_mut(&mut block_data.header);
                if height > 0 {
                    header.commitment_bytes = <[u8; 32]>::from(
                        zebra_chain::sapling::tree::NoteCommitmentTree::default().root()).into();
                }
                header.merkle_root = root;
                header.version = 5;
                if let Some(parent) = blocks.last() {
                    header.previous_block_hash = parent.hash();
                    header.time = parent.header.time + chrono::Duration::seconds(150);
                    // The rule on a TFC's carried headers holds them to the difficulty the network requires.
                    let network = network.get_or_insert_with(|| {
                        host_network_with_checkpoints(BftBootstrap::Supplied, blocks[0].hash(), Hash([1; 32]))
                    });
                    header.difficulty_threshold = AdjustedDifficulty::new_from_header_time(
                        header.time,
                        Height(height - 1),
                        network,
                        blocks.iter().rev().take(MAX_POW_ADJUSTMENT_BLOCK_SPAN)
                            .map(|block| (block.header.difficulty_threshold, block.header.time)),
                    ).expected_difficulty_threshold();
                }
                blocks.push(block);
            }
            blocks
        });
        BLOCKS[usize::try_from(height).unwrap()].clone()
    }

    fn host_network(bootstrap: BftBootstrap) -> Network {
        let last = crate::constants::MAX_BLOCK_REORG_HEIGHT + 6;
        host_network_with_checkpoints(bootstrap, host_pow_block(0).hash(), host_pow_block(last).hash())
    }

    fn host_network_with_checkpoints(bootstrap: BftBootstrap, genesis: Hash, last_block: Hash) -> Network {
        use zebra_chain::parameters::testnet::{ConfiguredActivationHeights, ConfiguredCheckpoints, Parameters};
        let last = crate::constants::MAX_BLOCK_REORG_HEIGHT + 6;
        Parameters::build()
            .with_network_name("HostBoundaryTest").unwrap()
            .with_slow_start_interval(Height::MIN)
            .with_genesis_hash(genesis).unwrap()
            .with_activation_heights(ConfiguredActivationHeights {
                sapling: Some(1), canopy: Some(last + 1), ..Default::default()
            }).unwrap()
            .with_funding_streams(Vec::new())
            .with_disable_pow(true)
            .with_crosslink_parameters(ZcashCrosslinkParameters { bootstrap, ..zcash_primitives::bft::PROTOTYPE_PARAMETERS }).unwrap()
            .with_checkpoints(ConfiguredCheckpoints::HeightsAndHashes(vec![
                (Height(0), genesis), (Height(last), last_block)
            ])).unwrap()
            .to_network().unwrap()
    }

    fn host_stakes(weight: u64) -> Vec<(PubKeyID, u64)> {
        vec![(identity_of_key(&test_signing_key()), weight)]
    }

    #[test]
    fn host_integration_sources_wait_for_aggregate_and_retry() {
        isolated_host_test("host_integration_sources_wait_for_aggregate_and_retry", || {
            let _init = zebra_test::init();
            for source in [Source::Fetched, Source::Imported { require_certificate: true },
                Source::Imported { require_certificate: false }, Source::Tenderlink, Source::Stored] {
                let mut fixture = HostFixture::new(1);
                fixture.genesis();
                let decision = fixture.decision(1, 1);
                assert_eq!(fixture.runner.rules.validate(&BFT_CHAIN.read().unwrap(), &fixture.read, &decision.0).0, TMStatus::Pass);
                fixture.aggregate(1, None);
                if source == Source::Stored {
                    fixture.writer.finalized_state.db.write_bft_decision(BftHeight(1), &decision.0, &decision.1).unwrap();
                    fixture.runner.stored_from = Some(BftHeight64(1));
                }
                let previous = BFT_CHAIN.read().unwrap().tip.clone().unwrap();
                let before_rows = fixture.writer.finalized_state.db.test_sequence_number();
                if source == Source::Stored {
                    assert_eq!(fixture.runner.feed_stored(&fixture.read, &mut fixture.writer), 0);
                    assert_eq!(fixture.runner.stored_from, Some(BftHeight64(1)));
                    assert!(bft_is_suspended());
                    assert_eq!(unresolved_decision(&fixture.writer.finalized_state.db), Some(decision.0.blake3_hash()));
                    let other = fixture.decision(1, 0);
                    assert!(matches!(fixture.store(Source::Fetched, &other),
                        Err(Refusal { kind: RefusalKind::NotYet, .. })));
                } else {
                    match fixture.store(source, &decision) {
                        Ok(Stored::Parked) => assert_eq!(source, Source::Tenderlink),
                        Err(refusal) => {
                            assert_ne!(source, Source::Tenderlink);
                            assert!(matches!(refusal.kind, RefusalKind::NotYet));
                            assert!(refusal.why.contains("no available stake aggregate"));
                        }
                        _ => panic!("{source:?} did not wait for its aggregate"),
                    }
                }
                if source == Source::Tenderlink {
                    assert_eq!(fixture.writer.finalized_state.db.bft_pending(),
                        Some((BftHeight(1), decision.0.blake3_hash())));
                    assert!(fixture.writer.finalized_state.db.test_sequence_number() > before_rows);
                } else {
                    assert_eq!(fixture.writer.finalized_state.db.test_sequence_number(), before_rows);
                }
                {
                    let chain = BFT_CHAIN.read().unwrap();
                    assert_eq!(chain.blocks.len(), 1);
                    assert_eq!(chain.voting_rosters.len(), 1);
                    assert_eq!(chain.hash_to_height.len(), 1);
                    assert!(Arc::ptr_eq(chain.tip.as_ref().unwrap(), &previous));
                    assert_eq!(chain.roster[0].voting_power, 10);
                    assert_eq!(chain.tip.as_ref().unwrap().next_roster[0].stake, 10);
                }
                assert!(Arc::ptr_eq(DECIDED_TIP.borrow().as_ref().unwrap(), &previous));
                assert_eq!(fixture.runner.parked_decision.is_some(), source == Source::Tenderlink);
                assert!(!MISSING.lock().unwrap().decided.contains(&host_pow_block(1).hash()),
                    "a held block with missing aggregate is not repaired by fetching that block");

                fixture.aggregate(1, Some(host_stakes(23)));
                if source == Source::Tenderlink {
                    fixture.runner.tick(&fixture.read, &mut fixture.writer);
                    assert!(fixture.runner.parked_decision.is_none());
                    assert_eq!(*PARKED_DECISION_HEIGHT.lock().unwrap(), None);
                } else if source == Source::Stored {
                    assert_eq!(fixture.runner.feed_stored(&fixture.read, &mut fixture.writer), 1);
                    assert_eq!(fixture.runner.stored_from, None);
                    assert!(!bft_is_suspended());
                } else {
                    assert!(matches!(fixture.store(source, &decision), Ok(Stored::Decided)));
                }
                assert_eq!(decided_len(), 2);
                assert_eq!(BFT_CHAIN.read().unwrap().tip.as_ref().unwrap().next_roster[0].stake, 23);
                assert_eq!(DECIDED_TIP.borrow().as_ref().unwrap().height, BftHeight64(1));
                assert!(fixture.writer.finalized_state.db.bft_decision(BftHeight(1)).is_some());
                assert_eq!(fixture.writer.finalized_state.db.bft_pending(), None);
                if source == Source::Tenderlink {
                    fixture.runner.tick(&fixture.read, &mut fixture.writer);
                } else if source == Source::Stored {
                    assert_eq!(fixture.runner.feed_stored(&fixture.read, &mut fixture.writer), 0);
                } else if source == Source::Fetched {
                    // Fetched duplicates are normally screened by the sync loop before
                    // this boundary; direct dispatch must still refuse a second append.
                    let Err(refusal) = fixture.store(source, &decision) else { panic!("duplicate fetched decision admitted"); };
                    assert!(matches!(refusal.kind, RefusalKind::NotYet));
                    assert_eq!(refusal.why, "BFT height 1 is not the next height to decide");
                } else {
                    assert!(matches!(fixture.store(source, &decision), Ok(Stored::AlreadyDecided)));
                }
                assert_eq!(decided_len(), 2, "retry must not append twice");
                let path = fixture.writer.finalized_state.db.path().to_path_buf();
                drop(fixture);
                assert!(!path.exists(), "temporary database was removed");
            }
        });
    }

    #[test]
    fn host_integration_known_empty_keeps_ghost_roster() {
        isolated_host_test("host_integration_known_empty_keeps_ghost_roster", || {
            let _init = zebra_test::init();
            for source in [Source::Fetched, Source::Imported { require_certificate: true },
                Source::Imported { require_certificate: false }, Source::Tenderlink, Source::Stored] {
                let mut fixture = HostFixture::new(1);
                fixture.genesis();
                fixture.aggregate(1, Some(Vec::new()));
                let decision = fixture.decision(1, 1);
                if source == Source::Stored {
                    fixture.writer.finalized_state.db.write_bft_decision(BftHeight(1), &decision.0, &decision.1).unwrap();
                    fixture.runner.stored_from = Some(BftHeight64(1));
                    assert_eq!(fixture.runner.feed_stored(&fixture.read, &mut fixture.writer), 1);
                    assert_eq!(fixture.runner.stored_from, None);
                } else {
                    assert!(matches!(fixture.store(source, &decision), Ok(Stored::Decided)));
                }
                let chain = BFT_CHAIN.read().unwrap();
                assert_eq!(chain.blocks.len(), 2);
                let tip = chain.tip.as_ref().unwrap();
                assert_eq!(tip.final_snapshot, BftFinalSnapshot { hash: host_pow_block(1).hash(), height: Some(Height(1)) });
                assert_eq!(chain.roster[0].voting_power, 10);
                assert_eq!(tip.next_roster[0].stake, 10);
                assert_eq!(DECIDED_TIP.borrow().as_ref().unwrap().block_hash, decision.0.blake3_hash());
            }
        });
    }

    fn host_bootstrap() -> BftBootstrap {
        BftBootstrap::FromChain {
            activation_height: 0,
            roster_offset: 1,
            finality_offset: crate::constants::MAX_BLOCK_REORG_HEIGHT + 2,
        }
    }

    #[test]
    fn host_integration_restores_missing_fin_past_activation() {
        isolated_host_test("host_integration_restores_missing_fin_past_activation", || {
            let _init = zebra_test::init();
            let bootstrap = host_bootstrap();
            // The fixture opens a checkpointed database with no fin row or BFT decisions.
            let mut fixture = HostFixture::with_bootstrap(bootstrap.finality_height().unwrap() + 1, bootstrap);
            let db = fixture.writer.finalized_state.db.clone();
            let roster = (Height(1), host_pow_block(1).hash());
            assert_eq!(db.crosslink_fin(), Some(roster));
            assert_eq!(crate::new_network::fin::fin(), Some(roster));

            // A newer persisted marker takes precedence over the activation floor.
            let later = (Height(2), host_pow_block(2).hash());
            db.write_crosslink_fin(later.0, later.1).unwrap();
            fixture.writer.restore_crosslink_fin();
            assert_eq!(db.crosslink_fin(), Some(later));
            assert_eq!(crate::new_network::fin::fin(), Some(later));
        });
    }

    #[test]
    fn signing_image_stays_locked_until_cancelled_task_exits() {
        isolated_host_test("signing_image_stays_locked_until_cancelled_task_exits", || {
            let _init = zebra_test::init();
            let mut f = HostFixture::with_bootstrap(host_bootstrap().finality_height().unwrap(), host_bootstrap());
            f.aggregate(1, Some(host_stakes(10)));
            let (genesis, pointer) = f.runner.rules.build_bootstrap_genesis(&f.read).unwrap();
            f.writer.finalized_state.db.write_bft_decision(BftHeight(0), &genesis, &pointer).unwrap();
            let mut launch = test_bft_launch();
            let path = launch.image_path.clone();
            let keypair = tenderlink::stp::new_keypair_from_connect_magic1(super::super::CRYPTO_MAGIC).unwrap();
            let transport = tenderlink::transport::SharedTransport::new(
                vec![keypair.clone()], 0, None, (1_000_000, 512 * 1024, 8 << 20),
            );
            launch.network = Some(BftNetwork { public_peer_policy: false, transport, keypair, port: 0, seeds: vec![] });
            let mut runner = BftRunner::new(Some(launch), &crate::Config::ephemeral(),
                &f.read, &mut f.writer, f.runtime.handle().clone());
            runner.catching_up = false;
            runner.tick(&f.read, &mut f.writer);

            // The single-thread runtime cannot poll the task until we enter it.
            let task = runner.task.as_ref().unwrap().abort_handle();
            drop(runner);
            assert!(!task.is_finished());
            assert!(super::super::signing_image::lock(&path).is_err());
            f.runtime.block_on(async { tokio::task::yield_now().await });
            assert!(task.is_finished());
            assert!(super::super::signing_image::lock(&path).is_ok());
            assert!(!super::super::signing_image::exists(&path));
            assert!(!bft_is_dropped());
        });
    }

    #[test]
    fn stopped_bft_rejects_late_missing_block_requests() {
        isolated_host_test("stopped_bft_rejects_late_missing_block_requests", || {
            let hash = Hash([1; 32]);
            needs_pow_block(hash);
            promote_requested_block(hash);
            assert!(is_decided_missing_pow_block(hash));
            stop_bft("test".into(), std::path::Path::new("fixture"));
            assert!(matches!(needs_pow_block(hash).1, TMStatusReason::BftDropped));
            promote_requested_block(hash);
            mark_decided_missing(hash);
            decided_missing_pow_block_needs_parent(hash, Hash([2; 32]));
            let queues = MISSING.lock().unwrap();
            assert!(queues.decided.is_empty() && queues.requested.is_empty());
        });
    }

    #[test]
    fn host_integration_signing_files_beside_the_seed_decide_when_tenderlink_starts() {
        isolated_host_test("host_integration_signing_files_beside_the_seed_decide_when_tenderlink_starts", || {
            let _init = zebra_test::init();
            for (signing_image, import_floor) in
                [(None, None), (Some("whole"), None), (Some("whole"), Some(1)), (Some("whole"), Some(3)), (Some("damaged"), None), (Some("damaged"), Some(1))]
            {
                let mut fixture = HostFixture::with_bootstrap(host_bootstrap().finality_height().unwrap(), host_bootstrap());
                fixture.aggregate(1, Some(host_stakes(10)));
                let (genesis, pointer) = fixture.runner.rules.build_bootstrap_genesis(&fixture.read).unwrap();
                fixture.writer.finalized_state.db.write_bft_decision(BftHeight(0), &genesis, &pointer).unwrap();
                let launch = test_bft_launch();
                match signing_image {
                    Some("damaged") => std::fs::write(&launch.image_path, b"damaged").unwrap(),
                    Some(_) => {
                        use tenderlink::engine::{durable::DurableStore, Config as EngineConfig, Member, Storage, Timeouts};
                        let limits = signing_image_limits(&fixture.runner.rules.params);
                        let config = EngineConfig::new(
                            [42; 32],
                            vec![Member::single(test_signing_key().public_key(), 1)],
                            limits.max_body,
                            10,
                            Timeouts { propose: 30, prevote: 5, precommit: 10, inc_propose: 3, inc_prevote: 1, inc_precommit: 2 },
                        )
                        .unwrap();
                        let file = super::super::signing_image::SigningImageFile::open(&launch.image_path, launch.hot_keys.identity(), limits).unwrap();
                        let mut store = DurableStore::open_buffered(file, limits).unwrap();
                        store.seal_config(&config).unwrap();
                        store.flush().unwrap();
                    }
                    None => {}
                }
                *IMPORT_SIGNING_FLOOR.lock().unwrap() = import_floor.map(BftHeight);
                let restores = BFT_RESTORES.load(std::sync::atomic::Ordering::Relaxed);
                // An ephemeral state restores and starts like a persistent one: what the key
                // signed is beside its seed.
                fixture.runner = BftRunner::new(Some(launch), &crate::Config::ephemeral(),
                    &fixture.read, &mut fixture.writer, fixture.runtime.handle().clone());
                let has_signed = signing_image.is_some();
                let damaged = signing_image == Some("damaged");
                assert_eq!(fixture.runner.has_signing_image, has_signed);
                assert_eq!(fixture.runner.catching_up, !has_signed);
                assert_eq!(BFT_RESTORES.load(std::sync::atomic::Ordering::Relaxed), restores + 1);
                assert_eq!(decided_len(), 1);
                assert_eq!(DECIDED_TIP.borrow().as_ref().unwrap().block_hash, genesis.blake3_hash());
                for _ in 0..2 {
                    fixture.runner.tick(&fixture.read, &mut fixture.writer);
                }
                // Tenderlink starts at height 1, which only an import floor at or above, or an image
                // that cannot be read, holds back. Started, it finds no transport in this fixture
                // and gives up its launch.
                let held = !has_signed || damaged || import_floor.is_some_and(|height| height >= 1);
                assert_eq!(fixture.runner.launch.is_some(), held);
                assert_eq!(fixture.runner.spawn_deferred, held);
                let floor = if damaged { Some(SIGNS_NOTHING) } else { import_floor.map(|height| BftHeight64(u64::from(height))) };
                assert_eq!(fixture.runner.start_floor, floor);
                if !has_signed {
                    fixture.runner.catching_up = false;
                    fixture.runner.tick(&fixture.read, &mut fixture.writer);
                    assert!(fixture.runner.launch.is_none(), "caught up, a new key starts");
                }
                assert!(!BFT_CHAIN.read().unwrap().is_activated);
            }
        });
    }

    /// A node restarted mid-rotation, its version-1 certificate in the state and no roster naming
    /// it yet, co-signs with version 1 from the start: its newest key comes from the chain as the
    /// runner is made, before tenderlink can start and sign, not from the control call it lost with the
    /// restart. Each tick then follows the chain: the certificate gone, the newest falls back to
    /// version 0; a version-2 certificate in its place, the newest is 2.
    #[test]
    fn host_integration_newest_hot_key_comes_from_the_chain_at_start_and_follows_it() {
        isolated_host_test("host_integration_newest_hot_key_comes_from_the_chain_at_start_and_follows_it", || {
            let _init = zebra_test::init();
            const CHAIN: [u8; 32] = [0x34; 32];
            let mut fixture = HostFixture::new(3);
            let keys = NodeFinalizerKeys::from_secret(&[0x33; 32], CHAIN, test_cold_salt());
            let identity = keys.identity();
            let publish = |fixture: &HostFixture, version: Option<u64>| {
                let cf = fixture.writer.finalized_state.db.finalizer_hot_key_by_id_cf();
                match version {
                    Some(version) => cf.new_batch_for_writing().zs_insert(&identity, &keys.certify(version).unwrap().published()).write_batch(),
                    None => cf.new_batch_for_writing().zs_delete(&identity).write_batch(),
                }.unwrap();
            };
            publish(&fixture, Some(1));
            let launch = BftLaunch { hot_keys: keys.hot_keys.clone(), ..test_bft_launch() };
            assert_eq!(keys.hot_keys.newest(), 0, "signing certificates moves nothing");
            fixture.runner = BftRunner::new(Some(launch), &crate::Config::ephemeral(),
                &fixture.read, &mut fixture.writer, fixture.runtime.handle().clone());
            assert_eq!(keys.hot_keys.newest(), 1, "from the chain, before any tick");

            publish(&fixture, None);
            fixture.runner.tick(&fixture.read, &mut fixture.writer);
            assert_eq!(keys.hot_keys.newest(), 0, "the certificate gone, back to the key the identity began with");

            publish(&fixture, Some(2));
            fixture.runner.tick(&fixture.read, &mut fixture.writer);
            assert_eq!(keys.hot_keys.newest(), 2, "a higher version published");
        });
    }

    /// Counts the errors logged on this thread.
    struct ErrorCount(Arc<std::sync::atomic::AtomicUsize>);

    impl tracing::Subscriber for ErrorCount {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool { *metadata.level() == tracing::Level::ERROR }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id { tracing::span::Id::from_u64(1) }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, _: &tracing::Event<'_>) { self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst); }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// A decision parked for its snapshot, whose row then fails to write `failures` times: the first
    /// failure is logged, and the ticks try again once a second.
    fn row_failure_after_a_snapshot_park(failures: u64) {
        use std::sync::atomic::Ordering::SeqCst;
        let mut fixture = HostFixture::new(1);
        fixture.genesis();
        let decision = fixture.decision(1, 1);
        fixture.aggregate(1, None);
        assert!(matches!(fixture.store(Source::Tenderlink, &decision), Ok(Stored::Parked)));
        fixture.aggregate(1, Some(host_stakes(23)));

        zebra_debug_time::advance_instant(std::time::Duration::ZERO); // the clock now stands still
        let errors = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        tracing::subscriber::with_default(ErrorCount(errors.clone()), || {
            fail_decision_writes(failures);
            for left in (0..failures).rev() {
                for _ in 0..5 {
                    fixture.runner.tick(&fixture.read, &mut fixture.writer);
                }
                assert_eq!((FAILING_DECISION_WRITES.load(SeqCst), decided_len()), (left, 1));
                assert_eq!(*PARKED_DECISION_HEIGHT.lock().unwrap(), Some(BftHeight64(1)));
                zebra_debug_time::advance_instant(ROW_RETRY_INTERVAL);
            }
            fixture.runner.tick(&fixture.read, &mut fixture.writer);
        });
        assert_eq!(decided_len(), 2);
        assert_eq!(*PARKED_DECISION_HEIGHT.lock().unwrap(), None);
        assert_eq!(errors.load(SeqCst) as u64, failures.min(1));
    }

    #[test]
    fn host_row_failure_after_a_snapshot_park_is_logged_and_tried_each_second() {
        isolated_host_test("host_row_failure_after_a_snapshot_park_is_logged_and_tried_each_second",
            || row_failure_after_a_snapshot_park(3));
    }

    #[test]
    fn host_row_failure_after_a_snapshot_park_is_logged_and_tried_each_second_control() {
        isolated_host_test("host_row_failure_after_a_snapshot_park_is_logged_and_tried_each_second_control",
            || row_failure_after_a_snapshot_park(0));
    }

    #[test]
    fn host_integration_bootstrap_parks_until_aggregate_arrives() {
        isolated_host_test("host_integration_bootstrap_parks_until_aggregate_arrives", || {
            let _init = zebra_test::init();
            let mut fixture = HostFixture::with_bootstrap(host_bootstrap().finality_height().unwrap(), host_bootstrap());
            fixture.aggregate(1, None);
            fixture.runner = BftRunner::new(Some(test_bft_launch()), &crate::Config::default(),
                &fixture.read, &mut fixture.writer, fixture.runtime.handle().clone());
            assert!(fixture.runner.rules.build_bootstrap_genesis(&fixture.read).is_some());
            let before_rows = fixture.writer.finalized_state.db.test_sequence_number();
            for _ in 0..2 {
                fixture.runner.tick(&fixture.read, &mut fixture.writer);
                assert_eq!(decided_len(), 0);
                assert!(DECIDED_TIP.borrow().is_none());
                assert!(fixture.runner.pending_bootstrap.is_some());
                assert!(fixture.runner.parked_decision.is_some());
                assert_eq!(*PARKED_DECISION_HEIGHT.lock().unwrap(), Some(BftHeight64(0)));
                assert!(fixture.writer.finalized_state.db.bft_decision(BftHeight(0)).is_none());
                assert_eq!(fixture.writer.finalized_state.db.bft_pending(),
                    Some((BftHeight(0), fixture.runner.pending_bootstrap.unwrap())));
                assert!(fixture.writer.finalized_state.db.test_sequence_number() > before_rows);
            }
            fixture.aggregate(1, Some(host_stakes(37)));
            fixture.runner.tick(&fixture.read, &mut fixture.writer);
            assert_eq!(decided_len(), 1);
            assert!(fixture.runner.parked_decision.is_none());
            assert_eq!(*PARKED_DECISION_HEIGHT.lock().unwrap(), None);
            let tip = DECIDED_TIP.borrow().clone().unwrap();
            assert_eq!(tip.next_roster[0].stake, 37);
            assert_eq!(tip.final_snapshot, BftFinalSnapshot { hash: host_pow_block(1).hash(), height: Some(Height(1)) });
            assert!(fixture.writer.finalized_state.db.bft_decision(BftHeight(0)).is_some());
            fixture.runner.tick(&fixture.read, &mut fixture.writer);
            assert_eq!(decided_len(), 1);
            assert!(fixture.runner.pending_bootstrap.is_none());
            assert!(!BFT_CHAIN.read().unwrap().is_activated);
        });
    }

    #[test]
    fn host_integration_nonfinalized_snapshot_survives_real_finalization() {
        isolated_host_test("host_integration_nonfinalized_snapshot_survives_real_finalization", || {
            use zebra_chain::chain_tip::ChainTip;
            let _init = zebra_test::init();
            let mut fixture = HostFixture::new(0);
            fixture.genesis();
            let snapshot = host_pow_block(1).hash();
            fixture.writer.handle_commit(host_pow_block(1).into()).unwrap();
            assert_eq!(fixture.read.best_tip(), Some((Height(1), snapshot)));
            assert_eq!(fixture.writer.finalized_state.db.height(snapshot), None);
            assert!(fixture.writer.finalized_state.db.aggregated_stakes(&snapshot).is_none());
            let held = snapshot_roster(&fixture.writer, snapshot).unwrap_or_else(|r| panic!("{}", r.why));
            assert_eq!(held.final_snapshot, (Height(1), snapshot));
            assert!(held.stakes.is_empty(), "normal nonfinalized commit computed a known-empty aggregate");
            let decision = fixture.decision(1, 1);
            assert!(matches!(fixture.store(Source::Fetched, &decision), Ok(Stored::Decided)));
            assert_eq!(BFT_CHAIN.read().unwrap().tip.as_ref().unwrap().next_roster[0].stake, 10);

            // Exercise the real prune/commit/publish call site, not the channel helper.
            assert_eq!(fixture.writer.handle_crosslink_finalize(snapshot).unwrap(), snapshot);
            assert!(fixture.writer.non_finalized_state.is_chain_set_empty());
            assert!(fixture.read.with_non_finalized_state(|state| state.is_chain_set_empty()));
            assert_eq!(fixture.read.best_tip(), Some((Height(1), snapshot)));
            assert_eq!(fixture.latest_tip.best_tip_height(), Some(Height(1)));
            assert_eq!(fixture.latest_tip.best_tip_hash(), Some(snapshot));
            let finalized = snapshot_roster(&fixture.writer, snapshot).unwrap_or_else(|r| panic!("{}", r.why));
            assert_eq!(finalized.final_snapshot, held.final_snapshot);
            assert!(finalized.stakes.is_empty());
            assert_eq!(fixture.writer.finalized_state.db.height(snapshot), Some(Height(1)));

            // Strict Linearity requires the next decision to extend the first snapshot.
            // Keep exercising the finalized database as the source of the new snapshot.
            let child = host_pow_block(2);
            fixture.writer.handle_commit(child.clone().into()).unwrap();
            fixture.writer.handle_crosslink_finalize(child.hash()).unwrap();
            let decision = fixture.decision(2, 2);
            assert!(matches!(fixture.store(Source::Fetched, &decision), Ok(Stored::Decided)));
            assert_eq!(DECIDED_TIP.borrow().as_ref().unwrap().height, BftHeight64(2));
        });
    }

    /// A non-finalized chain holds the hot keys of the identities it stakes alone, so a fork block
    /// that bonds an identity whose key only the finalized state holds brings that key in: the
    /// chain's snapshot row for the block is the one the finalized writer writes for it once it is
    /// finalized.
    #[test]
    fn a_fork_block_bonding_a_keyed_unstaked_identity_has_the_row_the_finalized_writer_writes() {
        use crate::{arbitrary::Prepare, service::{finalized_state::disk_format::SnapshotHotKey, non_finalized_state::NonFinalizedState}};
        use zcash_primitives::bft::{hot_key::{PublishedHotKey, NODE_HOT_KEY_SCHEME}, identity::grind_intent_secret, scheme::SecretKey, BondKey, BondSalt, BondSignature, FinalizerAddress};
        use zcash_primitives::transaction::StakingAction;
        use zebra_chain::transaction::{LockTime, Transaction};

        let _init = zebra_test::init();
        let network = host_network(BftBootstrap::Supplied);
        let mut finalized = crate::service::finalized_state::FinalizedState::new(&crate::Config::ephemeral(), &network).unwrap();
        let mut trees = None;
        for height in 0..=2 {
            let block = crate::CheckpointVerifiedBlock::from(host_pow_block(height));
            trees = Some(finalized.commit_finalized_direct(block.into(), trees.take(), "test").unwrap().1);
        }

        // An identity with a hot key in the finalized state and no stake.
        let chain_id = network.genesis_hash().0;
        let cold_key_hash = [0x81; 32];
        let (_, intent_secret) = grind_intent_secret(&[0x80; 32], &chain_id, &cold_key_hash);
        let address = FinalizerAddress { cold_key_hash, intent_secret };
        let identity = address.identity(&chain_id);
        let published = PublishedHotKey { key_version: 1, hot_key: SecretKey::derive(NODE_HOT_KEY_SCHEME, &[0x82; 32], 0).unwrap().public_key() };
        finalized.db.finalizer_hot_key_by_id_cf().new_batch_for_writing().zs_insert(&identity, &published).write_batch().unwrap();

        // Two forks from the finalized tip: block 3, and block 3 with a bond to the identity, funded
        // by block 1's mature coinbase.
        let coinbase = &host_pow_block(1).transactions[0];
        let (index, funding) = coinbase.outputs().into_iter().enumerate().max_by_key(|(_, output)| u64::from(output.value)).unwrap();
        assert!(u64::from(funding.value) >= 1000);
        let bond = Arc::new(Transaction::test_v7_with_staking(
            zebra_chain::parameters::NetworkUpgrade::Crosslink,
            vec![zebra_chain::transparent::Input::PrevOut {
                outpoint: zebra_chain::transparent::OutPoint { hash: coinbase.hash(), index: u32::try_from(index).unwrap() },
                unlock_script: zebra_chain::transparent::Script::new(&[]),
                sequence: u32::MAX,
            }],
            Vec::new(),
            LockTime::unlocked(),
            Height(0),
            Some(StakingAction::Create {
                amount_zats: 1000, unique_pubkey: BondKey([0x83; 32]), bond_salt: BondSalt([0; 32]), target_finalizer: address, signature: BondSignature::NIL,
            }),
        ));
        let mut staking = zebra_chain::block::Block::clone(&host_pow_block(3));
        staking.transactions.push(bond);
        let root = staking.transactions.iter().map(|tx| tx.hash()).collect();
        Arc::make_mut(&mut staking.header).merkle_root = root;
        let staking = Arc::new(staking);
        let mut non_finalized = NonFinalizedState::new(&network, Default::default());
        non_finalized.commit_new_chain(host_pow_block(3).prepare(), &finalized.db).unwrap();
        non_finalized.commit_new_chain(staking.clone().prepare(), &finalized.db).unwrap();

        let chain = non_finalized.find_chain(|chain| chain.contains_block_hash(staking.hash())).unwrap();
        let sorted = |AggregatedStakes(mut stakes, hot_keys): AggregatedStakes| {
            stakes.sort();
            AggregatedStakes(stakes, hot_keys)
        };
        let held = sorted(chain.aggregated_snapshot_at(staking.hash()).unwrap());
        assert!(held.0.iter().any(|(staked, _)| *staked == identity), "the fork stakes the identity: {held:?}");
        assert_eq!(held.1, [(identity, SnapshotHotKey::Kept(published))], "the fork's row keeps its key");

        assert!(non_finalized.crosslink_finalize(staking.hash()).is_some());
        let finalizable = non_finalized.finalize();
        assert_eq!(finalized.commit_finalized_direct(finalizable, trees, "test").unwrap().0, staking.hash());
        assert_eq!(finalized.db.aggregated_snapshot(&staking.hash()).map(sorted), Some(held));
    }

    #[test]
    fn host_integration_stale_read_cannot_supply_writer_aggregate() {
        isolated_host_test("host_integration_stale_read_cannot_supply_writer_aggregate", || {
            let _init = zebra_test::init();
            let mut fixture = HostFixture::new(0);
            fixture.genesis();
            let snapshot = host_pow_block(1).hash();
            fixture.writer.handle_commit(host_pow_block(1).into()).unwrap();
            // Freeze an ordinary ReadState at the pre-finalization generation. Its
            // cached chain remains real and complete, but no longer owns this snapshot.
            let (_frozen_sender, receiver) = tokio::sync::watch::channel(fixture.writer.non_finalized_state.clone());
            let stale = ReadState::new(&fixture.writer.finalized_state, None,
                crate::service::watch_receiver::WatchReceiver::new(receiver));
            assert_eq!(fixture.writer.handle_crosslink_finalize(snapshot).unwrap(), snapshot);
            assert!(fixture.read.with_non_finalized_state(|state| state.is_chain_set_empty()));
            assert!(!stale.with_non_finalized_state(|state| state.is_chain_set_empty()));
            assert_eq!(stale.with_non_finalized_state(|state| state.aggregated_stakes_at(snapshot)), Some(Vec::new()));

            // Simulate one unavailable aggregate row in this owned temporary DB. The
            // stale read cache must not fill in a missing fact from the writer's view.
            fixture.aggregate(1, None);
            let decision = fixture.decision(1, 1);
            assert_eq!(fixture.runner.rules.validate(&BFT_CHAIN.read().unwrap(), &stale, &decision.0).0, TMStatus::Pass);
            let previous = BFT_CHAIN.read().unwrap().tip.clone().unwrap();
            let before_rows = fixture.writer.finalized_state.db.test_sequence_number();
            let Err(refusal) = fixture.runner.store_decision(Source::Fetched, &decision.0, &decision.1,
                None, &stale, &mut fixture.writer) else { panic!("stale read supplied a missing writer aggregate"); };
            assert!(matches!(refusal.kind, RefusalKind::NotYet));
            assert!(refusal.why.contains("no available stake aggregate"));
            assert_eq!(decided_len(), 1);
            assert!(Arc::ptr_eq(BFT_CHAIN.read().unwrap().tip.as_ref().unwrap(), &previous));
            assert!(Arc::ptr_eq(DECIDED_TIP.borrow().as_ref().unwrap(), &previous));
            assert_eq!(fixture.writer.finalized_state.db.test_sequence_number(), before_rows);
            assert!(fixture.writer.finalized_state.db.bft_decision(BftHeight(1)).is_none());

            fixture.aggregate(1, Some(Vec::new()));
            assert!(matches!(fixture.runner.store_decision(Source::Fetched, &decision.0, &decision.1,
                None, &stale, &mut fixture.writer), Ok(Stored::Decided)));
            assert_eq!(decided_len(), 2);
            let chain = BFT_CHAIN.read().unwrap();
            assert_eq!(chain.tip.as_ref().unwrap().final_snapshot, BftFinalSnapshot { hash: snapshot, height: Some(Height(1)) });
            assert_eq!(chain.tip.as_ref().unwrap().next_roster[0].stake, 10);
        });
    }

    fn test_block(version: u32) -> TFC {
        let header = BcBlockHeader {
            version: 4,
            prev_block: BlockHash([1; 32]),
            merkle_root: [2; 32],
            final_sapling_root: [3; 32],
            time: 4,
            bits: 5,
            nonce: [6; 32],
            solution: vec![7; 1344],
        };
        with_parent_certificate(TFC {
            version,
            height: BftHeight(9),
            previous_block_fat_ptr: FatPointerToTFC::null(),
            fat_pointer_history_root: [0; 32],
            headers: vec![header; 3],
            slashforks: Vec::new(),
            do_not_include_until_bc_height: BlockHeight64(11),
        })
    }

    #[test]
    fn roster_excludes_only_during_each_slash_fork_window() {
        let network = Network::new_regtest(Default::default());
        let member = |id| RosterMember {
            pub_key: PubKeyID([id; 32]),
            voting_power: 10,
            hot_key: Some(zcash_primitives::bft::hot_key::PublishedHotKey { key_version: 0, hot_key: test_hot_key(id).public_key() }),
            ..Default::default()
        };
        let stakes = [member(1), member(2), member(3)];
        let rule = |start, activation, ids: &[u8]| SlashForkConfig {
            bft_certificate_height: BftHeight64(start),
            pow_activation_height: BlockHeight64(activation),
            terminated_finalizers: ids.iter().map(|id| PubKeyID([*id; 32])).collect(),
        };
        let rules = [rule(2, 10, &[1, 2]), rule(u64::MAX, 15, &[3]), rule(3, 20, &[2])];
        for (height, snapshot, expected) in [
            (1, 9, vec![3, 2, 1]),
            (2, 9, vec![3]),
            (3, 9, vec![3]),
            (3, 10, vec![3, 1]),
            (4, 19, vec![3, 1]),
            (4, 20, vec![3, 2, 1]),
        ] {
            let (eligible, voting) = roster_for_bft_height(
                &network, &rules, &stakes, BftHeight64(height), Some(Height(snapshot)),
            );
            let keys = |roster: &[SortedRosterMember]| roster.iter().map(|m| m.pub_key.0[0]).collect::<Vec<_>>();
            assert_eq!(keys(&eligible), expected, "BFT {height}, snapshot {snapshot}");
            assert_eq!(keys(&voting.roster), expected);
        }
    }

    /// A chain decided through `apply_decision`, each height voted on by the roster `next_voting`
    /// gives, follows the roster rules. Restore takes stored decisions in through the same step
    /// (`Source::Stored`), so there is no separate derivation to drift; one once did (a finalizer
    /// jailed a certificate early at a slashfork boundary). The steps cover changed stakes, empty
    /// stakes (the ghost roster carries the last forward), and a missing block (only the roster
    /// watermark carries forward).
    #[test]
    fn deciding_a_chain_follows_the_roster_rules() {
        let network = Network::new_regtest(Default::default());
        let slashforks: &[SlashForkConfig] = &[];
        let member = |k: u8, stake: u64| RosterMember {
            pub_key: PubKeyID([k; 32]),
            voting_power: stake,
            hot_key: Some(zcash_primitives::bft::hot_key::PublishedHotKey { key_version: 0, hot_key: test_hot_key(k).public_key() }),
            ..Default::default()
        };
        let final_at = |height: u32| Some(Height(height));
        let steps = vec![
            (vec![member(1, 10), member(2, 20), member(6, 0)], final_at(40)),
            (Vec::new(), final_at(45)),
            (vec![member(2, 20), member(3, 30), member(4, 5)], final_at(50)),
            (vec![member(3, 30)], None),
            (vec![member(3, 30), member(5, 50)], final_at(55)),
        ];
        let mut chain = BftChain::new();
        let mut previous = FatPointerToTFC::null();
        for (height, (stakes, snapshot_height)) in steps.into_iter().enumerate() {
            let mut block = test_block(0);
            block.height = BftHeight(height as u32);
            block.previous_block_fat_ptr = previous;
            let hash = Hash([height as u8; 32]);
            block.headers[0].prev_block = BlockHash(hash.0);
            let block_hash = block.blake3_hash();
            let fat_pointer = FatPointerToTFC::from_parts(block_hash, BftHeight64(height as u64), 0, Certificate::EMPTY);
            previous = fat_pointer.clone();
            let voted = next_voting(&chain, &network, slashforks);
            apply_decision(&mut chain, &network, slashforks, block, block_hash, fat_pointer, voted, Some(stakes), snapshot_height);
            assert_eq!(chain.bft_final_snapshot(), Some(BftFinalSnapshot { hash, height: snapshot_height }));
        }

        assert_eq!(chain.voting_rosters.len(), 5);
        let tip = chain.tip.clone().expect("five decisions");
        let keys = |voting: &VotingRoster| voting.roster.iter().map(|m| m.pub_key.0[0]).collect::<Vec<_>>();
        assert!(keys(&chain.voting_rosters[0]).is_empty(), "genesis is decided by the nil roster");
        assert_eq!(keys(&chain.voting_rosters[1]), vec![2, 1], "zero stake confers no voting membership");
        let mut ghost = keys(&chain.voting_rosters[2]);
        ghost.sort();
        assert_eq!(ghost, vec![1, 2], "empty stakes at height 1's snapshot carry height 0's forward");
        assert_eq!(tip.roster_watermark, final_at(55));
        assert!(*tip.next_voting == *next_voting(&chain, &network, slashforks), "the tip holds the next height's roster");
    }

    /// The active roster is the first finalizers in roster order up to the network's cap, so of
    /// two with equal stake on either side of the cap the larger identity takes the seat. The
    /// control gives the smaller identity one zat more, and it takes the seat instead.
    #[test]
    fn a_tie_at_the_roster_cap_seats_the_larger_identity() {
        let network = zebra_chain::parameters::testnet::Parameters::build()
            .with_slow_start_interval(Height::MIN)
            .with_crosslink_parameters(ZcashCrosslinkParameters { active_roster_max_n: 2, ..zcash_primitives::bft::PROTOTYPE_PARAMETERS })
            .unwrap()
            .to_network()
            .unwrap();
        let member = |k: u8, stake: u64| RosterMember {
            pub_key: PubKeyID([k; 32]),
            voting_power: stake,
            hot_key: Some(zcash_primitives::bft::hot_key::PublishedHotKey { key_version: 0, hot_key: test_hot_key(k).public_key() }),
            ..Default::default()
        };
        let seated = |stakes: &[RosterMember]| -> Vec<u8> {
            let (_, voting) = roster_for_bft_height(&network, &[], stakes, BftHeight64(1), None);
            voting.roster.iter().map(|m| m.pub_key.0[0]).collect()
        };
        assert_eq!(seated(&[member(1, 30), member(2, 20), member(3, 20)]), [1, 3], "the tie goes to the larger identity");
        assert_eq!(seated(&[member(1, 30), member(2, 21), member(3, 20)]), [1, 2], "control: more stake wins the seat");
    }

    /// While decided-chain PoW blocks stay missing, the wait is reported every
    /// `DROPPED_BFT_REPORT_INTERVAL` with how long it has lasted, and a wait that ends starts the
    /// clock again.
    #[test]
    fn a_wait_for_decided_pow_blocks_is_reported_every_interval() {
        let start = std::time::Instant::now();
        let at = |secs: u64| start + std::time::Duration::from_secs(secs);
        let interval = DROPPED_BFT_REPORT_INTERVAL.as_secs();
        let mut waiting = None;
        assert_eq!(decided_missing_report(&mut waiting, 0, at(0)), None, "nothing missing");
        assert_eq!(decided_missing_report(&mut waiting, 2, at(0)), None, "the start of a wait is reported elsewhere");
        assert_eq!(decided_missing_report(&mut waiting, 2, at(interval - 1)), None);
        assert_eq!(decided_missing_report(&mut waiting, 1, at(interval)), Some(std::time::Duration::from_secs(interval)));
        assert_eq!(decided_missing_report(&mut waiting, 1, at(interval + 10)), None, "reported once per interval");
        assert_eq!(decided_missing_report(&mut waiting, 3, at(2 * interval)), Some(std::time::Duration::from_secs(2 * interval)));
        assert_eq!(decided_missing_report(&mut waiting, 0, at(2 * interval + 1)), None, "the wait ended");
        assert_eq!(decided_missing_report(&mut waiting, 1, at(3 * interval)), None, "a new wait starts its own clock");
        assert_eq!(decided_missing_report(&mut waiting, 1, at(4 * interval)), Some(std::time::Duration::from_secs(interval)));
    }

    #[test]
    fn held_blocks_keep_the_newest_and_the_heights_of_the_whole_chain() {
        let mut blocks = HeldBlocks::new();
        assert!(blocks.is_empty() && blocks.last().is_none() && blocks.get(0).is_none());
        let decided_n = TFCS_HELD + 3;
        for height in 0..decided_n {
            // The version stands in for the height, to tell the blocks apart.
            blocks.push(test_block(height as u32));
            assert_eq!(blocks.len(), height + 1);
            assert_eq!(blocks.last().map(|block| block.version), Some(height as u32));
        }
        assert_eq!(blocks.base(), 3);
        assert_eq!(blocks.held().count(), TFCS_HELD);
        assert!(blocks.get(0).is_none() && blocks.get(2).is_none(), "below the held blocks");
        assert!(blocks.get(decided_n).is_none(), "past the tip");
        for height in [3, 4, decided_n - 1] {
            assert_eq!(blocks.get(height).map(|block| block.version), Some(height as u32));
        }
        assert!(blocks.held().map(|(height, block)| (height as u32, block.version)).all(|(height, version)| height == version));
        assert_eq!(blocks.held().next_back().map(|(height, _)| height), Some(decided_n - 1));
    }

    /// The raw host validator must reject invalid bytes before a semantic
    /// lookup can enqueue the missing snapshot. Check the queue directly,
    /// then compare the raw and typed paths when the context becomes available.
    #[test]
    fn raw_proposal_validation_checks_bytes_before_requesting_snapshot_context() {
        isolated_host_test("raw_proposal_validation_checks_bytes_before_requesting_snapshot_context", || {
            let _init = zebra_test::init();
            let mut fixture = HostFixture::new(0);
            let block = fixture.block(0, 1);
            let snapshot = host_pow_block(1).hash();
            assert_eq!(block.snapshot_block_hash().0, snapshot.0);
            assert!(fixture.read.known_block(snapshot).is_none());
            assert!(MISSING.lock().unwrap().requested.is_empty());

            let canonical = block.to_proposal_bytes().unwrap();
            let mut trailing = canonical.clone();
            trailing.push(0);
            let truncated = canonical[..canonical.len() - 1].to_vec();
            let mut intrinsic = block.clone();
            intrinsic.headers.last_mut().unwrap().bits = 0x217f_ffff;
            let intrinsic = intrinsic.to_proposal_bytes().unwrap();
            assert!(TFC::from_proposal_bytes(&intrinsic).is_some());

            let bad_payloads = [&trailing, &truncated, &intrinsic];
            let reject = (TMStatus::Fail, TMStatusReason::None);
            for payload in bad_payloads {
                let before = MISSING.lock().unwrap().requested.clone();
                assert_eq!(validate_proposal_body(&fixture.runner.rules, &fixture.read, payload), reject);
                let after = MISSING.lock().unwrap().requested.clone();
                assert_eq!(after, before);
            }
            let missing = (
                TMStatus::Fail,
                TMStatusReason::NeedsBlock {
                    hash: zcash_primitives::block::BlockHash(snapshot.0),
                },
            );
            assert_eq!(validate_proposal_body(&fixture.runner.rules, &fixture.read, &canonical), missing);
            assert_eq!(
                fixture.runner.rules.validate(&BFT_CHAIN.read().unwrap(), &fixture.read, &block),
                missing,
            );
            assert_eq!(
                MISSING.lock().unwrap().requested.keys().copied().collect::<Vec<_>>(),
                [snapshot],
            );

            // Commit the missing block through the existing checkpoint writer.
            // The host fixture supplies the checked ledger/PoW premises here.
            fixture.writer.commit_checkpoint_verified(host_pow_block(1).into()).unwrap();
            assert!(fixture.read.known_block(snapshot).is_some());
            let accept = (TMStatus::Pass, TMStatusReason::None);
            assert_eq!(validate_proposal_body(&fixture.runner.rules, &fixture.read, &canonical), accept);
            assert_eq!(
                fixture.runner.rules.validate(&BFT_CHAIN.read().unwrap(), &fixture.read, &block),
                accept,
            );
            for payload in bad_payloads {
                let before = MISSING.lock().unwrap().requested.clone();
                assert_eq!(validate_proposal_body(&fixture.runner.rules, &fixture.read, payload), reject);
                let after = MISSING.lock().unwrap().requested.clone();
                assert_eq!(after, before);
            }
        });
    }

    /// The database against a model of it: appending decisions whose TFC commits to the stored
    /// certificate of its parent, to another quorum's or to other signatures of the same signers, with
    /// signatures or without, writing one again, dropping the top, citing a certificate in a PoW block
    /// and damaging a row of signatures. Every height keeps one certificate, the one its successor
    /// commits to. Signatures once stored stay, a set the TFC has another digest of is never read as
    /// its parent's, and a damaged row reads as missing until a decision writes it again.
    ///
    /// Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay one).
    #[test]
    fn each_height_keeps_the_certificate_its_successor_commits_to() {
        use rand::{Rng, RngExt, SeedableRng};
        use crate::service::finalized_state::{
            bft::CERTIFICATE_SIGNATURES,
            disk_format::{bft::CertificateKey, RawBytes},
            DiskWriteBatch, WriteDisk,
        };
        use zcash_primitives::bft::scheme::TaggedSignature;

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(seed);
        let state = bft_test_state();
        let db = &state.db;

        // Genesis has a certificate nobody signed.
        let certify = |block: &TFC, rng: &mut rand_chacha::ChaCha20Rng| {
            let mut signed = Vec::new();
            if block.height.0 != 0 {
                let first = rng.random_range(0..100usize);
                for position in first..first + rng.random_range(1..5) {
                    let mut signature = [0; 64];
                    rng.fill_bytes(&mut signature);
                    signed.push((position, TaggedSignature::ed25519(signature)));
                }
            }
            FatPointerToTFC::from_parts(block.blake3_hash(), BftHeight64::from(block.height), rng.random_range(0..3), Certificate::from_signers(signed).unwrap())
        };
        let sign_again = |pointer: &FatPointerToTFC, rng: &mut rand_chacha::ChaCha20Rng| {
            let positions: Vec<usize> = pointer.certificate.positions().collect();
            let signed = positions.into_iter().map(|position| {
                let mut signature = [0; 64];
                rng.fill_bytes(&mut signature);
                (position, TaggedSignature::ed25519(signature))
            });
            pointer.bft_info().with_certificate(Certificate::from_signers(signed).unwrap())
        };
        let some_unsigned = |mut pointer: FatPointerToTFC, rng: &mut rand_chacha::ChaCha20Rng| {
            if rng.random_range(0..3) == 0 {
                pointer.certificate = pointer.certificate.without_signatures();
            }
            pointer
        };
        // The TFCs, the certificate of each height, and the signatures: `None` where the row is damaged.
        let (mut blocks, mut rows): (Vec<TFC>, Vec<FatPointerToTFC>) = Default::default();
        let mut signatures: HashMap<[u8; 60], Option<FatPointerToTFC>> = HashMap::new();
        let keep = |signatures: &mut HashMap<[u8; 60], Option<FatPointerToTFC>>, pointer: &FatPointerToTFC, replace: bool| {
            if pointer.certificate.holds_signatures() && !pointer.certificate.is_empty() {
                if replace {
                    signatures.insert(pointer.vote_and_signers(), Some(pointer.clone()));
                } else {
                    signatures.entry(pointer.vote_and_signers()).or_insert_with(|| Some(pointer.clone()));
                }
            }
        };
        let (mut replaced, mut other_set, mut rewritten, mut dropped, mut cited, mut damaged) = (0, 0, 0, 0, 0, 0);
        for step in 0..1500 {
            let context = format!("seed {seed} step {step}");
            match rng.random_range(0..14) {
                12 if !blocks.is_empty() => {
                    let pointer = &rows[rng.random_range(rows.len().saturating_sub(4)..rows.len())];
                    let pointer = if rng.random_bool(0.5) { sign_again(pointer, &mut rng) } else { certify(blocks.last().unwrap(), &mut rng) };
                    let pointer = some_unsigned(pointer, &mut rng);
                    let mut batch = DiskWriteBatch::new();
                    batch.insert_certificate_signatures(db.db(), &pointer, false);
                    db.write_batch(batch).unwrap();
                    keep(&mut signatures, &pointer, false);
                    cited += 1;
                }
                13 if !blocks.is_empty() => {
                    let key = rows[rng.random_range(rows.len().saturating_sub(4)..rows.len())].vote_and_signers();
                    if let Some(Some(pointer)) = signatures.get(&key) {
                        let mut bytes = Vec::new();
                        pointer.certificate.write_signatures(&mut bytes).unwrap();
                        match rng.random_range(0..3) {
                            0 => bytes.truncate(rng.random_range(0..bytes.len())),
                            1 => bytes.push(rng.random()),
                            _ => bytes[0] = 0xff,
                        }
                        let mut batch = DiskWriteBatch::new();
                        batch.zs_insert(&db.db().cf_handle(CERTIFICATE_SIGNATURES).unwrap(), CertificateKey(key), RawBytes::new_raw_bytes(bytes));
                        db.write_batch(batch).unwrap();
                        signatures.insert(key, None);
                        damaged += 1;
                    }
                }
                0 if !blocks.is_empty() => {
                    let from = rng.random_range(blocks.len().saturating_sub(4)..blocks.len());
                    db.drop_bft_decisions_from(BftHeight(from as u32)).unwrap();
                    blocks.truncate(from);
                    rows.truncate(from);
                    dropped += 1;
                }
                1 | 2 if !blocks.is_empty() => {
                    let at = rng.random_range(blocks.len().saturating_sub(4)..blocks.len());
                    let own = some_unsigned(rows[at].clone(), &mut rng);
                    db.write_bft_decision(blocks[at].height, &blocks[at], &own).unwrap();
                    keep(&mut signatures, &own, true);
                    if at > 0 {
                        keep(&mut signatures, &blocks[at].previous_block_fat_ptr, true);
                    }
                    rewritten += 1;
                }
                _ => {
                    let mut block = TFC { height: BftHeight(blocks.len() as u32), previous_block_fat_ptr: FatPointerToTFC::null(), ..test_block(TFC_VERSION) };
                    rng.fill_bytes(&mut block.headers[0].nonce);
                    if let (Some(parent), Some(row)) = (blocks.last(), rows.last_mut()) {
                        let carried = match rng.random_range(0..4) {
                            0 | 1 => row.clone(),
                            2 => sign_again(row, &mut rng),
                            _ => certify(parent, &mut rng),
                        };
                        let carried = some_unsigned(carried, &mut rng);
                        replaced += usize::from(row.vote_and_signers() != carried.vote_and_signers());
                        *row = carried.clone();
                        block.previous_block_fat_ptr = carried;
                    }
                    let own = certify(&block, &mut rng);
                    db.write_bft_decision(block.height, &block, &some_unsigned(own.clone(), &mut rng)).unwrap();
                    if let Some(read) = db.certificate_with_signatures(&own.vote_and_signers()) {
                        assert_eq!(read, own, "{context}");
                        keep(&mut signatures, &own, true);
                    }
                    if !blocks.is_empty() {
                        keep(&mut signatures, &block.previous_block_fat_ptr, true);
                    }
                    blocks.push(block);
                    rows.push(own);
                }
            }

            for at in blocks.len().saturating_sub(6)..blocks.len() {
                let (height, hash) = (blocks[at].height, blocks[at].blake3_hash());
                let read = db.bft_decision(height).unwrap();
                let key = rows[at].vote_and_signers();
                let held = signatures.get(&key).cloned().flatten();
                if !rows[at].certificate.is_empty() {
                    assert_eq!(db.certificate_with_signatures(&key), held, "{context}: height {at}");
                }
                assert_eq!(read.fat_pointer, held.unwrap_or(FatPointerToTFC::from_vote_and_signers(&key)), "{context}: height {at}");

                let mut expected = blocks[at].clone();
                let parent = &mut expected.previous_block_fat_ptr;
                let held = signatures.get(&parent.vote_and_signers()).cloned().flatten();
                other_set += usize::from(held.as_ref().is_some_and(|held| !held.is_same(parent)));
                match held.filter(|held| held.is_same(parent)) {
                    Some(held) => *parent = held,
                    None => parent.certificate = parent.certificate.without_signatures(),
                }
                assert_eq!(read.block, expected, "{context}: height {at}");
                assert_eq!(read.block.blake3_hash(), hash);

                let without = db.bft_decisions(height, 1, usize::MAX, false).pop().unwrap();
                assert_eq!(without.fat_pointer, FatPointerToTFC::from_vote_and_signers(&key));
                assert_eq!(without.block.blake3_hash(), hash);

                assert!(db.bft_repair_matches(height, hash, &rows[at]), "{context}: height {at}");
                let successor = blocks.get(at + 1).map(|next| &next.previous_block_fat_ptr);
                for other in [certify(&blocks[at], &mut rng), sign_again(&rows[at], &mut rng)] {
                    let matches = successor.is_none_or(|parent| parent.is_same(&other));
                    assert_eq!(db.bft_repair_matches(height, hash, &other), matches, "{context}: height {at}");
                }
            }
            assert!(db.bft_decision(BftHeight(blocks.len() as u32)).is_none());
            assert!(!db.bft_history_from(BftHeight(blocks.len() as u32)), "{context}");
        }
        assert_eq!(db.bft_chain().len(), blocks.len());
        let counts = [replaced, other_set, rewritten, dropped, cited, damaged];
        assert!(counts.iter().all(|count| *count > 20), "seed {seed}: each case comes up often: {counts:?}");
    }

    fn hash(n: u8) -> Hash {
        Hash([n; 32])
    }

    /// The identity of a test finalizer whose only key is `key`, named after it
    /// (`tenderlink::engine::single_key_identity`).
    fn identity_of_key(key: &zcash_primitives::bft::scheme::SecretKey) -> PubKeyID {
        PubKeyID(tenderlink::engine::single_key_identity(&key.public_key()))
    }

    /// The stake of a test finalizer whose only key is `key`, with that key published as its
    /// version 0.
    fn keyed_stake(key: &zcash_primitives::bft::scheme::SecretKey, voting_power: u64) -> RosterMember {
        let hot_key = key.public_key();
        RosterMember {
            pub_key: identity_of_key(key),
            voting_power,
            hot_key: Some(zcash_primitives::bft::hot_key::PublishedHotKey { key_version: 0, hot_key }),
            ..Default::default()
        }
    }

    /// Four finalizers of equal stake, in roster order, with their keys.
    fn four_finalizers(vote_namespace: VoteNamespace) -> (Vec<zcash_primitives::bft::scheme::SecretKey>, VotingRoster) {
        let keys: Vec<zcash_primitives::bft::scheme::SecretKey> = (0..4).map(|i| test_hot_key(i + 1)).collect();
        let stakes: Vec<RosterMember> = keys.iter().map(|key| keyed_stake(key, 10)).collect();
        let roster = tenderlink_roster_for(&stakes, &HashSet::new());
        (in_roster_order(keys, &roster), VotingRoster { roster, vote_namespace })
    }

    /// `keys`, each its finalizer's only key, in the order `roster` seats their finalizers.
    fn in_roster_order(keys: Vec<zcash_primitives::bft::scheme::SecretKey>, roster: &[SortedRosterMember]) -> Vec<zcash_primitives::bft::scheme::SecretKey> {
        let mut keys: Vec<Option<zcash_primitives::bft::scheme::SecretKey>> = keys.into_iter().map(Some).collect();
        roster
            .iter()
            .map(|member| {
                let i = keys.iter().position(|key| key.as_ref().is_some_and(|key| identity_of_key(key) == member.pub_key)).unwrap();
                keys[i].take().unwrap()
            })
            .collect()
    }

    /// The signature `key`'s finalizer makes over the 44-byte `template` under `namespace`. Hot
    /// keys sign deterministically, so each vote is signed once and kept.
    fn signature_over(template: [u8; zcash_primitives::bft::BFT_INFO_SIZE], key: &zcash_primitives::bft::scheme::SecretKey, namespace: &VoteNamespace) -> zcash_primitives::bft::scheme::TaggedSignature {
        static SIGNED: std::sync::Mutex<std::collections::BTreeMap<Vec<u8>, zcash_primitives::bft::scheme::TaggedSignature>> =
            std::sync::Mutex::new(std::collections::BTreeMap::new());
        let mut signed = identity_of_key(key).0.to_vec();
        signed.extend_from_slice(&template);
        signed.extend_from_slice(&namespace.0);
        SIGNED
            .lock()
            .unwrap()
            .entry(signed)
            .or_insert_with_key(|signed| (&key.sign(zcash_primitives::bft::VOTE_SIGNATURE_CONTEXT, signed).unwrap()).into())
            .clone()
    }

    /// A certificate over the 44-byte `template`, signed under `namespace` by `signers`: strictly
    /// increasing indices into `keys`, which are in roster order, so each is its signer's roster
    /// position.
    fn certificate(template: [u8; zcash_primitives::bft::BFT_INFO_SIZE], keys: &[zcash_primitives::bft::scheme::SecretKey], signers: &[usize], namespace: &VoteNamespace) -> FatPointerToTFC {
        let signed = signers.iter().map(|&i| (i, signature_over(template, &keys[i], namespace)));
        FatPointerToTFC { vote_for_block_without_finalizer_public_key: template, certificate: Certificate::from_signers(signed).unwrap() }
    }

    fn template(height: u64, round_bits: u32) -> [u8; zcash_primitives::bft::BFT_INFO_SIZE] {
        let mut template = [7u8; zcash_primitives::bft::BFT_INFO_SIZE];
        template[32..40].copy_from_slice(&height.to_le_bytes());
        template[40..44].copy_from_slice(&round_bits.to_le_bytes());
        template
    }

    /// The history leaf of a cited TFC takes signers only from the voting roster of the TFC's
    /// height: a pointer with a signer at the roster's last position gives a leaf, and the same
    /// pointer with one more signer, at the position the roster's length names, gives none.
    #[test]
    fn history_leaf_refuses_a_signer_at_the_roster_length() {
        let height = BftHeight64(5);
        let namespace = namespace_for_bft_height(&[], height);
        let (keys, voting) = four_finalizers(namespace);
        let len = voting.roster.len();
        let good = template(height.0, 2 | 0x8000_0000);
        let mut chain = BftChain::new();
        let last = certificate(good, &keys, &[0, 1, len - 1], &namespace);
        chain.hash_to_height.insert(last.points_at_block_hash(), height);
        let voting = Arc::new(voting);
        chain.voting_rosters = vec![voting.clone(); height.index() + 1];

        assert!(chain.history_leaf(&last).is_some(), "a signer at position {} of {len}", len - 1);
        let mut past = last.clone();
        let mut signed: Vec<_> = past.certificate.iter().map(|(i, signature)| (i, signature.clone())).collect();
        signed.push((len, signature_over(good, &test_hot_key(9), &namespace)));
        past.certificate = Certificate::from_signers(signed).unwrap();
        assert!(chain.history_leaf(&past).is_none(), "a signer at position {len} of {len}");
    }

    /// Every way a certificate can fail, each alone on an otherwise valid one, where the quorum is
    /// three of four.
    #[test]
    fn certificate_is_valid_refuses_each_defect_alone() {
        let namespace = VoteNamespace([31; 32]);
        let (keys, voting) = four_finalizers(namespace);
        let good = template(5, 2 | 0x8000_0000);
        assert!(certificate_is_valid(&certificate(good, &keys, &[0, 1, 2], &namespace), BftHeight64(5), &voting));
        assert!(certificate_is_valid(&certificate(good, &keys, &[0, 1, 2, 3], &namespace), BftHeight64(5), &voting));

        // A fifth signer, at position 4 of a four-member roster: a bit past the roster's end.
        let stranger = test_hot_key(9);
        let mut past_the_roster = certificate(good, &keys, &[0, 1, 2], &namespace);
        let mut signed: Vec<_> = past_the_roster.certificate.iter().map(|(i, signature)| (i, signature.clone())).collect();
        let mut at_the_last_bit = past_the_roster.clone();
        let mut signed_last = signed.clone();
        signed.push((4, signature_over(good, &stranger, &namespace)));
        past_the_roster.certificate = Certificate::from_signers(signed).unwrap();
        // The bitmap's last bit, 127, far past the roster.
        signed_last.push((127, signature_over(good, &stranger, &namespace)));
        at_the_last_bit.certificate = Certificate::from_signers(signed_last).unwrap();
        let mut bad_signature = certificate(good, &keys, &[0, 1, 2], &namespace);
        let mut signatures = bad_signature.certificate.signatures().to_vec();
        signatures[1].body_mut()[0] ^= 1;
        bad_signature.certificate = Certificate::from_parts(*bad_signature.certificate.signer_bitmap(), signatures).unwrap();
        // The same bits with two signatures swapped: each names the other's signer.
        let mut swapped = certificate(good, &keys, &[0, 1, 2], &namespace);
        let mut signatures = swapped.certificate.signatures().to_vec();
        signatures.swap(0, 1);
        swapped.certificate = Certificate::from_parts(*swapped.certificate.signer_bitmap(), signatures).unwrap();
        let mut other_round = certificate(good, &keys, &[0, 1, 2], &namespace);
        other_round.vote_for_block_without_finalizer_public_key[40] ^= 1;

        let cases: [(&str, FatPointerToTFC); 10] = [
            ("no signatures", certificate(good, &keys, &[], &namespace)),
            ("a bit past the roster's end", past_the_roster),
            ("the bitmap's last bit", at_the_last_bit),
            ("signatures under each other's bits", swapped),
            ("stake below the quorum", certificate(good, &keys, &[0, 1], &namespace)),
            ("the wrong height", certificate(template(6, 2 | 0x8000_0000), &keys, &[0, 1, 2], &namespace)),
            ("the commit bit clear", certificate(template(5, 2), &keys, &[0, 1, 2], &namespace)),
            ("a bad signature", bad_signature),
            ("a round other than the one signed", other_round),
            ("another namespace", certificate(good, &keys, &[0, 1, 2], &VoteNamespace::NIL)),
        ];
        for (defect, fat_pointer) in cases {
            assert!(!certificate_is_valid(&fat_pointer, BftHeight64(5), &voting), "accepted a certificate with {defect}");
        }
    }

    /// `names_parents_tfc_by_another_certificate` over random pairs of pointers on random rosters
    /// (one to twelve members, random keys and stakes, with and without a namespace): certificates
    /// over a few TFCs, heights and rounds, by random signer sets, and the null pointer. A child is mostly
    /// derived from its parent: the same bytes, the same TFC signed again by another valid quorum
    /// or at another round, or a bit changed anywhere. The predicate must hold exactly when the two
    /// name one TFC and their serialized bytes before the signatures differ, so another TFC, an
    /// identical pointer and a changed signature never trip it.
    ///
    /// Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay one).
    #[test]
    fn a_child_naming_its_parents_tfc_must_carry_its_parents_vote_and_signers() {
        use rand::{Rng, RngExt, SeedableRng};
        use rand_chacha::ChaCha20Rng;

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        let [mut identical, mut other_signatures, mut other_quorum, mut other_round, mut mangled, mut other_tfc, mut null_pair] = [0; 7];

        // A BLINCS key takes tens of milliseconds to make and milliseconds to sign, so every roster
        // draws from the run's twelve keys and three namespaces, and `signature_over` signs each
        // vote once.
        let mut pool: Vec<zcash_primitives::bft::scheme::SecretKey> = (0..12)
            .map(|_| {
                zcash_primitives::bft::scheme::SecretKey::derive(zcash_primitives::bft::hot_key::NODE_HOT_KEY_SCHEME, &rng.random::<[u8; 32]>(), 0)
                    .expect("a hot key derives from any seed")
            })
            .collect();
        let namespaces = [VoteNamespace::NIL, VoteNamespace(rng.random()), VoteNamespace(rng.random())];

        for _ in 0..200 {
            let namespace = namespaces[rng.random_range(0..namespaces.len())];
            let n = rng.random_range(1..=12);
            let keys: Vec<zcash_primitives::bft::scheme::SecretKey> = (0..n).map(|_| pool.swap_remove(rng.random_range(0..pool.len()))).collect();
            let stakes: Vec<RosterMember> = keys.iter().map(|key| keyed_stake(key, rng.random_range(1..=1_000))).collect();
            let roster = tenderlink_roster_for(&stakes, &HashSet::new());
            let keys = in_roster_order(keys, &roster);
            let total: u64 = roster.iter().map(|member| member.stake).sum();
            let threshold = tenderlink::decision_threshold(total);
            let voting = VotingRoster { roster, vote_namespace: namespace };

            // Roster-ordered signers with a quorum of stake when `quorum`, else any signers. A
            // certificate names its signers by a bitmap, so they have no other order.
            let random_signers = |rng: &mut ChaCha20Rng, quorum: bool| -> Vec<usize> {
                loop {
                    let signers: Vec<usize> = (0..n).filter(|_| rng.random_bool(0.7)).collect();
                    if !quorum {
                        return signers;
                    }
                    if signers.iter().map(|&i| voting.roster[i].stake).sum::<u64>() >= threshold {
                        return signers;
                    }
                }
            };
            let random_pointer = |rng: &mut ChaCha20Rng, tfc: u8, quorum: bool| -> FatPointerToTFC {
                if tfc == 0 {
                    return FatPointerToTFC::null();
                }
                let height = if quorum { 1 } else { rng.random_range(0..4) };
                let mut template = template(height, rng.random_range(0..4u32) | 0x8000_0000);
                template[..32].fill(tfc);
                certificate(template, &keys, &random_signers(rng, quorum), &namespace)
            };

            for _ in 0..50 {
                let parent_tfc = if rng.random_bool(0.1) { 0 } else { rng.random_range(1..=3u8) };
                let quorum = rng.random_bool(0.7);
                let parent = random_pointer(&mut rng, parent_tfc, quorum);
                let child = match rng.random_range(0..6) {
                    0 | 1 => parent.clone(),
                    2 if parent_tfc != 0 => {
                        let mut template = parent.vote_for_block_without_finalizer_public_key;
                        if rng.random_bool(0.5) {
                            let round = u32::from_le_bytes(template[40..44].try_into().unwrap()) ^ (1 + rng.random_range(0..3u32));
                            template[40..44].copy_from_slice(&round.to_le_bytes());
                            let signers: Vec<usize> = parent.certificate.positions().collect();
                            certificate(template, &keys, &signers, &namespace)
                        } else {
                            certificate(template, &keys, &random_signers(&mut rng, quorum), &namespace)
                        }
                    }
                    3 => {
                        let mut bytes = parent.to_bytes();
                        let at = rng.random_range(0..bytes.len());
                        bytes[at] ^= 1 << rng.random_range(0..8);
                        FatPointerToTFC::try_from_bytes(&bytes).unwrap_or_else(|| parent.clone())
                    }
                    _ => {
                        let tfc = rng.random_range(0..=3u8);
                        random_pointer(&mut rng, tfc, quorum)
                    }
                };

                let same_tfc = child.points_at_block_hash() == parent.points_at_block_hash();
                let same_bytes = child.to_bytes()[..60] == parent.to_bytes()[..60];
                let rejected = names_parents_tfc_by_another_certificate(&parent, &child);
                assert_eq!(rejected, same_tfc && !same_bytes, "seed {seed}: parent {parent:?}, child {child:?}");
                assert!(!names_parents_tfc_by_another_certificate(&child, &child), "seed {seed}: a pointer differs from itself");

                let both_valid = certificate_is_valid(&parent, BftHeight64(1), &voting) && certificate_is_valid(&child, BftHeight64(1), &voting);
                let same_vote = child.vote_for_block_without_finalizer_public_key == parent.vote_for_block_without_finalizer_public_key;
                match (same_tfc, same_bytes) {
                    _ if parent_tfc == 0 && child == FatPointerToTFC::null() => null_pair += 1,
                    (true, true) if child != parent => other_signatures += 1,
                    (true, true) => identical += 1,
                    (true, false) if both_valid && same_vote => other_quorum += 1,
                    (true, false) if both_valid => other_round += 1,
                    (true, false) => mangled += 1,
                    (false, _) => other_tfc += 1,
                }
            }
            pool.extend(keys);
        }
        eprintln!("identical {identical}, other signatures {other_signatures}, another valid quorum {other_quorum}, another valid round {other_round}, other bytes {mangled}, another TFC {other_tfc}, both null {null_pair}");
        assert!(
            identical > 1_500 && other_signatures > 500 && other_quorum > 150 && other_round > 300 && mangled > 100 && other_tfc > 1_000 && null_pair > 50,
            "seed {seed}: too few cases reached every path"
        );
    }

    /// The quorum is nine of twelve: more than two thirds, which eight of twelve only equals.
    #[test]
    fn certificate_is_valid_needs_more_than_two_thirds() {
        let keys: Vec<zcash_primitives::bft::scheme::SecretKey> = (0..12).map(|i| test_hot_key(i + 1)).collect();
        let stakes: Vec<RosterMember> = keys.iter().map(|key| keyed_stake(key, 1)).collect();
        let roster = tenderlink_roster_for(&stakes, &HashSet::new());
        let keys = in_roster_order(keys, &roster);
        let good = template(3, 0x8000_0000);
        for (signers, valid) in [(7, false), (8, false), (9, true)] {
            let voting = VotingRoster { roster: roster.clone(), vote_namespace: VoteNamespace::NIL };
            let signers: Vec<usize> = (0..signers).collect();
            assert_eq!(
                certificate_is_valid(&certificate(good, &keys, &signers, &VoteNamespace::NIL), BftHeight64(3), &voting),
                valid,
                "{} of 12", signers.len(),
            );
        }
    }

    /// The roster builder names every member's published hot key, and a member with none has no
    /// seat.
    #[test]
    fn roster_names_each_hot_key_and_seats_no_keyless_member() {
        use zcash_primitives::bft::{hot_key::{PublishedHotKey, NODE_HOT_KEY_SCHEME}, scheme::SecretKey};
        let published = PublishedHotKey { key_version: 3, hot_key: SecretKey::derive(NODE_HOT_KEY_SCHEME, &[9; 32], 3).unwrap().public_key() };
        let stakes = [
            RosterMember { pub_key: PubKeyID([1; 32]), voting_power: 2, hot_key: Some(published.clone()), ..Default::default() },
            RosterMember { pub_key: PubKeyID([2; 32]), voting_power: 1, ..Default::default() },
        ];
        let roster = tenderlink_roster_for(&stakes, &HashSet::new());
        assert_eq!(roster.len(), 1);
        assert_eq!(roster[0].pub_key, PubKeyID([1; 32]));
        assert_eq!((roster[0].hot_key.clone(), roster[0].key_version), (published.hot_key, 3));
    }

    #[test]
    fn vr5_empty_roster_blocks_external_decisions() {
        isolated_host_test("vr5_empty_roster_blocks_external_decisions", || {
            let _init = zebra_test::init();
            for source in [Source::Fetched, Source::Imported { require_certificate: true }] {
                let mut fixture = HostFixture::new(1);
                fixture.aggregate(0, Some(Vec::new()));
                let genesis = fixture.decision(0, 0);
                assert!(matches!(fixture.store(Source::Tenderlink, &genesis), Ok(Stored::Decided)));
                let next = fixture.block(1, 1);
                let pointer = FatPointerToTFC::from_parts(next.blake3_hash(), BftHeight64(1), 0, Certificate::EMPTY);
                let refusal = fixture.store(source, &(next, pointer)).err().expect("an empty roster has no quorum");
                assert!(refusal.why.contains("no stake"), "{source:?}: {}", refusal.why);
                assert_eq!(decided_len(), 1);
            }
        });
    }

    #[test]
    fn vr5_empty_roster_accepts_only_genesis() {
        let nil = VotingRoster { roster: Vec::new(), vote_namespace: VoteNamespace::NIL };
        for height in [0, 1, 2] {
            let h = BftHeight64(height);
            let pointer = FatPointerToTFC::from_parts(TFCHash([7; 32]), h, 0, Certificate::EMPTY);
            assert_eq!(certificate_is_valid(&pointer, h, &nil), height == 0, "BFT height {height}");
        }
    }

    /// The nil roster decides only genesis: no signatures, round 0, commit bit set.
    #[test]
    fn certificate_is_valid_takes_only_an_empty_round_0_certificate_from_the_nil_roster() {
        let nil = VotingRoster { roster: Vec::new(), vote_namespace: VoteNamespace::NIL };
        let genesis = FatPointerToTFC::from_parts(TFCHash([7; 32]), BftHeight64(0), 0, Certificate::EMPTY);
        assert!(certificate_is_valid(&genesis, BftHeight64(0), &nil));
        assert!(!certificate_is_valid(&FatPointerToTFC::from_parts(TFCHash([7; 32]), BftHeight64(0), 1, Certificate::EMPTY), BftHeight64(0), &nil));
        let (keys, _) = four_finalizers(VoteNamespace::NIL);
        assert!(!certificate_is_valid(&certificate(template(0, 0x8000_0000), &keys, &[0], &VoteNamespace::NIL), BftHeight64(0), &nil));
    }

    #[test]
    fn missing_pow_blocks_expire_unless_asked_for_again_and_stay_under_the_cap() {
        let start = std::time::Instant::now();
        let mut missing = HashMap::new();
        note_missing_pow_block(&mut missing, hash(1), start);
        note_missing_pow_block(&mut missing, hash(2), start);

        // Hash 1 is asked for again just before the window closes; hash 2 is not.
        let refreshed = start + MISSING_POW_BLOCK_FRESHNESS - std::time::Duration::from_millis(1);
        note_missing_pow_block(&mut missing, hash(1), refreshed);
        retain_missing_pow_blocks(&mut missing, start + MISSING_POW_BLOCK_FRESHNESS, |_| false);
        assert_eq!(missing.keys().copied().collect::<Vec<_>>(), vec![hash(1)]);

        // A known block leaves at once, fresh or not.
        retain_missing_pow_blocks(&mut missing, refreshed, |known| known == hash(1));
        assert!(missing.is_empty());

        // Past the cap the least recently asked-for goes, never the hash just asked for, even
        // when every entry was asked for at the same instant.
        for n in 0..=u8::try_from(MAX_MISSING_POW_BLOCKS).expect("the cap fits in a byte") {
            note_missing_pow_block(&mut missing, hash(n), start + std::time::Duration::from_secs(u64::from(n)));
        }
        assert_eq!(missing.len(), MAX_MISSING_POW_BLOCKS);
        assert!(!missing.contains_key(&hash(0)));
        let mut same_instant = HashMap::new();
        for n in 0..100 {
            note_missing_pow_block(&mut same_instant, hash(n), start);
            assert!(same_instant.contains_key(&hash(n)));
            assert!(same_instant.len() <= MAX_MISSING_POW_BLOCKS);
        }
    }

    fn time(seconds: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(seconds, 0).expect("test times are in range")
    }

    fn header(previous_block_hash: Hash, seconds: i64, difficulty_threshold: CompactDifficulty) -> Header {
        Header {
            version: 5,
            previous_block_hash,
            merkle_root: zebra_chain::block::merkle::Root([0; 32]),
            commitment_bytes: zebra_chain::fmt::HexDebug([0; 32]),
            time: time(seconds),
            difficulty_threshold,
            nonce: zebra_chain::fmt::HexDebug([0; 32]),
            solution: zebra_chain::work::equihash::Solution::for_proposal(),
        }
    }

    /// A block id that names its branch and height, so a context can be read back as positions.
    fn block_id(branch: u8, height: u32) -> Hash {
        let mut bytes = [0; 32];
        bytes[0] = branch;
        bytes[1..5].copy_from_slice(&height.to_le_bytes());
        Hash(bytes)
    }

    /// Each block's time encodes its branch and height, and its nBits its height alone.
    fn branch_time(branch: u8, height: u32) -> i64 {
        1_000_000 + i64::from(height) * 1_000 + i64::from(branch)
    }

    /// `best_chain_depth` against a walk of parent links, over random trees of blocks. Each case
    /// grows a tree whose blocks mostly extend recent ones, so it holds long chains that fork at
    /// every depth, then asks about pairs of tip and snapshot: a snapshot at every depth of the
    /// tip's chain, the tip itself, one on another branch, one the state does not hold, and a
    /// state with no tip. The state answers as `ReadStateService::is_ancestor_of` does, with
    /// nothing about a block it has never seen.
    ///
    /// Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay one).
    #[test]
    fn a_snapshot_is_as_deep_as_the_blocks_above_it_in_the_best_chain() {
        use rand::{Rng, RngExt, SeedableRng};
        use rand_chacha::ChaCha20Rng;

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        let id = |block: usize| block_id(0, block as u32);
        let (mut in_chain, mut is_tip, mut off_chain, mut not_held, mut no_tip) = (0, 0, 0, 0, 0);

        for _ in 0..2_000 {
            // Block 0 is the root, and every other block's parent comes before it.
            let n = rng.random_range(1..=60);
            let mut parent = vec![usize::MAX];
            let mut height = vec![0u32];
            for block in 1..n {
                let near = block - 1 - rng.random_range(0..block.min(3));
                let p = if rng.random_bool(0.8) { near } else { rng.random_range(0..block) };
                parent.push(p);
                height.push(height[p] + 1);
            }
            let held = |hash: Hash| (0..n).find(|&block| id(block) == hash);
            let blocks_above = |ancestor: usize, descendant: usize| {
                let (mut at, mut steps) = (descendant, 0u64);
                while at != ancestor {
                    if at == 0 {
                        return None;
                    }
                    at = parent[at];
                    steps += 1;
                }
                Some(steps)
            };

            for _ in 0..20 {
                let tip = (!rng.random_bool(0.05)).then(|| rng.random_range(0..n));
                let snapshot = match tip {
                    _ if rng.random_bool(0.1) => n + rng.random_range(0..5),
                    Some(tip) if rng.random_bool(0.6) => {
                        let mut at = tip;
                        for _ in 0..rng.random_range(0..=height[tip]) {
                            at = parent[at];
                        }
                        at
                    }
                    _ => rng.random_range(0..n),
                };
                let depth = best_chain_depth(
                    id(snapshot),
                    tip.map(|tip| (Height(height[tip]), id(tip))),
                    |hash| held(hash).map(|block| Height(height[block])),
                    |ancestor, descendant| Some(blocks_above(held(ancestor)?, held(descendant)?).is_some()),
                );
                let expected = match tip {
                    Some(tip) if snapshot < n => blocks_above(snapshot, tip),
                    _ => None,
                };
                assert_eq!(depth, expected, "seed {seed}: parents {parent:?}, tip {tip:?}, snapshot {snapshot}");
                match (tip, expected) {
                    (None, _) => no_tip += 1,
                    (_, Some(0)) => is_tip += 1,
                    (_, Some(_)) => in_chain += 1,
                    (_, None) if snapshot >= n => not_held += 1,
                    (_, None) => off_chain += 1,
                }
            }
        }
        eprintln!("in the tip's chain {in_chain}, the tip {is_tip}, off it {off_chain}, not held {not_held}, no tip {no_tip}");
        assert!(in_chain > 5_000 && is_tip > 500 && off_chain > 500 && not_held > 500 && no_tip > 500, "seed {seed}: too few cases reached every path");
    }

    #[test]
    fn difficulty_context_follows_the_snapshot_across_a_side_chain() {
        // Branch 1 is the finalized prefix and best chain, heights 0 to 140. Branch 2 is a side
        // chain forking above height 130, heights 131 to 135.
        let mut held: HashMap<Hash, Arc<Header>> = HashMap::new();
        let mut add = |branch: u8, height: u32, parent: Hash| {
            let bits = CompactDifficulty(0x1f00_0000 + height);
            held.insert(block_id(branch, height), Arc::new(header(parent, branch_time(branch, height), bits)));
        };
        add(1, 0, zebra_chain::parameters::GENESIS_PREVIOUS_BLOCK_HASH);
        for height in 1..=140 {
            add(1, height, block_id(1, height - 1));
        }
        add(2, 131, block_id(1, 130));
        for height in 132..=135 {
            add(2, height, block_id(2, height - 1));
        }
        let entry = |branch: u8, height: u32| (CompactDifficulty(0x1f00_0000 + height), time(branch_time(branch, height)));

        // The context above side-chain block 135 is that block and its 112 ancestors on its own
        // chain: 135 to 131 on the side chain, then 130 down to 23 below the fork.
        let context = difficulty_context_above(block_id(2, 135), Height(135), |hash| held.get(&hash).cloned());
        let expected: Vec<_> = (131..=135).rev().map(|h| entry(2, h)).chain((23..=130).rev().map(|h| entry(1, h))).collect();
        assert_eq!(context.len(), MAX_POW_ADJUSTMENT_BLOCK_SPAN);
        assert_eq!(context.into_iter().collect::<Vec<_>>(), expected);

        // Near genesis the context is shorter and ends at genesis, without asking for its parent.
        let mut asked = Vec::new();
        let context = difficulty_context_above(block_id(1, 5), Height(5), |hash| {
            asked.push(hash);
            held.get(&hash).cloned()
        });
        assert_eq!(context.into_iter().collect::<Vec<_>>(), (0..=5).rev().map(|h| entry(1, h)).collect::<Vec<_>>());
        assert_eq!(asked.last(), Some(&block_id(1, 0)));
    }

    #[test]
    fn carried_headers_must_carry_the_difficulty_their_position_requires() {
        use zebra_chain::work::difficulty::ParameterDifficulty as _;

        // The history runs at the target spacing with nBits well below PoWLimit.
        let network = Network::new_default_testnet();
        let snapshot_height = Height(1_000);
        let spacing = zebra_chain::parameters::NetworkUpgrade::target_spacing_for_height(&network, snapshot_height).num_seconds();
        let pow_limit = network.target_difficulty_limit().to_compact();
        let history_bits = (network.target_difficulty_limit() / 1_000u64).to_compact();
        let snapshot_time = 2_000_000_000;
        let context: VecDeque<_> = (0..MAX_POW_ADJUSTMENT_BLOCK_SPAN)
            .map(|depth| (history_bits, time(snapshot_time - spacing * i64::try_from(depth).expect("depth is small"))))
            .collect();

        let required = |context: &VecDeque<(CompactDifficulty, DateTime<Utc>)>, previous: Height, seconds: i64| {
            AdjustedDifficulty::new_from_header_time(time(seconds), previous, &network, context.iter().copied())
                .expected_difficulty_threshold()
        };
        let first_time = snapshot_time + spacing;
        let first_bits = required(&context, snapshot_height, first_time);
        assert_ne!(first_bits, pow_limit, "the scenario needs a required difficulty above PoWLimit");
        let first = header(block_id(1, 1_000), first_time, first_bits);
        let mut after_first = context.clone();
        after_first.push_front((first_bits, first.time));
        let second_time = first_time + spacing;
        let second_bits = required(&after_first, Height(1_001), second_time);
        let second = header(first.hash(), second_time, second_bits);

        let tail = |headers: &[&Header]| headers.iter().map(|h| bc_hdr_to_lrz(h)).collect::<Vec<_>>();
        let check = |headers: &[&Header]| headers_meet_required_difficulty(&network, snapshot_height, context.clone(), &tail(headers));

        assert_eq!(check(&[&first, &second]), Ok(()));

        // The same positions declaring PoWLimit, as a forged tail does.
        let forged_first = header(block_id(1, 1_000), first_time, pow_limit);
        let err = check(&[&forged_first]).expect_err("a PoWLimit header where the chain requires more is refused");
        assert!(err.starts_with("carried header 0 at height 1001"), "{err}");
        let forged_second = header(first.hash(), second_time, pow_limit);
        let err = check(&[&first, &forged_second]).expect_err("the second header is checked against a context holding the first");
        assert!(err.starts_with("carried header 1 at height 1002"), "{err}");

        // A time at or below the median-time-past is refused whatever it declares.
        let early_time = snapshot_time - spacing * 20;
        let early = header(block_id(1, 1_000), early_time, required(&context, snapshot_height, early_time));
        assert!(check(&[&early]).is_err());
    }

    /// `recover_from_changed_slashforks` through random lives of one finalizer, on a real database
    /// and real signing images. Between restarts its slash fork rules gain, lose or edit a rule
    /// (some at a decided height, some above the chain, some for proof of work alone) or go back
    /// to an earlier set, it loses its state, its image, images set aside or the floor file, and a
    /// proof-of-work block cites a TFC. It starts with a journal the image holds none of, with an
    /// image a passing error keeps it from reading, or with a stored decision missing or damaged.
    /// While it runs it signs, decides, parks a decision, sees conflicting certificates and drops
    /// BFT. Some recoveries crash with the image moved, or only its journal, or neither, and the
    /// decisions still there.
    ///
    /// Held throughout: the key never signs a height twice under one vote namespace, though only
    /// `SigningImage::open_at` holds it back; decisions
    /// below the first height that differs are never touched, and those from there up go together
    /// or, where one is cited, stay together; every image taken is kept as it was; a second run
    /// changes nothing; and a key whose rules changed once, with nothing lost, can sign the height
    /// that is decided again.
    ///
    /// A lost image is modelled as the node treats it: the key signs once its chain has passed what
    /// its peers had decided.
    ///
    /// Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay one).
    #[test]
    fn changed_slashforks_take_back_only_the_state_made_under_other_rules() {
        use super::super::signing_image::{
            exists, last_signed, tear_last_replacement, SigningImageFile, ASIDE_PREFIX, FLOOR_FILE_NAME, IMAGE_FILE_NAME, JOURNAL_FILE_NAME,
        };
        use crate::service::finalized_state::{
            bft::BFT_BLOCK_BY_HEIGHT,
            disk_format::RawBytes,
            TypedColumnFamily,
        };
        use rand::{Rng, RngExt, SeedableRng};
        use rand_chacha::ChaCha20Rng;
        use std::collections::{BTreeMap, BTreeSet};
        use std::path::Path;
        use tenderlink::engine::{
            durable::{DurableStore, Limits},
            Config as EngineConfig, Engine, Frame, Group, HotKeys, Member, Proposal, Sink, Storage, Target, Timeouts,
        };

        const LIMITS: Limits = Limits { max_members: 4, max_body: 128 };

        struct Quiet;
        impl Sink for Quiet {
            fn send(&mut self, _: Target, _: Frame<'_>) {}
            fn decided(&mut self, _: BftHeight64, _: Proposal<'_>, _: Group<'_>) {}
        }

        /// Brings the image in `file` to `height`, as tenderlink does before it signs there.
        fn enter(file: SigningImageFile, height: BftHeight64, namespace: [u8; 32]) {
            let keys = HotKeys::single(test_signing_key());
            let config = EngineConfig::new(
                namespace,
                vec![Member::single(test_signing_key().public_key(), 1)],
                LIMITS.max_body,
                10,
                Timeouts { propose: 30, prevote: 5, precommit: 10, inc_propose: 3, inc_prevote: 1, inc_precommit: 2 },
            )
            .unwrap();
            let store = DurableStore::open_buffered(file, LIMITS).unwrap();
            let engine = if store.descriptor().is_some() {
                Engine::recover(store, keys, &mut Quiet)
            } else {
                Engine::boot(store, keys, config.clone())
            };
            assert!(engine.unwrap().init(&config, height, 1, &mut Quiet).unwrap(), "the image is at {height} or above");
        }

        // The schedule is in the order of the proof-of-work heights, along which real certificate
        // heights never decrease.
        fn random_rule(rng: &mut ChaCha20Rng) -> SlashForkConfig {
            let (certificate_height, pow_height) = if rng.random_range(0..8) == 0 {
                (SlashForkConfig::NEVER, rng.random_range(1..2000u64))
            } else {
                let height = rng.random_range(0..16u64);
                (BftHeight64(height), height * 100 + rng.random_range(1..100u64))
            };
            SlashForkConfig {
                pow_activation_height: BlockHeight64(pow_height),
                bft_certificate_height: certificate_height,
                terminated_finalizers: vec![PubKeyID([rng.random_range(1..4u8); 32])],
            }
        }
        fn change_rules(rules: &mut Vec<SlashForkConfig>, past: &[Vec<SlashForkConfig>], rng: &mut ChaCha20Rng) {
            match rng.random_range(0..5) {
                0 if !rules.is_empty() => {
                    let i = rng.random_range(0..rules.len());
                    rules.remove(i);
                }
                1 if !rules.is_empty() => {
                    let i = rng.random_range(0..rules.len());
                    rules[i] = random_rule(rng);
                }
                2 if !past.is_empty() => *rules = past[rng.random_range(0..past.len())].clone(),
                _ => rules.push(random_rule(rng)),
            }
            rules.sort_by_key(|hf| hf.pow_activation_height);
            rules.dedup();
        }
        fn scheduled(rules: &[SlashForkConfig], height: u32) -> Vec<SlashForkConfig> {
            rules.iter().filter(|hf| hf.bft_certificate_height.0 == u64::from(height)).cloned().collect()
        }
        fn random_block(parent: Option<&TFC>, rules: &[SlashForkConfig], rng: &mut ChaCha20Rng) -> TFC {
            let height = parent.map_or(0, |parent| parent.height.0 + 1);
            let previous_block_fat_ptr = parent.map_or_else(FatPointerToTFC::null, pointer_to);
            let mut block = TFC { height: BftHeight(height), previous_block_fat_ptr, slashforks: scheduled(rules, height), ..test_block(TFC_VERSION) };
            rng.fill_bytes(&mut block.headers[0].nonce);
            block
        }
        /// The one certificate these tests give `block`.
        fn pointer_to(block: &TFC) -> FatPointerToTFC {
            let hash = block.blake3_hash();
            let signed = (block.height.0 != 0).then(|| (0, zcash_primitives::bft::scheme::TaggedSignature::ed25519([hash.0[0]; 64])));
            FatPointerToTFC::from_parts(hash, BftHeight64::from(block.height), 0, Certificate::from_signers(signed).unwrap())
        }

        /// What the database holds, or should.
        #[derive(Clone, Default, Debug, PartialEq)]
        struct Held {
            decided: Vec<TFC>,
            parked: Option<TFC>,
            dropped: bool,
            conflicts: BTreeSet<(u32, [u8; 32])>,
        }
        fn held(db: &ZebraDb) -> Held {
            Held {
                decided: db.bft_chain().into_iter().map(|decision| decision.block).collect(),
                parked: db.bft_pending_decision().map(|decision| decision.block),
                dropped: db.crosslink_bft_dropped().is_some(),
                conflicts: db.bft_conflicting_certificates().into_iter().map(|(height, other, _)| (height.0, other.0)).collect(),
            }
        }
        fn write_conflict(db: &ZebraDb, block: &TFC, other: [u8; 32]) {
            db.write_bft_conflicting_certificate(block.height, TFCHash(other), &pointer_to(block)).unwrap();
        }
        fn files_set_aside(dir: &Path) -> BTreeMap<String, Vec<u8>> {
            std::fs::read_dir(dir).unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| name.starts_with(ASIDE_PREFIX))
                .map(|name| { let bytes = std::fs::read(dir.join(&name)).unwrap(); (name, bytes) })
                .collect()
        }
        /// Deletes or garbles the row of the TFC stored at `height`.
        fn damage_decision(db: &ZebraDb, height: BftHeight, delete: bool) {
            let batch = TypedColumnFamily::<BftHeight, RawBytes>::new(db.db(), BFT_BLOCK_BY_HEIGHT).unwrap().new_batch_for_writing();
            let batch = if delete { batch.zs_delete(&height) } else { batch.zs_insert(&height, &RawBytes::new_raw_bytes(vec![0])) };
            batch.write_batch().unwrap();
        }

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let cases: u64 = std::env::var("CROSSLINK_FUZZ_CASES").ok().and_then(|s| s.parse().ok()).unwrap_or(96);
        let key = HotKeys::single(test_signing_key()).identity();
        let namespace_at = |rules: &[SlashForkConfig], height: BftHeight64| namespace_for_bft_height(rules, height).0;

        let (mut taken_back, mut refused_as_cited, mut set_aside_count, mut rejoined) = (0, 0, 0, 0);
        let (mut crashes, mut held_back, mut signed_again, mut checked_can_sign) = (0, 0, 0, 0);
        let (mut asides_lost, mut floors_lost, mut torn, mut unreadable_images, mut damaged_decisions) = (0, 0, 0, 0, 0);
        for case in 0..cases {
            let mut rng = ChaCha20Rng::seed_from_u64(seed ^ case.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let state = bft_test_state();
            let db = &state.db;
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(IMAGE_FILE_NAME);
            let journal_path = dir.path().join(JOURNAL_FILE_NAME);
            let floor_path = dir.path().join(FLOOR_FILE_NAME);
            let signing_image = SigningImage { path: &path, key, limits: LIMITS };

            let mut rules: Vec<SlashForkConfig> = Vec::new();
            let mut past: Vec<Vec<SlashForkConfig>> = Vec::new();
            let mut model = Held::default();
            // Every height the key signed at, with the namespace it signed under.
            let mut signed: BTreeSet<(BftHeight64, [u8; 32])> = BTreeSet::new();
            let mut image: Option<(BftHeight64, [u8; 32])> = None;
            let mut image_rules: Vec<SlashForkConfig> = Vec::new();
            let mut lost_image_up_to: Option<BftHeight64> = None;
            let mut lost_anything = false;
            let mut lost_aside = false;

            for step in 0..rng.random_range(3..14) {
                let context = format!("seed {seed} case {case} step {step}");
                if rng.random_bool(0.6) {
                    change_rules(&mut rules, &past, &mut rng);
                }
                past.push(rules.clone());
                if rng.random_range(0..10) == 0 {
                    db.drop_bft_decisions_from(BftHeight(0)).unwrap();
                    model = Held::default();
                    lost_anything = true;
                }
                if image.is_some() && rng.random_range(0..12) == 0 {
                    std::fs::remove_file(&path).unwrap();
                    std::fs::remove_file(&journal_path).ok();
                    image = None;
                    lost_image_up_to = signed.last().map(|(height, _)| *height);
                    lost_anything = true;
                }
                // Either the images set aside or the floor file go, and never both: that leaves
                // nothing to say what the key signed.
                let set_aside_names: Vec<String> = files_set_aside(dir.path()).into_keys().collect();
                match rng.random_range(0..8) {
                    0 | 1 if !set_aside_names.is_empty() => {
                        for name in set_aside_names {
                            let file = dir.path().join(&name);
                            match rng.random_range(0..4) {
                                0 => continue,
                                1 => std::fs::rename(&file, dir.path().join(format!("old.{name}"))).unwrap(),
                                _ => std::fs::remove_file(&file).unwrap(),
                            }
                            lost_aside = true;
                            lost_anything = true;
                            asides_lost += 1;
                        }
                    }
                    2 if !set_aside_names.is_empty() && !lost_aside => {
                        std::fs::remove_file(&floor_path).unwrap();
                        lost_anything = true;
                        floors_lost += 1;
                    }
                    _ => {}
                }
                if image.is_some() && rng.random_bool(0.4) && tear_last_replacement(&path, key, LIMITS) {
                    torn += 1;
                }
                let cited = rng.random_bool(0.25).then(|| BftHeight64(rng.random_range(0..=model.decided.len() as u64)));
                let recover = || recover_from_changed_slashforks(&rules, db, cited, Some(&signing_image));

                // A start that cannot read the image, which the next one can.
                if image.is_some() && rng.random_range(0..10) == 0 {
                    let away = dir.path().join("away");
                    std::fs::rename(&path, &away).unwrap();
                    std::fs::create_dir(&path).unwrap();
                    assert_eq!(recover().unwrap(), Some(SIGNS_NOTHING), "{context}: the key signs nothing while its image cannot be read");
                    std::fs::remove_dir(&path).unwrap();
                    std::fs::rename(&away, &path).unwrap();
                    model = held(db);
                    lost_anything = true;
                    unreadable_images += 1;
                }

                // The restart.
                let before = model.clone();
                let aside_before = files_set_aside(dir.path());
                let highest = before.decided.iter().chain(&before.parked).map(|block| block.height.0).max();
                let from = before.decided.iter().chain(&before.parked)
                    .filter(|block| block.slashforks != scheduled(&rules, block.height.0))
                    .map(|block| block.height.0)
                    .min();
                let refused = from.is_some_and(|from| cited.is_some_and(|cited| cited.0 >= u64::from(from)));
                if !model.decided.is_empty() && rng.random_range(0..5) == 0 {
                    let damaged = &before.decided[rng.random_range(0..before.decided.len())];
                    damage_decision(db, damaged.height, rng.random_bool(0.5));
                    let stale_below = before.decided.iter().any(|block| {
                        block.height < damaged.height && block.slashforks != scheduled(&rules, block.height.0)
                    });
                    if refused || !stale_below {
                        let files = || (files_set_aside(dir.path()), std::fs::read(&path).ok(), std::fs::read(&journal_path).ok());
                        let unchanged = (db.test_sequence_number(), files());
                        assert_eq!(recover().unwrap(), Some(SIGNS_NOTHING), "{context}: a decision that cannot be read, at {}", damaged.height);
                        assert_eq!((db.test_sequence_number(), files()), unchanged, "{context}: nothing is taken back on a guess");
                        db.write_bft_decision(damaged.height, damaged, &pointer_to(damaged)).unwrap();
                    }
                    // A stale decision below has it dropped with the rest, whatever it held.
                    lost_anything = true;
                    damaged_decisions += 1;
                }
                let floor = recover().unwrap();

                if !refused {
                    if let Some(from) = from {
                        model.decided.truncate(from as usize);
                        model.parked.take_if(|block| block.height.0 >= from);
                        model.conflicts.retain(|(height, _)| *height < from);
                        model.dropped = false;
                        taken_back += 1;
                    }
                    let next = model.decided.len() as u64;
                    if model.dropped && model.parked.is_none() && next > 0 && cited.is_none_or(|cited| cited.0 < next)
                        && rules.iter().any(|hf| hf.bft_certificate_height.0 == next)
                    {
                        model.dropped = false;
                        rejoined += 1;
                    }
                } else {
                    assert_eq!(floor, Some(SIGNS_NOTHING), "{context}: the key signs nothing while its decisions are under other rules");
                    let next = BftHeight64::from_index(model.decided.len());
                    assert!(matches!(signing_image.open_at(next, floor), Err(ImageRefused::UpTo(SIGNS_NOTHING))), "{context}: tenderlink gets no image");
                    refused_as_cited += 1;
                }
                assert_eq!(held(db), model, "{context}: rules {rules:?}, cited {cited:?}");

                let moves = !refused && image.is_some_and(|(height, namespace)| namespace != namespace_at(&rules, height));
                let new_image = || {
                    let mut new = files_set_aside(dir.path()).into_keys().filter(|name| name.ends_with(".img") && !aside_before.contains_key(name));
                    let name = new.next();
                    assert!(new.next().is_none(), "{context}: one image is set aside at a time");
                    name.map(|name| dir.path().join(name))
                };
                assert_eq!(new_image().is_some(), moves, "{context}: an image is set aside when its rules are not the configured ones");

                // Crashed before the decisions went, and perhaps before, between or after the two
                // renames with the floor file saying that the image is being moved.
                if (moves || from.is_some()) && !refused && rng.random_bool(0.5) {
                    if from.is_some() {
                        for block in &before.decided[model.decided.len()..] {
                            db.write_bft_decision(block.height, block, &pointer_to(block)).unwrap();
                        }
                        for &(height, other) in &before.conflicts {
                            write_conflict(db, &before.decided[height as usize], other);
                        }
                        if let Some(block) = &before.parked {
                            db.write_bft_pending(block, &pointer_to(block)).unwrap();
                        }
                        if before.dropped {
                            db.write_crosslink_bft_dropped(Height(7), hash(8)).unwrap();
                        }
                        assert_eq!(held(db), before, "{context}: the fixture puts the decisions back");
                    }
                    if moves && rng.random_bool(0.7) {
                        let line = std::fs::read_to_string(&floor_path).unwrap();
                        assert!(line.ends_with(" settled\n"), "{context}: {line}");
                        std::fs::write(&floor_path, line.replace("settled", "moving")).unwrap();
                        if rng.random_bool(0.7) {
                            let moved = new_image().unwrap();
                            let moved_journal = moved.with_extension("journal");
                            if moved_journal.exists() && rng.random_bool(0.5) {
                                std::fs::rename(moved_journal, &journal_path).unwrap();
                            }
                            std::fs::rename(moved, &path).unwrap();
                        }
                    }
                    assert_eq!(recover().unwrap(), floor, "{context}: after a crash");
                    assert_eq!(held(db), model, "{context}: after a crash");
                    crashes += 1;
                }

                let aside = files_set_aside(dir.path());
                assert!(aside_before.iter().all(|(name, bytes)| aside.get(name) == Some(bytes)), "{context}: a file set aside before was changed");
                if moves {
                    assert!(!exists(&path), "{context}: nothing is left of the image where tenderlink looks");
                    assert_eq!(last_signed(&new_image().unwrap(), key, LIMITS).unwrap(), image, "{context}: the image set aside");
                    let (height, _) = image.take().unwrap();
                    set_aside_count += 1;
                    let unstored_rule = image_rules.iter().any(|hf| {
                        hf.bft_certificate_height <= height && highest.is_none_or(|highest| hf.bft_certificate_height.0 > u64::from(highest))
                    });
                    if !lost_anything && aside_before.is_empty() && !unstored_rule {
                        assert!(floor.is_none_or(|floor| floor.0 < model.decided.len() as u64),
                            "{context}: floor {floor:?} keeps the key from the height decided again, {}", model.decided.len());
                        checked_can_sign += 1;
                    }
                } else {
                    assert_eq!(last_signed(&path, key, LIMITS).unwrap(), image, "{context}: the image is left alone");
                }
                let live = || (std::fs::read(&path).ok(), std::fs::read(&journal_path).ok());
                let live_before = live();
                assert_eq!(recover().unwrap(), floor, "{context}: a second run");
                assert_eq!((held(db), files_set_aside(dir.path()), live()), (model.clone(), aside, live_before), "{context}: a second run changes nothing");

                let is_up_to = |height: BftHeight64, bound: Option<BftHeight64>| bound.is_some_and(|bound| height <= bound);
                for &(height, namespace) in &signed {
                    assert!(
                        namespace != namespace_at(&rules, height)
                            || is_up_to(height, floor)
                            || is_up_to(height, image.map(|(at, _)| at))
                            || is_up_to(height, lost_image_up_to),
                        "{context}: the key signed at {height} under the namespace configured there, and nothing says so: floor {floor:?}, image {image:?}",
                    );
                }

                // The node runs until the next restart.
                if refused || model.dropped {
                    continue;
                }
                if let Some(parked) = model.parked.take_if(|_| rng.random_bool(0.6)) {
                    db.write_bft_decision(parked.height, &parked, &pointer_to(&parked)).unwrap();
                    model.decided.push(parked);
                }
                if model.parked.is_none() {
                    let votes = rng.random_bool(0.85);
                    for _ in 0..rng.random_range(0..7) {
                        let next = BftHeight64::from_index(model.decided.len());
                        let here = (next, namespace_at(&rules, next));
                        match signing_image.open_at(next, floor) {
                            Err(ImageRefused::UpTo(_)) => held_back += 1,
                            Err(err) => panic!("{context}: {err:?}"),
                            Ok(file) => {
                                if votes && next.0 > 0 && !is_up_to(next, lost_image_up_to) && image.is_none_or(|(at, _)| at <= next) {
                                    if image != Some(here) {
                                        if signed.iter().any(|(height, _)| *height == next) {
                                            signed_again += 1;
                                        }
                                        assert!(signed.insert(here), "{context}: the key signs at {next} a second time under one namespace");
                                        enter(file, here.0, here.1);
                                        image = Some(here);
                                    }
                                    image_rules = rules.clone();
                                }
                            }
                        }
                        if rng.random_range(0..6) == 0 {
                            break;
                        }
                        let block = random_block(model.decided.last(), &rules, &mut rng);
                        db.write_bft_decision(block.height, &block, &pointer_to(&block)).unwrap();
                        model.decided.push(block);
                    }
                    if rng.random_range(0..6) == 0 {
                        let block = random_block(model.decided.last(), &rules, &mut rng);
                        db.write_bft_pending(&block, &pointer_to(&block)).unwrap();
                        model.parked = Some(block);
                    }
                }
                if !model.decided.is_empty() && rng.random_bool(0.3) {
                    let block = &model.decided[rng.random_range(0..model.decided.len())];
                    let mut other = [0; 32];
                    rng.fill_bytes(&mut other);
                    write_conflict(db, block, other);
                    model.conflicts.insert((block.height.0, other));
                }
                if rng.random_range(0..6) == 0 {
                    db.write_crosslink_bft_dropped(Height(7), hash(8)).unwrap();
                    model.dropped = true;
                }
            }

            let recover = |rules: &[SlashForkConfig]| recover_from_changed_slashforks(rules, db, None, Some(&signing_image));
            if image.is_some() {
                let mut damaged = std::fs::read(&path).unwrap();
                damaged[0] ^= 1;
                std::fs::write(&path, &damaged).unwrap();
                assert_eq!(recover(&[random_rule(&mut rng)]).unwrap(), Some(SIGNS_NOTHING), "seed {seed} case {case}: a damaged image");
                assert_eq!(std::fs::read(&path).unwrap(), damaged, "seed {seed} case {case}: an image that cannot be read stays where it is");
            }
            std::fs::write(dir.path().join(format!("{ASIDE_PREFIX}7.img")), b"").unwrap();
            assert!(recover(&rules).is_err(), "seed {seed} case {case}: a file set aside whose name says nothing stops the node");
        }
        eprintln!(
            "{taken_back} recoveries took decisions back, {refused_as_cited} refused as cited, {set_aside_count} images set aside, {crashes} crashes, \
             {rejoined} rejoined, {held_back} heights held back, {signed_again} signed again under other rules, {checked_can_sign} checked to sign at once, \
             {asides_lost} files set aside and {floors_lost} floor files lost, {torn} images behind their journal, \
             {unreadable_images} unreadable images, {damaged_decisions} damaged decisions",
        );
        if cases >= 96 {
            for (count, what) in [
                (taken_back, "took decisions back"), (refused_as_cited, "were refused as cited"), (set_aside_count, "set an image aside"),
                (crashes, "crashed"), (rejoined, "rejoined"), (held_back, "held a height back"), (signed_again, "signed again under other rules"),
                (checked_can_sign, "were checked to sign at once"), (asides_lost, "lost a file set aside"), (floors_lost, "lost the floor file"),
                (torn, "found an image behind its journal"), (unreadable_images, "could not read the image"),
                (damaged_decisions, "found a damaged decision"),
            ] {
                assert!(count > 0, "seed {seed}: no recoveries {what}");
            }
        }
    }

    /// ZIPs 205 and 208 exempt a Zcash Testnet block from the required difficulty after a gap of
    /// six spacings. Crosslink has no such exemption, so a PoWLimit header past the gap is refused.
    #[test]
    fn a_carried_header_after_a_long_gap_still_needs_the_required_difficulty() {
        use zebra_chain::work::difficulty::ParameterDifficulty as _;

        let network = Network::new_default_testnet();
        let snapshot_height = Height(400_000);
        let spacing = zebra_chain::parameters::NetworkUpgrade::target_spacing_for_height(&network, snapshot_height).num_seconds();
        let history_bits = (network.target_difficulty_limit() / 1_000u64).to_compact();
        let snapshot_time = 2_000_000_000;
        let context: VecDeque<_> = (0..MAX_POW_ADJUSTMENT_BLOCK_SPAN)
            .map(|depth| (history_bits, time(snapshot_time - spacing * i64::try_from(depth).expect("depth is small"))))
            .collect();
        let gapped = header(block_id(1, snapshot_height.0), snapshot_time + spacing * 6 + 1, network.target_difficulty_limit().to_compact());
        let err = headers_meet_required_difficulty(&network, snapshot_height, context, &[bc_hdr_to_lrz(&gapped)])
            .expect_err("a PoWLimit header where the chain requires more is refused");
        assert!(err.contains("is not equal to the expected difficulty"), "{err}");
    }
}
