//! The pushed visualizer feed: the node sends changes, not snapshots.
//!
//! A client subscribes once with [ClientMsg::VizSubscribe](crate::ClientMsg::VizSubscribe); the
//! node then pushes a [VizUpdate] whenever its picture changes. Each update holds only the
//! blocks, TFCs and [VizPart]s that differ from what the client already holds.
//!
//! # What the client holds
//!
//! Updates are numbered per stream (`seq`, from 1). The client applies an update and
//! acknowledges it with [ClientMsg::VizAck](crate::ClientMsg::VizAck) `{ stream, seq }`. The node
//! encodes each update against the newest acknowledged one (its `base`): an item is sent when
//! its value differs from the acknowledged value, *or* from any value sent since. So an update
//! brings a client from any state between `base` and `seq - 1` to `seq`, whatever was lost or
//! reordered in between. The client applies an update when `base <= applied < seq`, else drops it
//! ([VizMirror::apply]). `base == 0` is a full snapshot, applied over anything.
//!
//! The model is accumulating, like the GUI's own: a block or TFC once sent stays until a newer
//! version of it replaces it; nothing is removed. A reorganization therefore needs no special
//! message: the new best-chain blocks are new keys and are sent, and blocks that left the best
//! chain are sent again with their changed flags when the node still serves them (side chains).
//!
//! A client whose state the node does not know (first subscription, another stream, an
//! acknowledgement from before a reset) gets a full snapshot ([DeltaEncoder::reset]).

use std::collections::{HashMap, VecDeque};
use std::hash::Hasher;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use zcash_primitives::bft::{PubKeyID, TFLRecencyStatus};
use zcash_primitives::block::BlockHash;

use crate::{BcBlock, BlockId, BlockInspection, ResponseFromZebra, TFC};

/// One pushed visualizer update. See the [module](self) docs.
#[derive(Clone, Serialize, Deserialize)]
pub struct VizUpdate {
    /// Chosen by the node per subscription; a new stream starts from a full snapshot.
    pub stream: u64,
    /// This update's number in the stream, from 1.
    pub seq: u64,
    /// The acknowledged update this one is encoded against; 0 = full snapshot.
    pub base: u64,
    /// Blocks new or changed since `base`, in the node's serving order (best chain first).
    pub bc_blocks: Vec<BcBlock>,
    /// TFCs new or changed since `base`.
    pub tfcs: Vec<TFC>,
    /// The scalar parts of the picture that changed since `base`.
    pub parts: Vec<VizPart>,
}

/// A piece of [ResponseFromZebra] other than its block lists, sent whole when it changes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum VizPart {
    Heights { bc_tip_height: u64, bc_finalized_tip_height: u64, bft_tip_height: u64, start_bc_height: u64 },
    Attested(#[serde(with = "crate::raw::attested")] Vec<(BlockHash, BlockHash, u64)>),
    /// The block the subscription asks to inspect, once found.
    Inspection(BlockId, BlockInspection),
    Pools {
        ironwood_pool_balance: i64,
        staking_delegated_pool_balance: i64,
        staking_undelegated_pool_balance: i64,
        finalizer_banks: Vec<(PubKeyID, u64)>,
    },
    Peers { peer_strings: Vec<String>, pow_peer_count: usize },
    Mempool(Vec<String>),
    Instr { instr_strings: Vec<String>, instr_done_n: usize, instr_failed: Vec<(usize, String)> },
    Roster { pos_tip_signers: Vec<PubKeyID>, bc_tip_roster: Vec<crate::WalletRosterMember>, bc_tip_signers: Vec<PubKeyID> },
    Recency(TFLRecencyStatus),
    Blacklist(Vec<PubKeyID>),
    Sync(crate::NodeSync),
}

