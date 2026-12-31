//! Runtime-only payload transport. Consensus still receives complete frames.
use super::{
    AtomicMessageCounts, Engine, Error, Events, Frame, MessageCounts, Network, NetworkThreadPush,
    Peer, RuntimeConfig, RuntimeMetrics, Status, Storage, canonical_body, core_error,
    record_conflicts, saturating_add, tolerate_stale, measure, wire,
};
use crate::engine::{BftHeight64, Config, checked_body::CheckedBody};
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use wire::{BodyKey, BodyRequest, DecodedOutlined};

mod merkle;
pub(super) mod merkle_wire;

/// Canonical chain encoding plus the configured content hash, never Host Valid.
/// Only existing K Merkle owners retain these handles. Clones used while
/// delivering metadata share their immutable allocation and expire at turn end.
#[derive(Clone)]
struct VerifiedBody(CheckedBody);
impl VerifiedBody {
    fn new(c: &Config, key: BodyKey, body: Vec<u8>, max_body: usize) -> Option<Self> {
        if key.config != c.hash() || !checked_canonical_body(&body, key.height, max_body) {
            return None;
        }
        CheckedBody::new(c, key.height, key.id, body).ok().map(Self)
    }
    fn bytes(&self) -> &[u8] {
        self.0.bytes()
    }
}

// Keep the work counter test-local: concurrent tests run on separate threads.
#[cfg(test)]
std::thread_local! {
    static CANONICAL_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
fn checked_canonical_body(body: &[u8], height: BftHeight64, max_body: usize) -> bool {
    #[cfg(test)]
    CANONICAL_BYTES.with(|count| count.set(count.get() + body.len()));
    canonical_body(body, height, max_body)
}

/// One RX permit covers this temporary source. Only a Merkle owner carries a
/// content proof; the retained-core fallback still copies and fully verifies.
enum CachedBody {
    Verified(VerifiedBody),
    Retained(Vec<u8>),
}
impl CachedBody {
    fn deliver<S: Storage>(
        &self,
        evidence: &DecodedOutlined,
        engine: &mut Engine<S>,
        events: &mut Events,
        conflicts: &mut Vec<super::VoteConflict>,
        config: &RuntimeConfig,
    ) -> io::Result<bool> {
        match self {
            Self::Verified(body) => evidence.with_body(body.bytes(), |frame| {
                complete_verified(engine, frame, body, events, conflicts, config)
            }),
            Self::Retained(body) => evidence.with_body(body, |frame| {
                complete(engine, frame, events, conflicts, config)
            }),
        }
    }
}

/// Payload transport is opt-in; ledger bytes, body IDs and signatures do not change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PayloadMode {
    #[default]
    Inline,
    Outlined,
    /// Unordered, proposer-authenticated shards with bounded local ownership.
    Merkle {
        leaf_bytes: usize,
    },
}
/// `inline`, `outlined`, or `merkle:<leaf_bytes>` with a leaf size the Merkle layout accepts.
impl std::str::FromStr for PayloadMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        use crate::engine::merkle::{MAX_LEAF_BYTES, MIN_LEAF_BYTES};
        match s.split_once(':') {
            None if s == "inline" => Ok(Self::Inline),
            None if s == "outlined" => Ok(Self::Outlined),
            Some(("merkle", leaf_bytes)) => match leaf_bytes.parse::<usize>() {
                Ok(leaf_bytes) if (MIN_LEAF_BYTES..=MAX_LEAF_BYTES).contains(&leaf_bytes) => Ok(Self::Merkle { leaf_bytes }),
                _ => Err(format!("merkle leaf size {leaf_bytes:?} is not a byte count from {MIN_LEAF_BYTES} to {MAX_LEAF_BYTES}")),
            },
            _ => Err(format!("payload mode {s:?} is not \"inline\", \"outlined\" or \"merkle:<leaf_bytes>\"")),
        }
    }
}