impl VizPart {
    /// The tracking slot of this part: one per variant.
    fn slot(&self) -> u8 {
        match self {
            VizPart::Heights { .. } => 0,
            VizPart::Attested(_) => 1,
            VizPart::Inspection(..) => 2,
            VizPart::Pools { .. } => 3,
            VizPart::Peers { .. } => 4,
            VizPart::Mempool(_) => 5,
            VizPart::Instr { .. } => 6,
            VizPart::Roster { .. } => 7,
            VizPart::Recency(_) => 8,
            VizPart::Blacklist(_) => 9,
            VizPart::Sync(_) => 10,
        }
    }

    /// Splits a snapshot's scalar fields into parts. The inspection is a part only when the
    /// snapshot found the asked-for block.
    pub fn of(snapshot: &ResponseFromZebra) -> Vec<VizPart> {
        let s = snapshot;
        let mut parts = vec![
            VizPart::Heights {
                bc_tip_height: s.bc_tip_height,
                bc_finalized_tip_height: s.bc_finalized_tip_height,
                bft_tip_height: s.bft_tip_height,
                start_bc_height: s.start_bc_height,
            },
            VizPart::Attested(s.bc_attested.clone()),
            VizPart::Pools {
                ironwood_pool_balance: s.ironwood_pool_balance,
                staking_delegated_pool_balance: s.staking_delegated_pool_balance,
                staking_undelegated_pool_balance: s.staking_undelegated_pool_balance,
                finalizer_banks: s.finalizer_banks.clone(),
            },
            VizPart::Peers { peer_strings: s.peer_strings.clone(), pow_peer_count: s.pow_peer_count },
            VizPart::Mempool(s.mempool_tx_strings.clone()),
            VizPart::Instr {
                instr_strings: s.instr_strings.clone(),
                instr_done_n: s.instr_done_n,
                instr_failed: s.instr_failed.clone(),
            },
            VizPart::Roster {
                pos_tip_signers: s.pos_tip_signers.clone(),
                bc_tip_roster: s.bc_tip_roster.clone(),
                bc_tip_signers: s.bc_tip_signers.clone(),
            },
            VizPart::Recency(s.bft_recency.clone()),
            VizPart::Blacklist(s.blacklisted_finalizers.clone()),
            VizPart::Sync(s.node_sync),
        ];
        if s.what_block_it_is != BlockId::None {
            parts.push(VizPart::Inspection(s.what_block_it_is, s.block_inspection.clone()));
        }
        parts
    }

    /// Writes this part into `r`.
    fn apply_to(self, r: &mut ResponseFromZebra) {
        match self {
            VizPart::Heights { bc_tip_height, bc_finalized_tip_height, bft_tip_height, start_bc_height } => {
                r.bc_tip_height = bc_tip_height;
                r.bc_finalized_tip_height = bc_finalized_tip_height;
                r.bft_tip_height = bft_tip_height;
                r.start_bc_height = start_bc_height;
            }
            VizPart::Attested(attested) => r.bc_attested = attested,
            VizPart::Inspection(id, inspection) => {
                r.what_block_it_is = id;
                r.block_inspection = inspection;
            }
            VizPart::Pools { ironwood_pool_balance, staking_delegated_pool_balance, staking_undelegated_pool_balance, finalizer_banks } => {
                r.ironwood_pool_balance = ironwood_pool_balance;
                r.staking_delegated_pool_balance = staking_delegated_pool_balance;
                r.staking_undelegated_pool_balance = staking_undelegated_pool_balance;
                r.finalizer_banks = finalizer_banks;
            }
            VizPart::Peers { peer_strings, pow_peer_count } => {
                r.peer_strings = peer_strings;
                r.pow_peer_count = pow_peer_count;
            }
            VizPart::Mempool(lines) => r.mempool_tx_strings = lines,
            VizPart::Instr { instr_strings, instr_done_n, instr_failed } => {
                r.instr_strings = instr_strings;
                r.instr_done_n = instr_done_n;
                r.instr_failed = instr_failed;
            }
            VizPart::Roster { pos_tip_signers, bc_tip_roster, bc_tip_signers } => {
                r.pos_tip_signers = pos_tip_signers;
                r.bc_tip_roster = bc_tip_roster;
                r.bc_tip_signers = bc_tip_signers;
            }
            VizPart::Recency(recency) => r.bft_recency = recency,
            VizPart::Blacklist(ids) => r.blacklisted_finalizers = ids,
            VizPart::Sync(sync) => r.node_sync = sync,
        }
    }
}