/// Cumulative application offers, not transport delivery or peer custody.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PayloadMetricsSnapshot {
    /// Successful retained-body lookups for outlined evidence, including repeated
    /// outlines and deferred evidence completed after another local path filled it.
    pub body_cache_hits: u64,
    /// Failed lookups per authenticated outline, not distinct/admitted bodies.
    pub body_cache_misses: u64,
    pub body_requests: u64,
    pub body_responses: u64,
    /// Raw body bytes offered per recipient, including bodies in inline frames.
    /// A subset of encoded evidence/data bytes; never add it to total wire bytes.
    pub payload_bytes: u64,
    /// Locally known repeat raw-byte offers in the current height/session.
    /// Outlined remembers the last body per peer. Merkle counts repeats of the SAME
    /// leaf, not successive different leaves; at most K owned-body/geometry
    /// histories per peer. Not global duplicates, received duplicates, or delivery.
    pub duplicate_payload_bytes: u64,
    /// Subset of `offered.evidence.bytes`, never additional wire bytes.
    pub outlined_evidence_bytes: u64,
    /// Missing leaf indices offered in WANT records (not WANT frame count).
    pub leaf_requests: u64,
    /// Leaf frames offered, including retries.
    pub leaf_responses: u64,
    /// Sibling hash bytes offered, a subset of offered_data.bytes.
    pub leaf_proof_bytes: u64,
    /// Entire HAVE records offered, a subset of offered_control.bytes; not just bits.
    pub availability_bytes: u64,
    /// Newly verified leaf bytes received; duplicates earn no credit.
    pub verified_leaf_bytes: u64,
    /// Assemblies passing canonical-height and keyed-body-ID checks. NOT Host Valid.
    pub assembly_completions: u64,
    /// Body requests/ACKs (Outlined), shard WANT/HAVE (Merkle), separate from evidence/status.
    pub offered_control: MessageCounts,
    /// Encoded body/leaf responses, separate from evidence and status.
    pub offered_data: MessageCounts,
}

#[derive(Debug, Default)]
pub(super) struct AtomicPayloadMetrics {
    body_cache_hits: AtomicU64,
    body_cache_misses: AtomicU64,
    body_requests: AtomicU64,
    body_responses: AtomicU64,
    payload_bytes: AtomicU64,
    duplicate_payload_bytes: AtomicU64,
    outlined_evidence_bytes: AtomicU64,
    leaf_requests: AtomicU64,
    leaf_responses: AtomicU64,
    leaf_proof_bytes: AtomicU64,
    availability_bytes: AtomicU64,
    verified_leaf_bytes: AtomicU64,
    assembly_completions: AtomicU64,
    offered_control: AtomicMessageCounts,
    offered_data: AtomicMessageCounts,
}
impl AtomicPayloadMetrics {
    pub(super) fn cache(&self, hit: bool) {
        saturating_add(
            if hit {
                &self.body_cache_hits
            } else {
                &self.body_cache_misses
            },
            1,
        );
    }
    pub(super) fn offer(&self, counts: PayloadMetricsSnapshot) {
        saturating_add(&self.body_requests, counts.body_requests);
        saturating_add(&self.body_responses, counts.body_responses);
        saturating_add(&self.payload_bytes, counts.payload_bytes);
        saturating_add(
            &self.duplicate_payload_bytes,
            counts.duplicate_payload_bytes,
        );
        saturating_add(
            &self.outlined_evidence_bytes,
            counts.outlined_evidence_bytes,
        );
        saturating_add(&self.leaf_requests, counts.leaf_requests);
        saturating_add(&self.leaf_responses, counts.leaf_responses);
        saturating_add(&self.leaf_proof_bytes, counts.leaf_proof_bytes);
        saturating_add(&self.availability_bytes, counts.availability_bytes);
        saturating_add(&self.verified_leaf_bytes, counts.verified_leaf_bytes);
        saturating_add(&self.assembly_completions, counts.assembly_completions);
        self.offered_control.add(counts.offered_control);
        self.offered_data.add(counts.offered_data);
    }
    pub(super) fn snapshot(&self) -> PayloadMetricsSnapshot {
        PayloadMetricsSnapshot {
            body_cache_hits: self.body_cache_hits.load(Ordering::Relaxed),
            body_cache_misses: self.body_cache_misses.load(Ordering::Relaxed),
            body_requests: self.body_requests.load(Ordering::Relaxed),
            body_responses: self.body_responses.load(Ordering::Relaxed),
            payload_bytes: self.payload_bytes.load(Ordering::Relaxed),
            duplicate_payload_bytes: self.duplicate_payload_bytes.load(Ordering::Relaxed),
            outlined_evidence_bytes: self.outlined_evidence_bytes.load(Ordering::Relaxed),
            leaf_requests: self.leaf_requests.load(Ordering::Relaxed),
            leaf_responses: self.leaf_responses.load(Ordering::Relaxed),
            leaf_proof_bytes: self.leaf_proof_bytes.load(Ordering::Relaxed),
            availability_bytes: self.availability_bytes.load(Ordering::Relaxed),
            verified_leaf_bytes: self.verified_leaf_bytes.load(Ordering::Relaxed),
            assembly_completions: self.assembly_completions.load(Ordering::Relaxed),
            offered_control: self.offered_control.snapshot(),
            offered_data: self.offered_data.snapshot(),
        }
    }
}