/// What the node tracks an item by.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ItemKey {
    Bc([u8; 32]),
    Tfc([u8; 32]),
    Part(u8),
}

/// The inspection part's key: [DeltaEncoder::encode] can be told to send it again.
pub const INSPECTION_KEY: ItemKey = ItemKey::Part(2);

/// A 64-bit fingerprint of an item's encoding.
fn fingerprint<T: Serialize>(item: &T) -> u64 {
    let bytes = rmp_serde::to_vec(item).unwrap_or_default();
    let mut hasher = std::hash::DefaultHasher::new();
    hasher.write(&bytes);
    hasher.finish()
}

/// What the client holds of one item, as far as the node knows.
#[derive(Default)]
struct Track {
    /// Its value in the acknowledged state, when the node knows it.
    acked: Option<u64>,
    /// Its value in each unacknowledged update whose snapshot had it: (seq, fingerprint, sent).
    pending: Vec<(u64, u64, bool)>,
}

/// An update sent and not acknowledged yet.
struct Sent {
    seq: u64,
    at: Instant,
    bytes: usize,
    /// What the update described.
    holds: ClientHolds,
}

/// What a client holds after applying an update: its snapshot's best-chain tip and finalized
/// height. The node serves the next window from there instead of a whole page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientHolds {
    pub bc_tip_height: u64,
    /// The best-chain tip block, when the snapshot served it.
    pub bc_tip_hash: Option<[u8; 32]>,
    pub bc_finalized_tip_height: u64,
}

impl ClientHolds {
    fn of(snapshot: &ResponseFromZebra) -> Self {
        ClientHolds {
            bc_tip_height: snapshot.bc_tip_height,
            bc_tip_hash: snapshot
                .bc_blocks
                .iter()
                .find(|b| b.is_best_chain && b.this_height == snapshot.bc_tip_height)
                .map(|b| b.this_hash.0),
            bc_finalized_tip_height: snapshot.bc_finalized_tip_height,
        }
    }
}

/// Updates awaiting acknowledgement beyond this many restart the stream from a full snapshot,
/// bounding what the node remembers for a client that stopped acknowledging.
const MAX_UNACKED: u64 = 64;

/// An unacknowledged update older than this counts as lost for flow control.
pub const ACK_TIMEOUT: Duration = Duration::from_secs(2);

/// The node's side of one subscription: turns successive snapshots into [VizUpdate]s against
/// what the client acknowledged.
pub struct DeltaEncoder {
    stream: u64,
    last_seq: u64,
    acked: u64,
    acked_holds: Option<ClientHolds>,
    /// No acknowledged state to encode against: every update is a full snapshot until one is
    /// acknowledged.
    full_next: bool,
    tracks: HashMap<ItemKey, Track>,
    sent: VecDeque<Sent>,
}

impl DeltaEncoder {
    pub fn new(stream: u64) -> Self {
        DeltaEncoder { stream, last_seq: 0, acked: 0, acked_holds: None, full_next: true, tracks: HashMap::new(), sent: VecDeque::new() }
    }

    pub fn stream(&self) -> u64 {
        self.stream
    }

    /// What the newest acknowledged update described: what the client is known to hold.
    /// `None` until an acknowledgement, and after [reset](Self::reset).
    pub fn acked_holds(&self) -> Option<ClientHolds> {
        self.acked_holds
    }

    /// The client holds nothing the node knows of: the next update is a full snapshot. Its
    /// numbering continues, so late acknowledgements of older updates are ignored.
    pub fn reset(&mut self) {
        self.acked = self.last_seq;
        self.acked_holds = None;
        self.tracks.clear();
        self.sent.clear();
        self.full_next = true;
    }