#[derive(Clone, Copy)]
struct TimedRequest {
    request: BodyRequest,
    until: u64,
}
struct BodyPeer {
    member: u32,
    generation: u64,
    // Scalar hints only, never evidence or proof of body custody.
    hint: Option<BodyKey>,
    sent: Option<TimedRequest>,
    issued_through: u64, // token high-water fence; not a promise of body custody
    requested: Option<TimedRequest>,
    remote_generation: Option<u64>,
    remote_token: u64,
    lease: Option<TimedRequest>,
    ack: Option<BodyRequest>,
    last_offer: Option<BodyKey>,
}
struct Pending {
    key: BodyKey,
    evidence: DecodedOutlined,
    expires: u64,
    attempt: Option<(u32, u64, u64)>, // source/session/retry deadline, not metadata token
    cursor: u32,
    repair_timeout: Option<u64>,
    failures: u32,
    retry_at: u64,
}
impl Pending {
    fn failed(&mut self, now: u64) {
        self.attempt = None;
        if let Some(timeout) = self.repair_timeout {
            self.failures = self.failures.saturating_add(1);
            let delay = timeout.saturating_mul(1u64 << self.failures.min(6));
            self.retry_at = now.saturating_add(delay);
        }
    }
}
/// Separate ownership from Receiver/Responder permits: K pending evidence
/// records (O(K*N)). Outlined has O(N) peer scalars and K_tx body leases;
/// Merkle instead shares K owned slots between partials and completed content.
/// Engine bodies and completed Merkle owners can supply fresh outlined metadata.
#[derive(Default)]
pub(super) struct PayloadState {
    scope: Option<(super::Id, BftHeight64)>,
    peers: Vec<BodyPeer>,
    pending: Vec<Pending>,
    merkle: merkle::MerkleState,
    pending_cursor: usize,
    token: u64,
    serve_cursor: usize,
}
impl PayloadState {
    fn cached_body<S: Storage>(&self, engine: &Engine<S>, key: BodyKey) -> Option<CachedBody> {
        // Prefer the existing immutable owner even when the same content also
        // has a core role. No new long-lived body slot/cache is introduced.
        self.merkle.verified(key).cloned().map(CachedBody::Verified)
            .or_else(|| retained_body(engine, key).map(|body| CachedBody::Retained(body.to_vec())))
    }
    pub(super) fn clear(&mut self) {
        self.scope = None;
        self.peers.clear();
        self.pending.clear();
        self.merkle.clear();
        self.pending_cursor = 0;
        // Tokens never reset within this runtime, even across height retirement.
    }
    pub(super) fn sync<S: Storage>(&mut self, engine: &Engine<S>, peers: &[Peer], now: u64) {
        let scope = engine
            .view()
            .filter(|_| engine.is_active())
            .map(|d| (d.config, d.height));
        if scope != self.scope {
            self.clear();
            self.scope = scope;
        }
        self.peers.retain(|p| {
            peers
                .iter()
                .any(|q| q.member == Some(p.member) && q.generation == p.generation)
        });
        for peer in peers {
            let Some(member) = peer.member else { continue };
            if !self
                .peers
                .iter()
                .any(|p| p.member == member && p.generation == peer.generation)
            {
                self.peers.push(BodyPeer {
                    member,
                    generation: peer.generation,
                    hint: None,
                    sent: None,
                    issued_through: 0,
                    requested: None,
                    remote_generation: None,
                    remote_token: 0,
                    lease: None,
                    ack: None,
                    last_offer: None,
                });
            }
        }
        for peer in &mut self.peers {
            if peer.lease.is_some_and(|r| now >= r.until) {
                peer.lease = None;
            }
            if peer.requested.is_some_and(|r| now >= r.until) {
                peer.requested = None;
            }
            if peer.sent.is_some_and(|r| now >= r.until) {
                peer.sent = None;
            }
        }
        self.pending
            .retain(|p| p.repair_timeout.is_some() || now < p.expires);
        for p in &mut self.pending {
            if let Some((member, generation, until)) = p.attempt {
                if now >= until {
                    p.failed(now);
                } else if !self.peers.iter().any(|q| {
                    q.member == member && q.generation == generation
                }) {
                    p.attempt = None;
                }
            }
        }
    }