    /// The client says it applied `seq` of `stream`. An acknowledgement of another stream
    /// means the client holds a state this encoder does not know: it resets. Returns whether
    /// the acknowledgement advanced anything.
    pub fn on_ack(&mut self, stream: u64, seq: u64) -> bool {
        if stream != self.stream {
            self.reset();
            return false;
        }
        if seq <= self.acked || seq > self.last_seq {
            return false;
        }
        if let Some(sent) = self.sent.iter().find(|sent| sent.seq == seq) {
            self.acked_holds = Some(sent.holds);
        }
        self.acked = seq;
        self.full_next = false;
        self.sent.retain(|sent| sent.seq > seq);
        for track in self.tracks.values_mut() {
            if let Some(&(_, fp, _)) = track.pending.iter().find(|(s, _, _)| *s == seq) {
                // applying `seq` made every item of its snapshot hold that snapshot's value
                track.acked = Some(fp);
            } else if track.pending.iter().any(|(s, _, sent)| *s < seq && *sent) {
                // sent in an update the client may or may not have applied, and absent from
                // `seq`: what it holds is unknown
                track.acked = None;
            }
            track.pending.retain(|(s, _, _)| *s > seq);
        }
        true
    }

    /// Bytes of updates sent and neither acknowledged nor timed out.
    pub fn in_flight_bytes(&self, now: Instant) -> usize {
        self.sent.iter().filter(|sent| now.duration_since(sent.at) < ACK_TIMEOUT).map(|sent| sent.bytes).sum()
    }

    /// When the oldest in-flight update times out, if any is in flight.
    pub fn next_timeout(&self, now: Instant) -> Option<Instant> {
        self.sent.iter().map(|sent| sent.at + ACK_TIMEOUT).filter(|at| *at > now).min()
    }

    /// Records the encoded size of the update just handed to the transport.
    pub fn note_sent(&mut self, seq: u64, bytes: usize, now: Instant) {
        if let Some(sent) = self.sent.iter_mut().find(|sent| sent.seq == seq) {
            sent.at = now;
            sent.bytes = bytes;
        }
    }

    /// The update from the acknowledged state to `snapshot`, or `None` when nothing changed
    /// and `always` is false. `force` names items sent even when unchanged (the inspection, when
    /// the client asks again).
    pub fn encode(&mut self, snapshot: &ResponseFromZebra, force: &[ItemKey], always: bool, now: Instant) -> Option<VizUpdate> {
        if self.last_seq - self.acked >= MAX_UNACKED {
            self.reset();
        }
        let seq = self.last_seq + 1;
        let full = self.full_next;
        let base = if full { 0 } else { self.acked };
        let mut update = VizUpdate { stream: self.stream, seq, base, bc_blocks: Vec::new(), tfcs: Vec::new(), parts: Vec::new() };
        let mut seen = std::collections::HashSet::new();
        let tracks = &self.tracks;
        let mut present: Vec<(ItemKey, u64, bool)> = Vec::new();
        let mut consider = |key: ItemKey, fp: u64| -> bool {
            if !seen.insert(key) {
                // a block served twice (window and side chain): the first one counts
                return false;
            }
            let send = full
                || force.contains(&key)
                || match tracks.get(&key) {
                    None => true,
                    Some(track) => {
                        track.acked != Some(fp) || track.pending.iter().any(|(_, value, sent)| *sent && *value != fp)
                    }
                };
            present.push((key, fp, send));
            send
        };
        for block in &snapshot.bc_blocks {
            if consider(ItemKey::Bc(block.this_hash.0), fingerprint(block)) {
                update.bc_blocks.push(*block);
            }
        }
        for tfc in &snapshot.tfcs {
            if consider(ItemKey::Tfc(tfc.this_hash.0), fingerprint(tfc)) {
                update.tfcs.push(tfc.clone());
            }
        }
        for part in VizPart::of(snapshot) {
            if consider(ItemKey::Part(part.slot()), fingerprint(&part)) {
                update.parts.push(part);
            }
        }
        if !always && !full && update.bc_blocks.is_empty() && update.tfcs.is_empty() && update.parts.is_empty() {
            return None;
        }
        for (key, fp, sent) in present {
            self.tracks.entry(key).or_default().pending.push((seq, fp, sent));
        }
        self.last_seq = seq;
        self.sent.push_back(Sent {
            seq,
            at: now,
            bytes: 0,
            holds: ClientHolds::of(snapshot),
        });
        Some(update)
    }
}