    fn in_scope(&self, key: BodyKey) -> bool {
        self.scope == Some((key.config, key.height))
    }
    fn peer_mut(&mut self, member: u32, generation: u64) -> Option<&mut BodyPeer> {
        self.peers
            .iter_mut()
            .find(|p| p.member == member && p.generation == generation)
    }
    pub(super) fn status_hint(
        &mut self,
        member: u32,
        generation: u64,
        status: super::StatusSnapshot,
    ) {
        if self.scope != Some((status.config, status.height)) {
            return;
        }
        if let Some(peer) = self.peer_mut(member, generation) {
            peer.hint = status
                .proposal
                .or(status.polka.map(|(_, id)| id))
                .map(|id| BodyKey {
                    config: status.config,
                    height: status.height,
                    id,
                });
        }
    }
    fn defer(
        &mut self,
        key: BodyKey,
        evidence: DecodedOutlined,
        member: u32,
        generation: u64,
        config: &RuntimeConfig,
        now: u64,
    ) {
        if let Some(peer) = self.peer_mut(member, generation) {
            peer.hint = Some(key);
        }
        if let Some(pending) = self.pending.iter_mut().find(|p| p.key == key) {
            // One record per body, not one per peer/certificate. Keep the stronger
            // decision/round package; no copies of votes are merged or fabricated.
            if evidence.priority() >= pending.evidence.priority() {
                pending.evidence = evidence;
            }
            return;
        }
        if self.pending.len() == config.max_requests {
            return;
        }
        self.pending.push(Pending {
            key,
            evidence,
            expires: now.saturating_add(
                config.status_ttl.max(
                    config
                        .request_timeout
                        .saturating_mul(config.max_members as u64 + 1),
                ),
            ),
            attempt: None,
            cursor: member,
            repair_timeout: config.persistent_payload_repair
                .then_some(config.request_timeout),
            failures: 0,
            retry_at: 0,
        });
    }
    pub(super) fn body_offer(
        &mut self,
        member: u32,
        generation: u64,
        key: BodyKey,
        len: usize,
        counts: &mut PayloadMetricsSnapshot,
    ) {
        counts.payload_bytes = counts.payload_bytes.saturating_add(len as u64);
        if let Some(peer) = self.peer_mut(member, generation) {
            if peer.last_offer == Some(key) {
                counts.duplicate_payload_bytes =
                    counts.duplicate_payload_bytes.saturating_add(len as u64);
            }
            peer.last_offer = Some(key);
        }
    }
    pub(super) fn offer<S: Storage>(
        &mut self,
        engine: &Engine<S>,
        peers: &[Peer],
        bulk_ready: impl Fn(super::ConnectionKey) -> bool,
        config: &RuntimeConfig,
        now: u64,
        push: &mut NetworkThreadPush,
        counts: &mut PayloadMetricsSnapshot,
    ) -> io::Result<()> {
        // ACKs and missing-body requests always use BftLive, independent of Bulk.
        for peer in &mut self.peers {
            let Some(address) = peers
                .iter()
                .find(|p| p.member == Some(peer.member) && p.generation == peer.generation)
                .map(|p| p.address.connection_key())
            else {
                continue;
            };
            if let Some(ack) = peer.ack.take() {
                let bytes = wire::encode_body_ack(ack).map_err(core_error)?;
                counts.offered_control.record(bytes.len());
                push.send_unreliable.push((address, bytes));
            }
        }
        let mut busy: Vec<_> = self
            .pending
            .iter()
            .filter_map(|p| {
                p.attempt
                    .map(|(member, generation, _)| (member, generation))
            })
            .collect();
        // Rotate interests independently of their source cursors. Otherwise a
        // missing first body can reacquire the only peer at every timeout and
        // prevent a later body from ever getting its own attempt.
        let interests = self.pending.len();
        let first_interest = self.pending_cursor;
        for offset in 0..interests {
            let index = (first_interest + offset) % interests;
            let pending = &mut self.pending[index];
            if pending.attempt.is_some()
                || now < pending.retry_at
                || retained_body(engine, pending.key).is_some()
            {
                // Acquisition/another receive path may have filled this since
                // deferral. The next receive turn materializes it under RX budget.
                continue;
            }
            // Prefer the advertising source on the first attempt. Subsequent
            // attempts rotate through every authenticated source, including peers
            // whose status has not advertised this body. Hints are not proof.
            let candidate = self
                .peers
                .iter_mut()
                .filter(|p| !busy.contains(&(p.member, p.generation)))
                .min_by_key(|p| (p.member < pending.cursor, p.member));
            let Some(peer) = candidate else { continue };
            self.token = self
                .token
                .checked_add(1)
                .ok_or_else(|| core_error(Error::Exhausted))?;
            let request = BodyRequest {
                token: self.token,
                generation: peer.generation,
                key: pending.key,
            };
            let Some(address) = peers
                .iter()
                .find(|p| p.member == Some(peer.member) && p.generation == peer.generation)
                .map(|p| p.address.connection_key())
            else {
                continue;
            };
            let bytes = wire::encode_body_request(request).map_err(core_error)?;
            counts.body_requests = counts.body_requests.saturating_add(1);
            counts.offered_control.record(bytes.len());
            push.send_unreliable.push((address, bytes));
            // Keep bounded provenance, separate from active source occupancy.
            // Older issued tokens can satisfy an existing scoped interest; they
            // cannot create a new interest or authorize a future-height body.
            peer.issued_through = request.token;
            peer.sent = Some(TimedRequest {
                request,
                until: if pending.repair_timeout.is_some() {
                    now.saturating_add(config.request_timeout)
                } else {
                    pending.expires
                },
            });
            busy.push((peer.member, peer.generation));
            pending.attempt = Some((
                peer.member,
                peer.generation,
                now.saturating_add(config.request_timeout),
            ));
            pending.cursor = peer.member.saturating_add(1);
            self.pending_cursor = (index + 1) % interests;
        }
        let n = self.peers.len();
        let mut active = self.peers.iter().filter(|p| p.lease.is_some()).count();
        let start = self.serve_cursor;
        for offset in 0..n {
            if active >= config.max_outgoing {
                break;
            }
            let index = (start + offset) % n;
            let peer = &mut self.peers[index];
            if peer.lease.is_some() {
                continue;
            }
            let Some(wanted) = peer.requested else {
                continue;
            };
            let Some(connection) = peers
                .iter()
                .find(|p| p.member == Some(peer.member) && p.generation == peer.generation)
                .map(|p| p.address.connection_key())
            else {
                continue;
            };
            // An expired lease is not proof STP released its bytes. Do not queue
            // another full body while any previous Bulk copy is still in flight.
            if !bulk_ready(connection) {
                continue;
            }
            let Some(body) = retained_body(engine, wanted.request.key) else {
                continue;
            };
            let bytes = wire::encode_body_response(wanted.request, body, config.limits())
                .map_err(core_error)?;
            counts.body_responses = counts.body_responses.saturating_add(1);
            counts.offered_data.record(bytes.len());
            let (member, generation) = (peer.member, peer.generation);
            peer.requested = None;
            peer.lease = Some(TimedRequest {
                request: wanted.request,
                until: now.saturating_add(config.request_timeout),
            });
            self.body_offer(member, generation, wanted.request.key, body.len(), counts);
            push.send_bulk.push((connection, bytes));
            active += 1;
            self.serve_cursor = (index + 1) % n;
        }
        Ok(())
    }
}