/// The client's side of a subscription: applies [VizUpdate]s in order and turns each into the
/// [ResponseFromZebra] the GUI merges, with every scalar part filled in from what it holds.
#[derive(Default)]
pub struct VizMirror {
    stream: u64,
    applied: u64,
    held: Option<ResponseFromZebra>,
}

impl VizMirror {
    /// (stream, newest applied update), for [ClientMsg::VizAck](crate::ClientMsg::VizAck) and
    /// [ClientMsg::VizSubscribe](crate::ClientMsg::VizSubscribe). (0, 0) = holds nothing.
    pub fn position(&self) -> (u64, u64) {
        (self.stream, self.applied)
    }

    /// Forgets everything: the next accepted update must be a full snapshot.
    pub fn clear(&mut self) {
        *self = VizMirror::default();
    }

    /// Applies `update` if it follows what is held. The response carries the update's blocks and
    /// TFCs, every scalar part as now held, and the inspection only when this update carried it.
    pub fn apply(&mut self, update: VizUpdate) -> Option<ResponseFromZebra> {
        let accept = if update.base == 0 {
            update.stream != self.stream || update.seq > self.applied
        } else {
            update.stream == self.stream && update.base <= self.applied && self.applied < update.seq
        };
        if !accept {
            return None;
        }
        self.stream = update.stream;
        self.applied = update.seq;
        let held = self.held.get_or_insert_with(ResponseFromZebra::_0);
        held.what_block_it_is = BlockId::None;
        held.block_inspection = BlockInspection::None;
        for part in update.parts {
            part.apply_to(held);
        }
        let mut response = held.clone_scalars();
        response.bc_blocks = update.bc_blocks;
        response.tfcs = update.tfcs;
        Some(response)
    }
}

impl ResponseFromZebra {
    /// A copy without the block lists.
    pub fn clone_scalars(&self) -> ResponseFromZebra {
        ResponseFromZebra {
            bc_tip_height: self.bc_tip_height,
            bc_finalized_tip_height: self.bc_finalized_tip_height,
            bft_tip_height: self.bft_tip_height,
            bc_blocks: Vec::new(),
            bc_attested: self.bc_attested.clone(),
            tfcs: Vec::new(),
            what_block_it_is: self.what_block_it_is,
            block_inspection: self.block_inspection.clone(),
            start_bc_height: self.start_bc_height,
            ironwood_pool_balance: self.ironwood_pool_balance,
            staking_delegated_pool_balance: self.staking_delegated_pool_balance,
            staking_undelegated_pool_balance: self.staking_undelegated_pool_balance,
            finalizer_banks: self.finalizer_banks.clone(),
            peer_strings: self.peer_strings.clone(),
            pow_peer_count: self.pow_peer_count,
            node_sync: self.node_sync,
            mempool_tx_strings: self.mempool_tx_strings.clone(),
            instr_strings: self.instr_strings.clone(),
            instr_done_n: self.instr_done_n,
            instr_failed: self.instr_failed.clone(),
            pos_tip_signers: self.pos_tip_signers.clone(),
            bc_tip_roster: self.bc_tip_roster.clone(),
            bc_tip_signers: self.bc_tip_signers.clone(),
            bft_recency: self.bft_recency.clone(),
            blacklisted_finalizers: self.blacklisted_finalizers.clone(),
            reset_blocks: self.reset_blocks,
            view_mode: self.view_mode,
        }
    }

    /// Folds `newer` into this pending, undelivered response: blocks and TFCs of both (a block in
    /// both keeps the newer version, in its place), scalars from `newer`, the inspection from
    /// whichever carries one, `newer` first.
    pub fn absorb(&mut self, newer: ResponseFromZebra) {
        let mut blocks = std::mem::take(&mut self.bc_blocks);
        let newer_bc: std::collections::HashSet<[u8; 32]> = newer.bc_blocks.iter().map(|b| b.this_hash.0).collect();
        blocks.retain(|b| !newer_bc.contains(&b.this_hash.0));
        let mut tfcs = std::mem::take(&mut self.tfcs);
        let newer_tfc: std::collections::HashSet<[u8; 32]> = newer.tfcs.iter().map(|t| t.this_hash.0).collect();
        tfcs.retain(|t| !newer_tfc.contains(&t.this_hash.0));
        let (inspect_id, inspection) = if newer.what_block_it_is != BlockId::None {
            (newer.what_block_it_is, newer.block_inspection.clone())
        } else {
            (self.what_block_it_is, std::mem::take(&mut self.block_inspection))
        };
        let ResponseFromZebra { bc_blocks, tfcs: newer_tfcs, .. } = &newer;
        blocks.extend_from_slice(bc_blocks);
        tfcs.extend(newer_tfcs.iter().cloned());
        *self = newer.clone_scalars();
        self.bc_blocks = blocks;
        self.tfcs = tfcs;
        self.what_block_it_is = inspect_id;
        self.block_inspection = inspection;
    }
}

/// The soonest a subscription gets another update after one: a burst of changes within it
/// goes out as one update.
pub const VIZ_MIN_INTERVAL: Duration = Duration::from_millis(100);

/// How often a subscription's picture is re-read without a change notification, for what has
/// none (mempool, peers, recency, peer claims). Sends only what changed.
pub const VIZ_REFRESH: Duration = Duration::from_secs(1);

/// Unacknowledged update bytes past which no further update is sent until acknowledgements or
/// [ACK_TIMEOUT]s free room. One update always fits, whatever its size.
pub const VIZ_IN_FLIGHT_BUDGET: usize = 64 * 1024;

/// What a subscription's worker does next ([PushPacer::next]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushStep {
    /// Read the picture and send what changed; with `always`, send even an empty update.
    Snapshot { always: bool },
    /// Nothing to do before this instant, unless a change or an acknowledgement comes first.
    WaitUntil(Instant),
}

/// When a subscription sends: on a change, at most every [VIZ_MIN_INTERVAL], within the
/// in-flight budget, re-reading every [VIZ_REFRESH] and sending at least every
/// [VIZ_KEEPALIVE](crate::VIZ_KEEPALIVE).
pub struct PushPacer {
    dirty: bool,
    last_sent: Option<Instant>,
    last_read: Option<Instant>,
}

impl PushPacer {
    /// A new subscription: dirty, so it reads and sends at once.
    pub fn new() -> Self {
        PushPacer { dirty: true, last_sent: None, last_read: None }
    }

    /// Something the picture shows changed.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn next(&self, now: Instant, in_flight_bytes: usize) -> PushStep {
        let refresh_at = self.last_read.map_or(now, |t| t + VIZ_REFRESH);
        let keepalive_at = self.last_sent.map_or(now, |t| t + crate::VIZ_KEEPALIVE);
        if !self.dirty && now < refresh_at && now < keepalive_at {
            return PushStep::WaitUntil(refresh_at.min(keepalive_at));
        }
        if let Some(gate) = self.last_sent.map(|t| t + VIZ_MIN_INTERVAL) {
            if now < gate {
                return PushStep::WaitUntil(gate);
            }
        }
        if in_flight_bytes >= VIZ_IN_FLIGHT_BUDGET {
            // an acknowledgement wakes the worker sooner
            return PushStep::WaitUntil(now + Duration::from_millis(50));
        }
        PushStep::Snapshot { always: now >= keepalive_at }
    }

    /// A snapshot was read at `now`; `sent` whether it produced an update.
    pub fn did_read(&mut self, now: Instant, sent: bool) {
        self.dirty = false;
        self.last_read = Some(now);
        if sent {
            self.last_sent = Some(now);
        }
    }
}

impl Default for PushPacer {
    fn default() -> Self {
        Self::new()
    }
}