/// Look up ONLY descriptor-retained roles, not stale bytes left in a store slot.
/// Body equality never substitutes an older header or external validity tag.
fn retained_body<S: Storage>(engine: &Engine<S>, key: BodyKey) -> Option<&[u8]> {
    if !engine.is_active() {
        return None;
    }
    let d = engine.view()?;
    if d.config != key.config || d.height != key.height {
        return None;
    }
    for slot in [
        d.slot,
        d.vc.map(|v| v.proposal),
        d.pending.map(|p| p.proposal),
    ]
    .into_iter()
    .flatten()
    {
        let header = engine.storage().header(slot.index)?;
        if header.content.height == key.height && header.content.id == key.id {
            return Some(engine.storage().body(slot.index));
        }
    }
    None
}

/// Authenticate scheduling priority before metadata can replace a bounded
/// interest. This deliberately does not validate an absent body or host state;
/// reconstruction still goes through the unchanged complete-frame/core path.
fn authenticated_outline_metadata<S: Storage>(
    engine: &Engine<S>,
    evidence: &DecodedOutlined,
) -> bool {
    evidence.with_body(&[], |frame| {
        let n = engine.c().members().len();
        let positions = usize::from(frame.outer.is_some())
            + frame.groups.iter().map(|g| g.votes.len()).sum::<usize>();
        if frame.groups.len() > n + 1
            || positions > n + 1
            || frame.groups.iter().any(|g| g.votes.storage_len() > n)
            || frame.outer.is_some_and(|vote| {
                engine.view().map(|d| d.height) != Some(vote.content.height)
                    || !vote.verify(engine.c())
            })
            || frame.groups.iter().any(|group| !engine.group_valid(*group))
        {
            return false;
        }
        frame.message != crate::engine::Message::Dec
            || frame.proposal.is_some_and(|proposal| {
                frame.groups.iter().any(|group| {
                    group.kind
                        == (crate::engine::CertKind::Decision {
                            round: proposal.header.content.round,
                            id: proposal.header.content.id,
                        })
                })
            })
    })
}

pub(super) fn complete<S: Storage>(
    engine: &mut Engine<S>,
    frame: Frame<'_>,
    events: &mut Events,
    conflicts: &mut Vec<super::VoteConflict>,
    config: &RuntimeConfig,
) -> io::Result<bool> {
    if frame
        .proposal
        .is_some_and(|p| !measure(config.metrics.as_ref().map(|m| &m.body_check), || {
            checked_canonical_body(p.body, p.header.content.height, config.max_body)
        }))
    {
        return Ok(false);
    }
    record_conflicts(engine, frame, conflicts, config.max_members);
    let result = measure(config.metrics.as_ref().map(|m| &m.core_receive), || {
        engine.receive(frame, None, events)
    });
    let processed = result.is_ok();
    tolerate_stale(result)?;
    Ok(processed)
}

fn complete_verified<S: Storage>(
    engine: &mut Engine<S>,
    frame: Frame<'_>,
    body: &VerifiedBody,
    events: &mut Events,
    conflicts: &mut Vec<super::VoteConflict>,
    config: &RuntimeConfig,
) -> io::Result<bool> {
    if body.bytes().len() > config.max_body {
        return Ok(false);
    }
    record_conflicts(engine, frame, conflicts, config.max_members);
    // Only immutable content work is reused. The core replaces the frame's
    // body with this proof's bytes and checks the fresh header and certificates.
    let result = measure(config.metrics.as_ref().map(|m| &m.core_receive), || {
        engine.receive_checked_body(frame, &body.0, events)
    });
    let processed = result.is_ok();
    tolerate_stale(result)?;
    Ok(processed)
}

impl Network {
    /// Deferred evidence is bounded by K, but completing it still spends the
    /// same per-tick verification budget and one RX body permit as a new frame.
    pub(super) fn complete_cached_payloads<S: Storage>(
        &mut self,
        engine: &mut Engine<S>,
        config: &RuntimeConfig,
        events: &mut Events,
    ) -> io::Result<usize> {
        let mut completed = 0;
        while completed < config.max_receive_per_tick {
            let Some(index) = self.payload.pending.iter().position(|pending| {
                self.payload.merkle.verified(pending.key).is_some()
                    || retained_body(engine, pending.key).is_some()
            }) else {
                break;
            };
            let Some(_permit) = self.incoming.try_acquire() else {
                break;
            };
            // Acquire before a possible retained-core fallback body copy.
            let pending = self.payload.pending.remove(index);
            let body = self.payload.cached_body(engine, pending.key).expect("located body");
            if let Some(metrics) = &config.metrics {
                metrics.payload.cache(true);
            }
            body.deliver(&pending.evidence, engine, events, &mut self.conflicts, config)?;
            completed += 1;
        }
        Ok(completed)
    }

    pub(super) fn receive_payload<S: Storage>(
        &mut self,
        engine: &mut Engine<S>,
        config: &RuntimeConfig,
        events: &mut Events,
        member: u32,
        generation: u64,
        bytes: &[u8],
        now: u64,
    ) -> io::Result<bool> {
        let _timer = config.metrics.as_ref().map(|m| m.payload_receive.start());
        if config.payload_mode == PayloadMode::Inline {
            return Ok(false);
        }
        if matches!(bytes.first(), Some(&merkle_wire::HAVE | &merkle_wire::WANT | &merkle_wire::LEAF)) {
            return self.receive_merkle(engine, config, events, member, generation, bytes, now);
        }
        if matches!(config.payload_mode, PayloadMode::Merkle { .. })
            && matches!(bytes.first(), Some(&wire::BODY_REQUEST_TAG | &wire::BODY_RESPONSE_TAG | &wire::BODY_ACK_TAG)) {
            return Ok(false); // Never silently fall back to whole-body transport.
        }
        match bytes.first() {
            Some(&wire::OUTLINED_TAG) => {
                let Ok(mut evidence) = wire::decode_outlined(bytes, config.limits()) else {
                    return Ok(false);
                };
                let Some(d) = engine.view() else {
                    return Ok(false);
                };
                if evidence.config != d.config {
                    return Ok(false);
                }
                evidence.keep_verified_cosigs(engine.c(), engine.keys().watch(), Some(d.height));
                let Some(header) = evidence.header() else {
                    return evidence.with_body(&[], |f| {
                        complete(engine, f, events, &mut self.conflicts, config)
                    });
                };
                if header.content.height != d.height
                    || !header.verify(engine.c())
                    || !authenticated_outline_metadata(engine, &evidence)
                {
                    return Ok(false);
                }
                let key = BodyKey {
                    config: d.config,
                    height: d.height,
                    id: header.content.id,
                };
                if let Some(body) = self.payload.cached_body(engine, key) {
                    if let Some(metrics) = &config.metrics {
                        metrics.payload.cache(true);
                    }
                    let evidence = if let Some(index) =
                        self.payload.pending.iter().position(|p| p.key == key)
                    {
                        let pending = self.payload.pending.remove(index);
                        if pending.evidence.priority() > evidence.priority() {
                            pending.evidence
                        } else {
                            evidence
                        }
                    } else {
                        evidence
                    };
                    return body.deliver(&evidence, engine, events, &mut self.conflicts, config);
                }
                if let Some(metrics) = &config.metrics {
                    metrics.payload.cache(false);
                }
                self.payload
                    .defer(key, evidence, member, generation, config, now);
                Ok(true)
            }
            Some(&wire::BODY_REQUEST_TAG) => {
                let Ok(request) = wire::decode_body_request(bytes) else {
                    return Ok(false);
                };
                if !self.payload.in_scope(request.key) {
                    return Ok(false);
                }
                let Some(peer) = self.payload.peer_mut(member, generation) else {
                    return Ok(false);
                };
                if peer
                    .remote_generation
                    .is_some_and(|g| g != request.generation)
                    || request.token <= peer.remote_token
                {
                    return Ok(false);
                }
                peer.remote_generation = Some(request.generation);
                peer.remote_token = request.token;
                // A new metadata/request token never frees an existing body lease.
                peer.requested = Some(TimedRequest {
                    request,
                    until: now.saturating_add(config.status_ttl),
                });
                Ok(true)
            }
            Some(&wire::BODY_ACK_TAG) => {
                let Ok(request) = wire::decode_body_ack(bytes) else {
                    return Ok(false);
                };
                if !self.payload.in_scope(request.key) {
                    return Ok(false);
                }
                let Some(peer) = self.payload.peer_mut(member, generation) else {
                    return Ok(false);
                };
                if !peer.lease.is_some_and(|l| l.request == request) {
                    return Ok(false);
                }
                peer.lease = None;
                // A receipt for token t1 says nothing about a newer t2 request.
                if peer.requested.is_some_and(|r| r.request == request) {
                    peer.requested = None;
                }
                Ok(true)
            }
            Some(&wire::BODY_RESPONSE_TAG) => {
                let Ok((request, body)) = wire::decode_body_response(bytes, config.limits()) else {
                    return Ok(false);
                };
                if !self.payload.in_scope(request.key) || request.generation != generation {
                    return Ok(false);
                }
                let Some(peer) = self.payload.peer_mut(member, generation) else {
                    return Ok(false);
                };
                if request.token > peer.issued_through {
                    return Ok(false);
                }
                let recent = peer
                    .sent
                    .is_some_and(|s| s.request.key == request.key && now < s.until);
                let current_request = peer.sent.is_some_and(|s| s.request == request);
                let pending_index = self
                    .payload
                    .pending
                    .iter()
                    .position(|p| p.key == request.key);
                if pending_index.is_none() && !recent {
                    return Ok(false);
                }
                if !measure(config.metrics.as_ref().map(|m| &m.body_check), || {
                    canonical_body(body, request.key.height, config.max_body)
                        && engine.c().body_id(body) == request.key.id
                }) {
                    if let Some(pending) = self
                        .payload
                        .pending
                        .iter_mut()
                        .find(|p| p.key == request.key)
                    {
                        if current_request
                            && pending.attempt.is_some_and(|(source, session, _)| {
                                source == member && session == generation
                            })
                        {
                            pending.failed(now);
                        }
                    }
                    return Ok(false);
                }
                let Some(index) = pending_index else {
                    // Duplicate valid response: useful for releasing a sender
                    // lease only if the body really is still retained locally.
                    if retained_body(engine, request.key).is_some() {
                        self.payload
                            .peer_mut(member, generation)
                            .expect("current source")
                            .ack = Some(request);
                        return Ok(true);
                    }
                    return Ok(false);
                };
                let pending = self.payload.pending.remove(index);
                self.payload
                    .peer_mut(member, generation)
                    .expect("current source")
                    .ack = Some(request);
                pending.evidence.with_body(body, |f| {
                    complete(engine, f, events, &mut self.conflicts, config)
                })
            }
            _ => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests;
