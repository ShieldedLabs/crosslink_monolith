//! Runnable tenderlink adapter for the node's shared STP transport and trusted host.
//!
//! This is not another consensus implementation or decision archive. Only a
//! chain-derived host tip authorizes INIT. All host futures are owned here,
//! bounded, polled without awaiting their completion, and dropped on retirement.
//! Durability is provided by `DurableStore` before the engine emits signatures.
//!
//! Memory has separate owners and bounds: one borrowed RX frame is decoded at a
//! time; responder permits cover application-owned encoded replies until handoff;
//! STP's reassembly, inbox, outbox and send-ring copies have the independent
//! `TransportLimits`/STP budgets. A handoff is NOT a delivery acknowledgement and
//! does NOT make an STP-held copy count as a released end-to-end K_tx slot.
use super::{
    BodyTag, Config, Emission, Engine, Error, Frame, Group, Header, Id, Member, Message, Proposal,
    ProposalContent, ProposalTag, Sink, Status, Step, Storage, Target, Timeouts, UNTIL_BEGUN, Vote,
    VoteContent, VoteKind,
    atomic::AtomicBlockStore,
    chain, durable,
    gossip::{
        StatusSnapshot, StatusUpdate,
        receiver::{
            AdmissionBudget, Permit, Receiver, ReceiverConfig, ReplySink, RequestKey,
            RequestStatus, Responder, SenderConfig,
        },
    },
    wire,
};
use crate::transport::Channel;
use network_trace::finality::{Output, record_output};
use crate::{
    BftAddressMap, BlockValue, ClosureToProposeNewBlock, ClosureToPushDecidedBlock,
    ClosureToReadDecidedTip, ClosureToUpdatePeers, ClosureToValidateProposedBlock, ConnectionKey,
    HostTip, PeerInfo, STPAddress, SortedRosterMember, TMStatus, TMStatusReason,
    transport::{Consumer, ConsumerHandle, NetworkThreadPull, NetworkThreadPush, PeerTier, SharedTransport},
};
use super::{CoSig, HotKeys, PublicKey, Sig};
use zcash_primitives::bft::scheme::Scheme;
use std::{
    collections::{HashMap, VecDeque},
    future::{Future, poll_fn},
    io,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zcash_primitives::bft::{BftBlock, BftHeight64, PubKeyID};

use super::metrics::{AtomicWallTime, measure};
use super::validator::{Answer, Refused, ValidationPort};
pub use super::metrics::WallTimeSnapshot;

mod receive_admission;
mod payload;
pub use payload::{PayloadMetricsSnapshot, PayloadMode};

// The unchanged chain body encodes height as u32, unlike tenderlink's wider counters.
fn chain_height(height: BftHeight64) -> io::Result<BftHeight64> {
    u32::try_from(height.0).map_err(|_| invalid("tenderlink height exceeds chain u32 domain"))?;
    Ok(height)
}
fn canonical_body(bytes: &[u8], height: BftHeight64, max_body: usize) -> bool {
    if bytes.len() > max_body || height.0 > u32::MAX as u64 {
        return false;
    }
    let mut remaining = bytes;
    let Ok(block) = BftBlock::read_proposal(&mut remaining) else {
        return false;
    };
    remaining.is_empty()
        && BftHeight64::from(block.height) == height
        && block
            .to_proposal_bytes()
            .is_ok_and(|encoded| encoded == bytes)
}

type Work<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// Cumulative application messages and their encoded bytes, not UDP datagrams.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MessageCounts {
    pub messages: u64,
    pub bytes: u64,
}
impl MessageCounts {
    fn record(&mut self, bytes: usize) {
        self.messages = self.messages.saturating_add(1);
        self.bytes = self.bytes.saturating_add(bytes as u64);
    }
}

/// Messages offered to the transport, counted once per logical recipient.
/// These are application bytes before transport admission, framing, encryption,
/// fragmentation or retransmission. They do not measure delivery or UDP traffic.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OfferedMetrics {
    pub hello: MessageCounts,
    pub status: MessageCounts,
    /// An ordinary frame containing only an outer vote, with no proposal/groups.
    pub bare_votes: MessageCounts,
    /// Every other frame, including proposals, certificate groups and decisions.
    pub evidence: MessageCounts,
    /// Subset of `status.messages` whose status contains a request token.
    pub status_request_messages: u64,
}

/// Inclusive synchronous phase timings, not CPU time or disjoint costs. Receive
/// includes payload/body/core work; exchange includes payload offers and service;
/// Host poll includes callback polling and core completion. Core calls include
/// their durable fences, and encode includes checksum. Do not sum these phases.
/// Counts include failed attempts and no-op calls. Synchronous phases exclude
/// runtime sleep; the explicitly named completed-callback latencies include waits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhaseMetricsSnapshot {
    pub network_receive: WallTimeSnapshot,
    pub network_exchange: WallTimeSnapshot,
    /// Only the synchronous ConsumerHandle::service call, not STP pump threads
    /// or time spent waiting for delivery. Includes lock wait and failed calls.
    pub transport_service: WallTimeSnapshot,
    /// Outlined/Merkle handler, excluding ordinary inline frame handling.
    pub payload_receive: WallTimeSnapshot,
    /// Outlined/Merkle offer construction, including immutable body/tree work.
    pub payload_offer: WallTimeSnapshot,
    /// Runtime canonical-body checks, including configured content hashing when
    /// constructing a VerifiedBody. Excludes leaf proof work and core-internal
    /// ordinary-frame hashing (which is in core_receive).
    pub body_check: WallTimeSnapshot,
    pub host_schedule: WallTimeSnapshot,
    /// One nonblocking poll of owned Host futures plus completion handling.
    pub host_poll: WallTimeSnapshot,
    /// Callback invocation through ready result, including waits BETWEEN polls.
    /// Only completed callbacks count (None/Fail included); cancelled
    /// futures have no sample. Not active work; may cross sample/height windows.
    pub host_propose_completed: WallTimeSnapshot,
    /// Same semantics as host_propose_completed; includes own-body validation.
    pub host_validate_completed: WallTimeSnapshot,
    pub core_receive: WallTimeSnapshot,
    pub core_timer: WallTimeSnapshot,
    /// supply_proposal / validity after the trusted-tip completion fence.
    pub core_host_completion: WallTimeSnapshot,
    /// Explicit runtime checkpoint/publication opportunities (including clean or
    /// not-yet-due calls), not internal core fences. Boot/INIT is not timed.
    pub core_checkpoint: WallTimeSnapshot,
}

/// A cheap, nontransactional view of optional runtime counters.
///
/// All counters saturate at `u64::MAX`, never wrap or reset. Each field is read
/// independently with relaxed ordering, so cross-field equalities need not hold
/// while a runtime is updating them. Sharing one metrics object aggregates all
/// runtimes using it; use a fresh object for a new measurement interval.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MetricsSnapshot {
    pub phases: PhaseMetricsSnapshot,
    pub durable: durable::MetricsSnapshot,
    pub offered: OfferedMetrics,
    pub payload: PayloadMetricsSnapshot,
    /// Raw BFT application inbox returned by transport service, before runtime
    /// admission. Transport-internal drops and UDP overhead are not included.
    pub received: MessageCounts,
    /// Messages whose hello/status/frame handler completed normally. Includes
    /// duplicate/no-op frames and votes the core ignores; NOT a count of useful
    /// messages, valid individual signatures, decisions or accepted proposals.
    pub processed: MessageCounts,
    /// Runtime-filtered messages (including unknown peers, inactive host scope,
    /// malformed input and stale status) or frames returning a core error.
    pub rejected: MessageCounts,
    /// Known-peer messages dropped without decoding when bounded receive carry
    /// overflows (including reclaimed class reservations), not merely because a
    /// per-tick processing budget expires. Separate from transport-internal drops.
    pub scheduler_budget_discarded: MessageCounts,
}

/// Opt-in observational counters. No protocol timers, signatures or codec work
/// are added. Monotonic timing reads occur only when metrics are configured.
///
/// Outgoing counts are recorded immediately before `ConsumerHandle::service`,
/// even if that call fails. Incoming counts are recorded when service returns;
/// outcomes are recorded when the runtime consumes that inbox. Thus a snapshot
/// (including after cancellation/fatal failure) can contain received messages
/// still awaiting an outcome. On successful receive completion, each consumed
/// message has exactly one outcome, until counter saturation.
#[derive(Debug, Default)]
pub struct RuntimeMetrics {
    durable: Arc<durable::Metrics>,
    network_receive: AtomicWallTime,
    network_exchange: AtomicWallTime,
    transport_service: AtomicWallTime,
    payload_receive: AtomicWallTime,
    payload_offer: AtomicWallTime,
    body_check: AtomicWallTime,
    host_schedule: AtomicWallTime,
    host_poll: AtomicWallTime,
    host_propose_completed: AtomicWallTime,
    host_validate_completed: AtomicWallTime,
    core_receive: AtomicWallTime,
    core_timer: AtomicWallTime,
    core_host_completion: AtomicWallTime,
    core_checkpoint: AtomicWallTime,
    payload: payload::AtomicPayloadMetrics,
    hello: AtomicMessageCounts,
    status: AtomicMessageCounts,
    bare_votes: AtomicMessageCounts,
    evidence: AtomicMessageCounts,
    status_request_messages: AtomicU64,
    received: AtomicMessageCounts,
    processed: AtomicMessageCounts,
    rejected: AtomicMessageCounts,
    scheduler_budget_discarded: AtomicMessageCounts,
}
impl RuntimeMetrics {
    pub fn snapshot(&self) -> MetricsSnapshot {
        MetricsSnapshot {
            phases: PhaseMetricsSnapshot {
                network_receive: self.network_receive.snapshot(),
                network_exchange: self.network_exchange.snapshot(),
                transport_service: self.transport_service.snapshot(),
                payload_receive: self.payload_receive.snapshot(),
                payload_offer: self.payload_offer.snapshot(),
                body_check: self.body_check.snapshot(),
                host_schedule: self.host_schedule.snapshot(),
                host_poll: self.host_poll.snapshot(),
                host_propose_completed: self.host_propose_completed.snapshot(),
                host_validate_completed: self.host_validate_completed.snapshot(),
                core_receive: self.core_receive.snapshot(),
                core_timer: self.core_timer.snapshot(),
                core_host_completion: self.core_host_completion.snapshot(),
                core_checkpoint: self.core_checkpoint.snapshot(),
            },
            durable: self.durable.snapshot(),
            payload: self.payload.snapshot(),
            offered: OfferedMetrics {
                hello: self.hello.snapshot(),
                status: self.status.snapshot(),
                bare_votes: self.bare_votes.snapshot(),
                evidence: self.evidence.snapshot(),
                status_request_messages: self.status_request_messages.load(Ordering::Relaxed),
            },
            received: self.received.snapshot(),
            processed: self.processed.snapshot(),
            rejected: self.rejected.snapshot(),
            scheduler_budget_discarded: self.scheduler_budget_discarded.snapshot(),
        }
    }
    fn offer(&self, counts: OfferedMetrics) {
        self.hello.add(counts.hello);
        self.status.add(counts.status);
        self.bare_votes.add(counts.bare_votes);
        self.evidence.add(counts.evidence);
        saturating_add(
            &self.status_request_messages,
            counts.status_request_messages,
        );
    }
}

#[derive(Debug, Default)]
struct AtomicMessageCounts {
    messages: AtomicU64,
    bytes: AtomicU64,
}
impl AtomicMessageCounts {
    fn add(&self, counts: MessageCounts) {
        saturating_add(&self.messages, counts.messages);
        saturating_add(&self.bytes, counts.bytes);
    }
    fn record(&self, bytes: usize) {
        self.add(MessageCounts {
            messages: 1,
            bytes: bytes as u64,
        });
    }
    fn snapshot(&self) -> MessageCounts {
        MessageCounts {
            messages: self.messages.load(Ordering::Relaxed),
            bytes: self.bytes.load(Ordering::Relaxed),
        }
    }
}
fn saturating_add(counter: &AtomicU64, amount: u64) {
    if amount != 0 {
        let _ = counter.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |old| {
            Some(old.saturating_add(amount))
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameClass {
    BareVote,
    Evidence,
}
impl FrameClass {
    fn of(frame: Frame<'_>) -> Self {
        if frame.message == Message::Ordinary
            && frame.outer.is_some()
            && frame.proposal.is_none()
            && frame.groups.is_empty()
        {
            Self::BareVote
        } else {
            Self::Evidence
        }
    }
    fn record(self, counts: &mut OfferedMetrics, bytes: usize) {
        match self {
            Self::BareVote => counts.bare_votes.record(bytes),
            Self::Evidence => counts.evidence.record(bytes),
        }
    }
}

// A selected message has one outcome even on an early continue/error. This
// observes the existing handler result without repeating admission or decoding.
struct ReceiveOutcome<'a> {
    metrics: Option<&'a RuntimeMetrics>,
    bytes: usize,
    processed: bool,
}
impl Drop for ReceiveOutcome<'_> {
    fn drop(&mut self) {
        if let Some(metrics) = self.metrics {
            if self.processed {
                &metrics.processed
            } else {
                &metrics.rejected
            }
            .record(self.bytes);
        }
    }
}

/// One irreversible stop per runtime. Cancellation alone only takes effect at
/// a yield. Serialize the stop with synchronous signatures and final handoffs.
/// Never hold this lock across an await, a host callback or engine storage I/O.
#[derive(Clone, Default)]
pub struct Participation(Arc<std::sync::Mutex<OutputState>>);

#[derive(Default)]
struct OutputState {
    stopped: bool,
    suspended: bool,
    proposals_paused: bool,
}

impl Participation {
    pub fn stop(&self) {
        let mut state = self.0.lock().unwrap();
        if !state.stopped {
            state.stopped = true;
            state.suspended = false;
            record_output(Output::Stop);
        }
    }

    /// Ordinary process shutdown closes output without recording a B4 conflict.
    pub fn shutdown(&self) {
        self.0.lock().unwrap().stopped = true;
    }

    /// Hold every signature and transport handoff while the host restores an
    /// unresolved certified decision. This is reversible after that exact
    /// decision is durably stored; a B4 stop is not.
    pub fn suspend(&self) {
        let mut state = self.0.lock().unwrap();
        if !state.stopped {
            state.suspended = true;
        }
    }

    pub fn resume(&self) {
        self.0.lock().unwrap().suspended = false;
    }

    pub fn suspended(&self) -> bool {
        self.0.lock().unwrap().suspended
    }

    /// Pausing proposal signatures leaves voting and transport running.
    pub fn pause_proposals(&self, pause: bool) {
        self.0.lock().unwrap().proposals_paused = pause;
    }

    pub fn proposals_paused(&self) -> bool {
        let state = self.0.lock().unwrap();
        state.proposals_paused || state.suspended
    }

    fn permit(&self) -> super::Result<std::sync::MutexGuard<'_, OutputState>> {
        let guard = self.0.lock().map_err(|_| Error::Inactive)?;
        if guard.stopped || guard.suspended {
            return Err(Error::Inactive);
        }
        Ok(guard)
    }
}

/// All time values used by tenderlink and its request scheduler are milliseconds.
/// Consensus rho/timeouts must be identical on every node in the configuration.
pub struct RuntimeConfig {
    pub participation: Participation,
    pub initial_height: BftHeight64,
    pub initial_roster: Vec<SortedRosterMember>,
    pub vote_namespace: Id,
    pub active_roster_max_n: usize,
    pub max_members: usize,
    pub max_body: usize,
    /// Inline remains the production default until outlined profiling is accepted.
    pub payload_mode: PayloadMode,
    /// Default scoped retention of bounded authenticated outlined evidence while
    /// bodies remain needed, with capped exponential body-request retries.
    pub persistent_payload_repair: bool,
    pub rho: u64,
    pub timeouts: Timeouts,
    pub transport: SharedTransport,
    pub seeds: Vec<STPAddress>,
    pub poll_interval: Duration,
    pub status_interval: Duration,
    pub request_timeout: u64,
    pub status_ttl: u64,
    /// Sessions served at once: room for the whole roster, and some that rotates through the
    /// others so that each gets to prove a finalizer's key.
    pub max_connections: usize,
    /// The finalizers of the roster expected after this one, each an identity and the hot key
    /// that roster seats it with, whose connections are kept in preference to those of peers
    /// that are no finalizer.
    pub next_roster: NextRoster,
    pub max_requests: usize,
    pub max_outgoing: usize,
    /// Concurrent application decode slots (the driver currently uses one).
    /// Transport preassembly/inbox ownership has its own independent fixed caps.
    pub max_incoming: usize,
    /// Upper bound on authenticated message processing (including signature
    /// checks) per tick. Sources and control/body classes get round-robin turns.
    pub max_receive_per_tick: usize,
    /// Reorder visible current-session heads after bounded receive refusals.
    /// Requires positive control/bulk count and byte shares globally and per
    /// peer. Recurring priority applies to heads fitting their own class shares.
    /// Enabled by default; this establishes no upstream delivery deadline.
    pub fair_receive_admission: bool,
    /// The most finalizer addresses the published address map holds. Zero publishes none.
    pub max_bft_addresses: usize,
    /// Optional shared cumulative application counters; disabled by default.
    pub metrics: Option<Arc<RuntimeMetrics>>,
    // Unit-test-only pass clock and transport handoff. Absent from production
    // builds and unused by ordinary tests unless explicitly installed.
    #[cfg(test)]
    replay: Option<Arc<std::sync::Mutex<PassReplay>>>,
}
/// The timeouts [`RuntimeConfig::new`] gives the engine, in milliseconds: round 0's, and what each
/// later round up to round 40 adds.
pub const DEFAULT_TIMEOUTS: Timeouts = Timeouts {
    // At the default packet rate a proposer alone needs about 4.5 s to send 99 others a 540 KB body,
    // the largest 100 finalizers make.
    propose: 5_000,
    prevote: 1_000,
    precommit: 1_500,
    inc_propose: 900,
    inc_prevote: 300,
    inc_precommit: 600,
};
impl RuntimeConfig {
    pub fn new(
        initial_height: BftHeight64,
        initial_roster: Vec<SortedRosterMember>,
        vote_namespace: Id,
        active_roster_max_n: usize,
        transport: SharedTransport,
        seeds: Vec<STPAddress>,
    ) -> Self {
        Self {
            participation: Participation::default(),
            initial_height,
            initial_roster,
            vote_namespace,
            active_roster_max_n,
            max_members: active_roster_max_n.max(1),
            max_body: crate::PROPOSAL_MAX_SIZE,
            payload_mode: PayloadMode::Inline,
            persistent_payload_repair: true,
            rho: 500,
            timeouts: DEFAULT_TIMEOUTS,
            transport,
            seeds,
            poll_interval: Duration::from_millis(25),
            status_interval: Duration::from_millis(100),
            request_timeout: 2_000,
            status_ttl: 5_000,
            max_connections: active_roster_max_n + 16,
            next_roster: NextRoster::default(),
            max_requests: 2,
            max_outgoing: 2,
            max_incoming: 1,
            // More than `max_connections` for a roster of 100, so a pass can hear every session.
            max_receive_per_tick: 128,
            fair_receive_admission: true,
            max_bft_addresses: crate::DEFAULT_MAX_BFT_ADDRESSES,
            metrics: None,
            #[cfg(test)]
            replay: None,
        }
    }
    fn limits(&self) -> wire::Limits {
        wire::Limits {
            max_members: self.max_members,
            max_body: self.max_body,
        }
    }
    fn chain_config(
        &self,
        roster: &[SortedRosterMember],
        namespace: Id,
    ) -> io::Result<Option<Config>> {
        let n = crate::active_roster_len(roster, self.active_roster_max_n);
        if n == 0 {
            return Ok(None);
        }
        if n > self.max_members {
            return Err(invalid("tenderlink active roster exceeds fixed store bound"));
        }
        Config::crosslink(
            namespace,
            roster[..n]
                .iter()
                .map(|m| Member {
                    identity: m.pub_key.0,
                    hot_key: m.hot_key.clone(),
                    key_version: m.key_version,
                    weight: m.stake,
                })
                .collect(),
            self.max_body,
            self.rho,
            self.timeouts,
        )
        .map(Some)
        .map_err(core_error)
    }
}

/// Called synchronously on every pass, so it only hands over a list the host keeps ready.
#[derive(Clone)]
pub struct NextRoster(pub Arc<dyn Fn() -> Arc<[(PubKeyID, PublicKey)]> + Send + Sync + 'static>);
impl Default for NextRoster {
    fn default() -> Self {
        Self(Arc::new(|| Arc::from([])))
    }
}
/// Called synchronously: read/copy a bounded view, never wait on host I/O here.
#[derive(Clone)]
pub struct AccessEngine(
    pub Arc<dyn for<'a> Fn(&Snapshot<'a>, &BftAddressMap) + Send + Sync + 'static>,
);
impl Default for AccessEngine {
    fn default() -> Self {
        Self(Arc::new(|_, _| {}))
    }
}
/// Whether this node votes for the valid proposal with these body bytes now
/// (`Sink::votes_for`). Called synchronously, on every pass of the engine that
/// would cast a vote for a value: read a bounded view, never wait on host I/O here.
#[derive(Clone)]
pub struct VotesFor(pub Arc<dyn Fn(&[u8]) -> bool + Send + Sync + 'static>);
impl Default for VotesFor {
    fn default() -> Self {
        Self(Arc::new(|_| true))
    }
}
/// Whether some value could get this node's vote at this height now. Round 0 waits for a yes, so
/// a height with nothing to decide times out no rounds and signs no votes for them. The host
/// must say yes whenever `VotesFor` could say yes to a valid proposal, or that vote is held
/// back. Called synchronously, on every pass until the round starts.
#[derive(Clone)]
pub struct HasCandidate(pub Arc<dyn Fn(BftHeight64) -> bool + Send + Sync + 'static>);
impl Default for HasCandidate {
    fn default() -> Self {
        Self(Arc::new(|_| true))
    }
}
fn start_delay(host: &HostCallbacks, height: BftHeight64) -> u64 {
    if (host.has_candidate.0)(height) { 0 } else { UNTIL_BEGUN }
}
pub struct HostCallbacks {
    pub propose: ClosureToProposeNewBlock,
    pub validate: ClosureToValidateProposedBlock,
    pub votes_for: VotesFor,
    pub has_candidate: HasCandidate,
    pub push_decided: ClosureToPushDecidedBlock,
    pub read_tip: ClosureToReadDecidedTip,
    pub update_peers: ClosureToUpdatePeers,
    pub access: AccessEngine,
}
#[derive(Clone, Debug)]
pub struct VoteConflict {
    pub first: Vote,
    pub second: Vote,
}
/// No historical round bank: rows and conflicts refer only to this live round.
pub struct Snapshot<'a> {
    pub height: BftHeight64,
    pub round: u64,
    pub step: Step,
    pub public_key: PubKeyID,
    pub roster: &'a [SortedRosterMember],
    pub active_roster_max_n: usize,
    /// Configuration the attached engine actually uses. There is no attached engine
    /// while waiting for the host to catch up to an ahead-of-chain signing image.
    pub engine_config: Option<&'a Config>,
    pub namespace: Id,
    pub locked_round: Option<u64>,
    pub valid_round: Option<u64>,
    pub prevotes: &'a [Option<Vote>],
    pub precommits: &'a [Option<Vote>],
    pub pending: Option<PendingDecision<'a>>,
    pub conflicts: &'a [VoteConflict],
    /// Durable signing height is ahead of the reconstructed host chain.
    pub catching_up: bool,
}
pub struct PendingDecision<'a> {
    pub height: BftHeight64,
    pub round: u64,
    pub id: Id,
    pub body: &'a [u8],
    pub validity: Status,
    /// The reason from the host's latest answer, if any.
    pub reason: TMStatusReason,
    pub certificate: Group<'a>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
fn core_error(error: Error) -> io::Error {
    io::Error::other(format!("tenderlink: {error:?}"))
}
fn next(value: u64) -> io::Result<u64> {
    value
        .checked_add(1)
        .ok_or_else(|| core_error(Error::Exhausted))
}
fn millis(d: Duration) -> io::Result<u64> {
    u64::try_from(d.as_millis()).map_err(|_| core_error(Error::Exhausted))
}
/// Two answers: only Pass is "yes". Any other answer is "no" (Invalid), which
/// prevotes nil at once and is asked again while the body is retained.
fn status_of(status: TMStatus) -> Status {
    match status {
        TMStatus::Pass => Status::Valid,
        TMStatus::Fail => Status::Invalid,
    }
}
// Completed callback latency includes pending intervals; cancellation records
// nothing. The callback is invoked inside the supplied future, after this start.
async fn observe_completion<T>(counter: Option<&AtomicWallTime>, work: impl Future<Output = T>) -> T {
    let start = counter.map(|_| Instant::now());
    let value = work.await;
    if let (Some(counter), Some(start)) = (counter, start) {
        counter.record(start.elapsed());
    }
    value
}
fn poll_work<T>(work: &mut Option<Work<T>>, cx: &mut Context<'_>) -> Option<T> {
    let ready = match work.as_mut()?.as_mut().poll(cx) {
        Poll::Ready(value) => Some(value),
        Poll::Pending => None,
    };
    if ready.is_some() {
        *work = None;
    }
    ready
}

#[derive(Default)]
struct Events {
    participation: Participation,
    // Guided automatic output is only three own bare votes, never bodies.
    votes: [Option<Vote>; 3],
    retries: [Option<BodyTag>; 2],
    votes_for: VotesFor,
}
impl Events {
    fn new(config: &RuntimeConfig, votes_for: VotesFor) -> Self {
        Self {
            participation: config.participation.clone(),
            votes_for,
            ..Self::default()
        }
    }
}
impl Sink for Events {
    fn with_signing_permit<T>(
        &self,
        kind: Option<VoteKind>,
        sign: impl FnOnce() -> super::Result<T>,
    ) -> super::Result<T> {
        let permit = self.participation.permit()?;
        if kind.is_none() && permit.proposals_paused {
            return Err(Error::Stale);
        }
        let signed = sign()?;
        record_output(match kind {
            Some(VoteKind::Enter) => Output::Enter,
            Some(VoteKind::Prevote) => Output::Prevote,
            Some(VoteKind::Precommit) => Output::Precommit,
            None => Output::Proposal,
        });
        Ok(signed)
    }

    fn send(&mut self, _: Target, frame: Frame<'_>) {
        debug_assert!(frame.proposal.is_none() && frame.groups.is_empty());
        if let Some(vote) = frame.outer {
            self.votes[vote.content.kind.index()] = Some(vote.clone());
        }
    }
    fn decided(&mut self, _: BftHeight64, _: Proposal<'_>, _: Group<'_>) {}
    fn retry(&mut self, tag: BodyTag, _: Proposal<'_>) {
        if self.retries.contains(&Some(tag)) {
            return;
        }
        if let Some(slot) = self.retries.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(tag);
        }
    }
    fn votes_for(&mut self, proposal: Proposal<'_>) -> bool {
        (self.votes_for.0)(proposal.body)
    }
}

struct Validation {
    tag: BodyTag,
    // Immutable bytes belong to this live generation, not to one Host attempt.
    // Retrying Host validity must not copy the full body again or cache its verdict.
    value: Arc<BlockValue>,
    reason: TMStatusReason,
    /// Due for a request: new, or retried since its last request went out.
    ready: bool,
}
struct Acquisition {
    tag: ProposalTag,
    work: Option<Work<Option<BlockValue>>>,
    /// The canonical body the host proposed, waiting for or under its check.
    body: Option<Arc<BlockValue>>,
}
/// What the one outstanding validity request is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    /// The body this node's host proposed for the round.
    Own(ProposalTag),
    /// A retained received body: the round's slot or the pending decision.
    Body(BodyTag),
}
/// The runtime's end of the validity channel (`validator`): host validation
/// runs on the validator thread, one request out at a time, nothing queued.
#[derive(Default)]
struct Asker {
    port: Option<ValidationPort>,
    asked: Option<(Asked, Instant)>,
}
impl Asker {
    /// Hand `value` to the validator for `asked`, unless a request is out.
    fn ask(&mut self, host: &HostCallbacks, asked: Asked, value: &Arc<BlockValue>) -> io::Result<bool> {
        if self.asked.is_some() {
            return Ok(false);
        }
        if self.port.is_none() {
            self.port = Some(ValidationPort::spawn(host.validate.clone())?);
        }
        let port = self.port.as_mut().expect("spawned above");
        match port.submit(value.clone()) {
            Ok(()) => {
                self.asked = Some((asked, Instant::now()));
                Ok(true)
            }
            Err(Refused::Busy) => Ok(false),
            Err(Refused::Closed) => Err(invalid("tenderlink validator thread ended")),
        }
    }
    /// The answer to the outstanding request, freeing the channel.
    fn poll(&mut self, cx: &mut Context<'_>, metrics: Option<&AtomicWallTime>) -> Option<(Asked, Answer)> {
        let (asked, start) = self.asked?;
        let Poll::Ready(answer) = self.port.as_mut()?.poll_answer(cx) else {
            return None;
        };
        self.asked = None;
        if let Some(metrics) = metrics {
            metrics.record(start.elapsed());
        }
        Some((asked, answer))
    }
}
/// The worker has one slot. Rotate roles, not tags, because a round change
/// can replace one tag while another has been continuously ready.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ValidationRole {
    #[default]
    Own,
    Current,
    Pending,
}
impl ValidationRole {
    fn next(self) -> Self {
        match self {
            Self::Own => Self::Current,
            Self::Current => Self::Pending,
            Self::Pending => Self::Own,
        }
    }
}

#[derive(Default)]
struct HostWork {
    acquisition: Option<Acquisition>,
    acquire_after: u64,
    validations: Vec<Validation>,
    asker: Asker,
    first_validation: ValidationRole,
    decision: Option<Work<HostTip>>,
    decision_height: Option<BftHeight64>,
    peers: Option<Work<()>>,
}
impl HostWork {
    fn retire(&mut self) {
        // Futures are not detached tasks: dropping these also drops their body
        // ownership. The host must make its side of callbacks cancellation-safe.
        // A validity request already out stays out until it answers; nothing
        // it was for is retained any more, so that answer is dropped.
        self.acquisition = None;
        self.acquire_after = 0;
        self.validations.clear();
        self.first_validation = ValidationRole::default();
        self.decision = None;
        self.decision_height = None;
        self.peers = None;
    }
    /// Advance only on admission. An unanswered check, including a retired
    /// generation's, owns the slot until its answer has been polled.
    fn schedule_validation(
        &mut self,
        host: &HostCallbacks,
        current: Option<BodyTag>,
        pending: Option<BodyTag>,
    ) -> io::Result<()> {
        if self.asker.asked.is_some() {
            return Ok(());
        }
        let mut role = self.first_validation;
        loop {
            let accepted = if role == ValidationRole::Own {
                match &self.acquisition {
                    Some(Acquisition { tag, body: Some(body), .. }) =>
                        self.asker.ask(host, Asked::Own(*tag), body)?,
                    _ => false,
                }
            } else {
                let tag = if role == ValidationRole::Current { current } else { pending };
                if let Some(v) = self.validations.iter_mut().find(|v| v.ready && Some(v.tag) == tag) {
                    let submitted = self.asker.ask(host, Asked::Body(v.tag), &v.value)?;
                    v.ready = !submitted;
                    submitted
                } else {
                    false
                }
            };
            if accepted {
                self.first_validation = role.next();
                break;
            }
            role = role.next();
            if role == self.first_validation {
                break;
            }
        }
        Ok(())
    }
    fn schedule<S: Storage>(
        &mut self,
        engine: &mut Engine<S>,
        host: &HostCallbacks,
        events: &mut Events,
        now: u64,
        config: &RuntimeConfig,
    ) -> io::Result<()> {
        let _timer = config.metrics.as_ref().map(|m| m.host_schedule.start());
        let max_body = config.max_body;
        // Host callbacks can act on retained proposals/decisions without going
        // through Sink; publish their dependencies before handing them out.
        measure(config.metrics.as_ref().map(|m| &m.core_checkpoint), || {
            engine.publication_checkpoint()
        }).map_err(core_error)?;
        let tag = engine.proposal_tag();
        if self
            .acquisition
            .as_ref()
            .is_some_and(|a| Some(a.tag) != tag)
        {
            self.acquisition = None;
        }
        if self.acquisition.is_none() && now >= self.acquire_after {
            if let Some(tag) = tag {
                let propose = host.propose.clone();
                let metrics = config.metrics.clone();
                self.acquisition = Some(Acquisition {
                    tag,
                    work: Some(Box::pin(async move {
                        let body = observe_completion(
                            metrics.as_ref().map(|m| &m.host_propose_completed),
                            async { (propose.0)().await },
                        ).await?;
                        if !measure(metrics.as_ref().map(|m| &m.body_check), || {
                            canonical_body(&body.0, tag.height, max_body)
                        }) {
                            return None;
                        }
                        Some(body)
                    })),
                    body: None,
                });
            }
        }
        // Collect both roles and coalesce retries *before* submission. The
        // same retained generation can serve both roles.
        let d = engine.view().expect("initialized");
        let tags = [d.slot, d.pending.map(|p| p.proposal)].map(|slot| {
            slot.filter(|s| d.statuses[s.index] != Status::Valid)
                .map(|s| (engine.body_tag(s), s))
        });
        self.validations
            .retain(|v| tags.iter().flatten().any(|(tag, _)| *tag == v.tag));
        for (tag, slot) in tags.into_iter().flatten() {
            if let Some(v) = self.validations.iter_mut().find(|v| v.tag == tag) {
                v.ready |= events.retries.contains(&Some(tag));
            } else {
                self.validations.push(Validation {
                    tag,
                    value: Arc::new(BlockValue(engine.storage().body(slot.index).to_vec())),
                    reason: TMStatusReason::None,
                    ready: true,
                });
            }
        }
        events.retries = [None; 2];
        let [current, pending] = tags.map(|entry| entry.map(|(tag, _)| tag));
        self.schedule_validation(host, current, pending)?;
        if d.step == Step::Decided && self.decision_height != Some(d.height) {
            let pending = d.pending.ok_or_else(|| core_error(Error::Corrupt))?;
            let proposal = engine.proposal(pending.proposal);
            let pointer = chain::decision_fat_pointer(
                engine.c(),
                config.active_roster_max_n,
                d.height,
                proposal,
                engine.group(pending.certificate),
            )
            .map_err(core_error)?;
            let value = BlockValue(proposal.body.to_vec());
            self.decision = Some((host.push_decided.0)(value, pointer));
            self.decision_height = Some(d.height);
        }
        Ok(())
    }
    async fn poll<S: Storage>(
        &mut self,
        engine: &mut Engine<S>,
        events: &mut Events,
        now: u64,
        config: &RuntimeConfig,
        host: &HostCallbacks,
    ) -> io::Result<Option<HostTip>> {
        poll_fn(|cx| {
            let _timer = config.metrics.as_ref().map(|m| m.host_poll.start());
            let result = (|| {
                let acquire_after = |now: u64| now
                    .checked_add(config.rho)
                    .ok_or_else(|| core_error(Error::Exhausted));
                if let Some(acquire) = &mut self.acquisition {
                    if let Some(body) = poll_work(&mut acquire.work, cx) {
                        // A callback can complete after chain sync has already
                        // superseded this height. Fence before any new signature.
                        if let Some(tip) = completion_tip(engine, config, host)? {
                            return Ok(Some(tip));
                        }
                        match body {
                            Some(body) if engine.proposal_tag() == Some(acquire.tag) => {
                                acquire.body = Some(Arc::new(body));
                            }
                            _ => {
                                self.acquisition = None;
                                self.acquire_after = acquire_after(now)?;
                            }
                        }
                    }
                }
                // The following schedule pass arbitrates the freed worker
                // among own, current and pending checks.
                let metrics = config.metrics.as_ref().map(|m| &m.host_validate_completed);
                if let Some((asked, (status, reason))) = self.asker.poll(cx, metrics) {
                    if let Some(tip) = completion_tip(engine, config, host)? {
                        return Ok(Some(tip));
                    }
                    // An answer for a body no longer retained is dropped.
                    match asked {
                        Asked::Own(tag) => {
                            if let Some(acquire) = self.acquisition.take_if(|a| a.tag == tag) {
                                if let (Some(body), true) = (acquire.body, engine.proposal_tag() == Some(tag)) {
                                    tolerate_stale(measure(
                                        config.metrics.as_ref().map(|m| &m.core_host_completion),
                                        || engine.supply_proposal(tag, &body.0, status_of(status), events),
                                    ))?;
                                }
                                self.acquire_after = acquire_after(now)?;
                            }
                        }
                        Asked::Body(tag) => {
                            if let Some(validation) = self.validations.iter_mut().find(|v| v.tag == tag) {
                                validation.reason = reason;
                                tolerate_stale(measure(
                                    config.metrics.as_ref().map(|m| &m.core_host_completion),
                                    || engine.validity(tag, status_of(status), events),
                                ))?;
                            }
                        }
                    }
                }
                let tip = poll_work(&mut self.decision, cx);
                poll_work(&mut self.peers, cx);
                if let (Some(tip), Some(height)) = (&tip, self.decision_height) {
                    if tip.height < height {
                        return Err(invalid("host acknowledged decision below its height"));
                    }
                }
                Ok(completion_tip(engine, config, host)?.or(tip))
            })();
            Poll::Ready(result)
        })
        .await
    }
    fn reason(&self, tag: BodyTag) -> TMStatusReason {
        self.validations
            .iter()
            .find(|v| v.tag == tag)
            .map_or(TMStatusReason::None, |v| v.reason)
    }
}
fn completion_tip<S: Storage>(
    engine: &Engine<S>,
    config: &RuntimeConfig,
    host: &HostCallbacks,
) -> io::Result<Option<HostTip>> {
    let Some(tip) = (host.read_tip.0)(zcash_primitives::bft::BftHeight64(0)) else {
        return Ok(None);
    };
    let successor = chain_height(BftHeight64(next(tip.height.0)?))?;
    let height = engine.view().expect("initialized").height;
    if successor > height {
        return Ok(Some(tip));
    }
    if successor == height
        && config
            .chain_config(&tip.next_roster, tip.next_vote_namespace.0)?
            .as_ref()
            != Some(engine.c())
    {
        return Err(invalid("host changed tenderlink configuration at the same height"));
    }
    Ok(None)
}
fn tolerate_stale(result: super::Result<()>) -> io::Result<()> {
    match result {
        Ok(()) | Err(Error::Stale | Error::Invalid) => Ok(()),
        Err(error) => Err(core_error(error)),
    }
}

/// Hello signs this transport session, not an address or an unauthenticated
/// remote-supplied session id. Roster admission is a separate chain check.
/// Signs with `key`'s newest key; a finalizer signs with the version its roster
/// entry names ([`hello_packet_at`]).
pub fn hello_packet(key: impl Into<HotKeys>, handshake: &[u8; 64]) -> Vec<u8> {
    let key = key.into();
    let version = key.newest();
    hello_packet_at(&key, version, handshake).expect("hello signs with a held key")
}
/// The tags, the identity, the tagged hot key of `version`, then its tagged
/// signature of the session and identity.
pub fn hello_packet_at(key: &HotKeys, version: u64, handshake: &[u8; 64]) -> io::Result<Vec<u8>> {
    let public = key
        .public_key(version)
        .ok_or_else(|| invalid("no hot key of the version to sign hello with"))?
        .to_bytes();
    let identity = key.identity();
    let signature = key
        .sign(version, super::context::HELLO, &hello_message(handshake, &identity))
        .map_err(core_error)?;
    let mut bytes = Vec::with_capacity(2 + 32 + public.len() + signature.len());
    bytes.extend_from_slice(&[wire::HELLO_TAG, wire::VERSION]);
    bytes.extend_from_slice(&identity);
    bytes.extend_from_slice(&public);
    bytes.extend_from_slice(signature.as_bytes());
    Ok(bytes)
}
// The identity is signed too: one hot key may serve two identities.
fn hello_message(handshake: &[u8; 64], identity: &Id) -> [u8; 32] {
    let mut h = blake3::Hasher::new_derive_key("Tenderlink STP hello v2");
    h.update(handshake);
    h.update(identity);
    *h.finalize().as_bytes()
}
fn verify_hello(bytes: &[u8], handshake: &[u8; 64], local: PubKeyID) -> Option<(PubKeyID, PublicKey)> {
    if bytes.get(..2)? != [wire::HELLO_TAG, wire::VERSION] {
        return None;
    }
    let identity: Id = bytes.get(2..34)?.try_into().ok()?;
    // STP exposes a symmetric session hash. Never admit our own BFT
    // identity as its remote endpoint, even with a valid session signature.
    if identity == local.0 {
        return None;
    }
    let key_len = Scheme::tagged_public_key_len(*bytes.get(34)?)?;
    let public = PublicKey::from_bytes(bytes.get(34..34 + key_len)?)?;
    let signature = Sig::from_tagged(&bytes[34 + key_len..])?;
    signature
        .verify(&public, super::context::HELLO, &hello_message(handshake, &identity))
        .then_some((PubKeyID(identity), public))
}

// Runtime carry has the same global AND per-peer byte/message bounds as one
// transport pull. These are raw encoded buffers, moved without payload copies.
// A fresh pull can coexist with carry and a refilling consumer hub: at defaults
// carry <= 64 MiB/8192 messages (peer <= 8 MiB/1024), runtime carry + pull <=
// 128 MiB/16384 (peer <= 16 MiB/2048), and with the hub <= 192 MiB/24576
// (peer <= 24 MiB/3072). STP reassembly/rings and decoded/core owners remain
// independently bounded. Queue metadata is bounded by message counts and the
// max_connections peer table, not by N times max_body.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct ReceiveUsage {
    messages: usize,
    bytes: usize,
}
impl ReceiveUsage {
    fn plus(self, other: Self) -> Self {
        Self { messages: self.messages + other.messages, bytes: self.bytes + other.bytes }
    }
    fn fits(self, bytes: usize, limit: Self) -> bool {
        self.messages < limit.messages && bytes <= limit.bytes.saturating_sub(self.bytes)
    }
    fn add(&mut self, bytes: usize) {
        self.messages += 1;
        self.bytes += bytes;
    }
    fn remove(&mut self, bytes: usize) {
        self.messages -= 1;
        self.bytes -= bytes;
    }
    fn pressure(self, bytes: usize, limit: Self) -> (bool, bool) {
        (self.messages >= limit.messages, bytes > limit.bytes.saturating_sub(self.bytes))
    }
    fn reservation(self, class: usize) -> Self {
        // Elastic half-reservations: borrow unused room, including for a single
        // whole-body frame larger than half the cap. Ceil + floor == cap, even
        // for tiny custom limits; never round both classes up to one.
        Self {
            messages: self.messages / 2 + usize::from(class == 0) * (self.messages % 2),
            bytes: self.bytes / 2 + usize::from(class == 0) * (self.bytes % 2),
        }
    }
    fn can_release(self, bytes: usize, reserve: Self, pressure: (bool, bool)) -> bool {
        (!pressure.0 || self.messages > reserve.messages)
            && (!pressure.1 || self.bytes - bytes >= reserve.bytes)
    }
}
#[derive(Default)]
struct ReceiveQueue {
    messages: VecDeque<Vec<u8>>,
    usage: ReceiveUsage,
}
/// Reject impossible tags and fixed-size controls before they can borrow the
/// bounded control queue. Variable-size records still receive full decoding
/// only on their scheduled processing turn.
fn plausible_received(bytes: &[u8]) -> bool {
    let Some(&tag) = bytes.first() else {
        return false;
    };
    match tag {
        wire::STATUS_TAG => {
            bytes.len() == wire::STATUS_BYTES && bytes.get(1) == Some(&wire::VERSION)
        }
        wire::BODY_REQUEST_TAG | wire::BODY_ACK_TAG => {
            bytes.len() == wire::BODY_CONTROL_BYTES && bytes.get(1) == Some(&wire::VERSION)
        }
        wire::HELLO_TAG
        | wire::FRAME_TAG
        | wire::OUTLINED_TAG
        | wire::BODY_RESPONSE_TAG
        | payload::merkle_wire::HAVE
        | payload::merkle_wire::WANT
        | payload::merkle_wire::LEAF => true,
        _ => false,
    }
}
impl ReceiveQueue {
    fn push(&mut self, bytes: Vec<u8>) {
        self.usage.add(bytes.len());
        self.messages.push_back(bytes);
    }
    fn pop(&mut self, tail: bool) -> Vec<u8> {
        let bytes = if tail { self.messages.pop_back() } else { self.messages.pop_front() }
            .expect("nonempty receive class");
        self.usage.remove(bytes.len());
        bytes
    }
}

struct Peer {
    address: STPAddress,
    handshake: [u8; 64],
    generation: u64,
    member: Option<u32>,
    public: Option<PubKeyID>,
    last_hello: Option<u64>,
    last_sequence: Option<u64>,
    /// The peer's newest status and when it came. A finalizer sends its status only to peers whose
    /// hello it took.
    status: Option<(u64, StatusSnapshot)>,
    last_height: BftHeight64,
    last_packet_utc: i64,
    next_control: bool,
    // Owned by this exact connection hash/generation, never inherited by a
    // replacement session or authenticated before its processing turn.
    pending: [ReceiveQueue; 2],
}
impl Peer {
    fn discard_pending(&mut self, usage: &mut [ReceiveUsage; 2], metrics: Option<&RuntimeMetrics>) {
        for (queue, total) in self.pending.iter_mut().zip(usage) {
            if let Some(metrics) = metrics {
                metrics.rejected.add(MessageCounts {
                    messages: queue.usage.messages as u64,
                    bytes: queue.usage.bytes as u64,
                });
            }
            total.messages -= queue.usage.messages;
            total.bytes -= queue.usage.bytes;
            *queue = ReceiveQueue::default();
        }
    }
}
/// Where a finalizer on the current or next roster last proved its identity, and the hot key it
/// proved it with.
struct Finalizer {
    hot_key: PublicKey,
    address: STPAddress,
    session: [u8; 64],
    redial_at: u64,
    redials: u32,
}
const FINALIZER_REDIAL_MIN: u64 = 5_000;
const FINALIZER_REDIAL_MAX: u64 = 300_000;
/// Once signing hellos has taken this long in one exchange, the other sessions wait for the next:
/// a BLINCS signature takes tens of milliseconds, and a hundred new sessions would hold up votes
/// for seconds.
const HELLO_SIGNING_BUDGET: Duration = Duration::from_millis(50);

struct Outgoing {
    key: RequestKey,
    bytes: Vec<u8>,
    permit: Permit,
    class: FrameClass,
    payload: Option<(wire::BodyKey, usize)>,
    live: bool,
}
struct Replies<'a> {
    peers: &'a [Peer],
    handle: &'a ConsumerHandle,
    synthetic: &'a [crate::SyntheticBftPeerLink],
    limits: wire::Limits,
    mode: PayloadMode,
    config: Id,
    outgoing: &'a mut Vec<Outgoing>,
    error: Option<Error>,
}
impl ReplySink for Replies<'_> {
    fn send(&mut self, key: RequestKey, frame: Frame<'_>, permit: Permit) -> Result<(), Permit> {
        let Some(peer) = self
            .peers
            .iter()
            .find(|p| p.member == Some(key.peer) && p.generation == key.generation)
        else {
            return Err(permit);
        };
        // Metadata has its own live queue; a stalled Bulk transfer cannot
        // prevent header/certificate repair or hold its metadata permit hostage.
        let live = self.mode != PayloadMode::Inline;
        let channel = if live { Channel::BftLive } else { Channel::Bulk };
        if self
            .handle
            .send_backlog_bytes(peer.address.connection_key(), channel)
            .or_else(|| synthetic_backlog(self.synthetic, peer.address.connection_key()))
            .unwrap_or(1)
            != 0
        {
            return Err(permit);
        }
        let outlined = live && frame.proposal.is_some();
        let encoded = if outlined {
            wire::encode_outlined(frame, Some(key.sequence), self.config, self.limits)
        } else {
            wire::encode_frame(frame, Some(key.sequence), self.limits)
        };
        match encoded {
            Ok(bytes) => {
                self.outgoing.push(Outgoing {
                    key,
                    bytes,
                    permit,
                    class: FrameClass::of(frame),
                    payload: if outlined { None } else { frame.proposal.map(|p| (wire::BodyKey {
                        config: self.config, height: p.header.content.height, id: p.header.content.id,
                    }, p.body.len())) },
                    live,
                });
                Ok(())
            }
            Err(error) => {
                self.error = Some(error);
                Err(permit)
            }
        }
    }
}
// A deliberately narrow test-only handoff: production exchange still builds
// its real push, and receive still consumes the ordered pull on the next pass.
#[cfg(test)]
#[derive(Default)]
struct PassReplay {
    times: VecDeque<u64>,
    pulls: VecDeque<NetworkThreadPull>,
    pushes: Vec<NetworkThreadPush>,
}
#[cfg(test)]
impl PassReplay {
    fn service(&mut self, push: NetworkThreadPush) -> Option<NetworkThreadPull> {
        self.pushes.push(push);
        Some(self.pulls.pop_front().expect("script has one pull per exchange"))
    }
}

struct Network {
    handle: ConsumerHandle,
    pull: NetworkThreadPull,
    #[cfg(test)]
    replay: Option<Arc<std::sync::Mutex<PassReplay>>>,
    peers: Vec<Peer>,
    /// Each live session's hello and the key version it was signed with, signed once and resent.
    /// It outlives the session's `Peer`, which every rotation drops unless it proved a finalizer.
    hellos: HashMap<[u8; 64], (u64, Vec<u8>)>,
    generation: u64,
    candidate_cursor: Option<ConnectionKey>,
    rotate_at: u64,
    rx_cursor: usize,
    rx_evict_cursor: usize,
    rx_admission: receive_admission::RefusedHeads,
    rx_usage: [ReceiveUsage; 2],
    rx_limit: ReceiveUsage,
    rx_peer_limit: ReceiveUsage,
    receiver: Receiver,
    responder: Responder,
    payload: payload::PayloadState,
    incoming: AdmissionBudget,
    outgoing: Vec<Outgoing>,
    sequence: u64,
    /// Without its sets of votes.
    last_status: Option<StatusSnapshot>,
    status_at: u64,
    dial_at: u64,
    addresses: BftAddressMap,
    current_roster: Vec<(PubKeyID, PublicKey)>,
    next_roster: Arc<[(PubKeyID, PublicKey)]>,
    /// Only keys on one of the two rosters, which bounds it.
    finalizers: HashMap<PubKeyID, Finalizer>,
    conflicts: Vec<VoteConflict>,
    conflict_scope: Option<(BftHeight64, u64)>,
    synthetic: Vec<crate::SyntheticBftPeerLink>,
}

// Keep the runtime and the deterministic transport tests on the same dial schedule.
pub(crate) fn request_missing_seeds(
    seeds: &[STPAddress],
    push: &mut NetworkThreadPush,
    dial_at: &mut u64,
    now: u64,
) -> io::Result<()> {
    if now >= *dial_at {
        push.initiate_connections.extend(
            seeds.iter().filter(|address| {
                !push.wanted_connections.iter()
                    .any(|(old, _)| old.connection_key() == address.connection_key())
            }).cloned(),
        );
        *dial_at = now.checked_add(1_000).ok_or_else(|| core_error(Error::Exhausted))?;
    }
    Ok(())
}

impl Network {
    fn new(config: &RuntimeConfig) -> io::Result<Self> {
        let handle = config.transport.attach(Consumer::Bft);
        let transport = handle.limits();
        if config.fair_receive_admission {
            receive_admission::validate_limits(
                ReceiveUsage {
                    messages: transport.consumer_inbox_messages,
                    bytes: transport.consumer_inbox_bytes,
                },
                ReceiveUsage {
                    messages: transport.consumer_inbox_peer_messages,
                    bytes: transport.consumer_inbox_peer_bytes,
                },
            )?;
        }
        let mut max_frame = config.limits().max_frame_bytes().map_err(core_error)?
            .max(config.limits().max_outlined_bytes().map_err(core_error)?);
        if let PayloadMode::Merkle { leaf_bytes } = config.payload_mode {
            payload::merkle_wire::encoded_byte_limit(config.max_body, config.max_outgoing).map_err(core_error)?;
            max_frame = max_frame.max(payload::merkle_wire::max_frame_bytes(config.max_body, leaf_bytes).map_err(core_error)?);
        }
        if config.max_connections == 0
            || config.max_connections > u32::MAX as usize
            || config.max_connections < config.max_members
            || config.max_incoming == 0
            || config.max_receive_per_tick == 0
            || config.seeds.len() > config.max_connections
            || config.max_body == 0
            || config.poll_interval.is_zero()
            || config.status_interval.is_zero()
            || max_frame > transport.max_message_size
            || max_frame > transport.peer_outbox_bytes
            || transport.consumer_inbox_messages == 0
            || transport.consumer_inbox_bytes == 0
            || transport.consumer_inbox_peer_messages == 0
            || transport.consumer_inbox_peer_bytes == 0
            || transport.max_inbound_connections == 0
        {
            return Err(invalid("tenderlink runtime/transport limits are inconsistent"));
        }
        let receiver = Receiver::try_new(ReceiverConfig {
            max_peers: config.max_members,
            max_requests: config.max_requests,
            request_timeout: config.request_timeout,
            status_ttl: config.status_ttl,
        })
        .ok_or_else(|| invalid("invalid tenderlink receiver limits"))?;
        let responder = Responder::try_new(SenderConfig {
            max_peers: config.max_members,
            max_outgoing: config.max_outgoing,
            request_timeout: config.request_timeout,
            status_ttl: config.status_ttl,
        })
        .ok_or_else(|| invalid("invalid tenderlink responder limits"))?;
        Ok(Self {
            handle,
            pull: NetworkThreadPull::default(),
            #[cfg(test)]
            replay: config.replay.clone(),
            peers: Vec::new(),
            hellos: HashMap::new(),
            generation: 0,
            candidate_cursor: None,
            rotate_at: 0,
            rx_cursor: 0,
            rx_evict_cursor: 0,
            rx_admission: Default::default(),
            rx_usage: Default::default(),
            rx_limit: ReceiveUsage { messages: transport.consumer_inbox_messages, bytes: transport.consumer_inbox_bytes },
            rx_peer_limit: ReceiveUsage { messages: transport.consumer_inbox_peer_messages, bytes: transport.consumer_inbox_peer_bytes },
            receiver,
            responder,
            payload: payload::PayloadState::default(),
            incoming: AdmissionBudget::new(config.max_incoming),
            outgoing: Vec::new(),
            sequence: 0,
            last_status: None,
            status_at: 0,
            dial_at: 0,
            addresses: BftAddressMap::new(),
            current_roster: Vec::new(),
            next_roster: Arc::from([]),
            finalizers: HashMap::new(),
            conflicts: Vec::new(),
            conflict_scope: None,
            synthetic: Vec::new(),
        })
    }
    fn reset_scope(&mut self, config: &RuntimeConfig) {
        self.discard_inactive_inbox(config);
        self.payload.clear();
        // Keep schedulers and their budgets; remove only retired roster metadata.
        for peer in &mut self.peers {
            if let Some(member) = peer.member.take() {
                self.receiver.remove(member);
                self.responder.remove(member);
            }
            peer.public = None;
            peer.last_sequence = None;
            peer.status = None;
            peer.last_hello = None;
        }
        self.outgoing.clear();
        self.last_status = None;
        self.status_at = 0;
        self.conflicts.clear();
        self.conflict_scope = None;
    }
    fn set_rosters(&mut self, current: &[SortedRosterMember], next: Arc<[(PubKeyID, PublicKey)]>) {
        if self.next_roster == next
            && self.current_roster.iter().map(|(id, key)| (id, key)).eq(current.iter().map(|m| (&m.pub_key, &m.hot_key)))
        {
            return;
        }
        self.current_roster = current.iter().map(|m| (m.pub_key, m.hot_key.clone())).collect();
        self.next_roster = next;
        let mut finalizers = std::mem::take(&mut self.finalizers);
        finalizers.retain(|identity, f| self.tier_of(identity, &f.hot_key) > PeerTier::Other);
        self.finalizers = finalizers;
    }
    /// A hello binds an identity only to the hot key it signs with, and anyone can sign a hello
    /// naming any identity with a key of their own: only the pair the roster seats proves a
    /// finalizer.
    fn tier_of(&self, identity: &PubKeyID, hot_key: &PublicKey) -> PeerTier {
        let seated = |(id, key): &(PubKeyID, PublicKey)| id == identity && key == hot_key;
        if self.current_roster.iter().any(seated) {
            PeerTier::CurrentRoster
        } else if self.next_roster.iter().any(seated) {
            PeerTier::NextRoster
        } else {
            PeerTier::Other
        }
    }
    /// Record that `public` proved itself with `hot_key` on this session. Of several live
    /// sessions that prove one identity, the one votes travel on counts, so a finalizer holds one
    /// kept slot at most.
    fn note_finalizer(&mut self, public: PubKeyID, hot_key: &PublicKey, index: usize) {
        if self.tier_of(&public, hot_key) == PeerTier::Other {
            return;
        }
        let Peer { address, handshake, .. } = &self.peers[index];
        if let Some(old) = self.finalizers.get(&public) {
            let live = self.pull.current_connections.iter().any(|(address, hash)| {
                address.connection_key() == old.address.connection_key() && *hash == old.session
            });
            if live && old.session <= *handshake {
                return;
            }
        }
        self.finalizers.insert(public, Finalizer {
            hot_key: hot_key.clone(),
            address: address.clone(),
            session: *handshake,
            redial_at: 0,
            redials: 0,
        });
    }
    /// Redial finalizers we lost, and return which sessions are finalizers' and where finalizers
    /// last were, as [`ConsumerHandle::set_finalizers`] takes them.
    fn keep_finalizers(
        &mut self,
        config: &RuntimeConfig,
        push: &mut NetworkThreadPush,
        now: u64,
    ) -> (Vec<(ConnectionKey, [u8; 64], PeerTier)>, HashMap<ConnectionKey, PeerTier>) {
        let mut order: Vec<_> =
            self.finalizers.iter().map(|(key, f)| (std::cmp::Reverse(self.tier_of(key, &f.hot_key)), *key)).collect();
        order.sort_unstable_by_key(|(tier, key)| (*tier, key.0));
        let mut proved = Vec::with_capacity(order.len());
        let mut addresses = HashMap::with_capacity(order.len());
        for (std::cmp::Reverse(tier), key) in order {
            let finalizer = self.finalizers.get_mut(&key).expect("listed from this map");
            let connection = finalizer.address.connection_key();
            addresses.entry(connection).or_insert(tier);
            if let Some((_, hash)) = push.wanted_connections.iter().find(|(a, _)| a.connection_key() == connection) {
                if *hash == finalizer.session {
                    proved.push((connection, *hash, tier));
                    finalizer.redial_at = now.saturating_add(FINALIZER_REDIAL_MIN);
                    finalizer.redials = 0;
                }
            } else if now >= finalizer.redial_at && !config.seeds.contains(&finalizer.address) {
                push.initiate_connections.push(finalizer.address.clone());
                let wait = (FINALIZER_REDIAL_MIN << finalizer.redials.min(6)).min(FINALIZER_REDIAL_MAX);
                finalizer.redial_at = now.saturating_add(wait);
                finalizer.redials = finalizer.redials.saturating_add(1);
            }
        }
        (proved, addresses)
    }
    fn sessions(&mut self, config: &RuntimeConfig, now: u64) -> io::Result<()> {
        // Roster identities keep their place. Unauthenticated/base-only sessions
        // get a finite hello window, then rotate without closing the shared STP
        // connection. A stable key cursor prevents the first base peers winning
        // every window when the transport has more sessions than our BFT bound.
        self.peers.retain_mut(|peer| {
            let keep = (now < self.rotate_at || peer.member.is_some())
                && self.pull.current_connections.iter().any(|(address, hash)| {
                    address.connection_key() == peer.address.connection_key() && *hash == peer.handshake
                });
            if !keep {
                peer.discard_pending(&mut self.rx_usage, config.metrics.as_deref());
            }
            keep
        });
        if now >= self.rotate_at {
            self.rotate_at = now
                .checked_add(2_000)
                .ok_or_else(|| core_error(Error::Exhausted))?;
            let connections = &self.pull.current_connections;
            self.hellos.retain(|session, _| connections.iter().any(|(_, hash)| hash == session));
        }
        self.pull
            .current_connections
            .sort_unstable_by_key(|(address, _)| address.connection_key());
        let connections = &self.pull.current_connections;
        let start = self.candidate_cursor.map_or(0, |cursor| {
            connections.partition_point(|(address, _)| address.connection_key() <= cursor)
        });
        for (address, handshake) in connections[start..].iter().chain(&connections[..start]) {
            if self.peers.len() == config.max_connections {
                break;
            }
            if self
                .peers
                .iter()
                .any(|p| p.address.connection_key() == address.connection_key())
            {
                continue;
            }
            self.candidate_cursor = Some(address.connection_key());
            self.generation = next(self.generation)?;
            self.peers.push(Peer {
                address: address.clone(),
                handshake: *handshake,
                generation: self.generation,
                member: None,
                public: None,
                last_hello: None,
                last_sequence: None,
                status: None,
                last_height: BftHeight64(0),
                last_packet_utc: 0,
                next_control: true,
                pending: Default::default(),
            });
        }
        Ok(())
    }
    fn retain_received(&mut self, index: usize, bytes: Vec<u8>, config: &RuntimeConfig) {
        let class = receive_admission::class(&bytes);
        if !self.make_receive_room(index, class, &bytes, config) {
            if config.fair_receive_admission {
                let peer = &self.peers[index];
                if peer.address.key.len() == 32 && peer.pending[class].usage.messages == 0
                    && receive_admission::eligible(self.rx_limit, self.rx_peer_limit, class, bytes.len())
                {
                    self.rx_admission.refused(peer.generation, class);
                }
            }
            if let Some(metrics) = &config.metrics {
                metrics.scheduler_budget_discarded.record(bytes.len());
            }
            return;
        }
        if config.fair_receive_admission {
            self.rx_admission.accepted(self.peers[index].generation, class);
        }
        self.rx_usage[class].add(bytes.len());
        self.peers[index].pending[class].push(bytes);
    }
    fn make_receive_room(&mut self, index: usize, class: usize, packet: &[u8], config: &RuntimeConfig) -> bool {
        let bytes = packet.len();
        let total = self.rx_usage[0].plus(self.rx_usage[1]);
        let peer_total = self.peers[index].pending[0].usage.plus(self.peers[index].pending[1].usage);
        if total.fits(bytes, self.rx_limit) && peer_total.fits(bytes, self.rx_peer_limit) {
            return true;
        }
        let pressure = total.pressure(bytes, self.rx_limit);
        let peer_pressure = peer_total.pressure(bytes, self.rx_peer_limit);
        let opposite = 1 - class;
        let reserve = self.rx_limit.reservation(opposite);
        let peer_reserve = self.rx_peer_limit.reservation(opposite);
        // Conservative overflow policy: reclaim ONE sufficient whole tail from
        // the opposite class, never a FIFO head while a later tail exists. Its
        // removal must preserve both global and donor-peer reservations in each
        // pressured resource (count/bytes independently). No suitable tail means
        // reject incoming unchanged, even if several evictions could make room.
        // This scans only bounded peer metadata, never all messages, and cannot
        // partially evict traffic then reject the incoming frame anyway.
        let n = self.peers.len();
        let victim = (0..n).map(|i| (self.rx_evict_cursor + i) % n).find(|&i| {
            if peer_pressure != (false, false) && i != index {
                return false;
            }
            let queue = &self.peers[i].pending[opposite];
            let Some(tail) = queue.messages.back() else { return false };
            let mut after = total;
            after.remove(tail.len());
            if !after.fits(bytes, self.rx_limit) {
                return false;
            }
            let donor_pressure = if i == index {
                let mut after = peer_total;
                after.remove(tail.len());
                if !after.fits(bytes, self.rx_peer_limit) {
                    return false;
                }
                (pressure.0 || peer_pressure.0, pressure.1 || peer_pressure.1)
            } else { pressure };
            queue.usage.can_release(tail.len(), peer_reserve, donor_pressure)
                && self.rx_usage[opposite].can_release(tail.len(), reserve, pressure)
        });
        if let Some(victim) = victim {
            self.discard_received_tail(victim, opposite, config);
            self.rx_evict_cursor = (victim + 1) % n;
            return true;
        }
        // One status from an authenticated finalizer may displace a queued
        // control from an unauthenticated session. This preserves both bounds
        // and the opposite-class reservation. It cannot displace another
        // authenticated peer or grant unlimited priority to repeated statuses.
        if class == 0
            && packet.first() == Some(&wire::STATUS_TAG)
            && self.peers[index].member.is_some()
            && peer_total.messages == 0
            && peer_total.fits(bytes, self.rx_peer_limit)
        {
            let victim = (0..n)
                .map(|i| (self.rx_evict_cursor + i) % n)
                .find(|&i| {
                    if self.peers[i].member.is_some() {
                        return false;
                    }
                    let Some(tail) = self.peers[i].pending[0].messages.back() else {
                        return false;
                    };
                    let mut after = total;
                    after.remove(tail.len());
                    after.fits(bytes, self.rx_limit)
                });
            if let Some(victim) = victim {
                self.discard_received_tail(victim, 0, config);
                self.rx_evict_cursor = (victim + 1) % n;
                return true;
            }
        }
        false
    }
    fn discard_received_tail(&mut self, index: usize, class: usize, config: &RuntimeConfig) {
        let bytes = self.peers[index].pending[class].pop(true);
        self.rx_usage[class].remove(bytes.len());
        if let Some(metrics) = &config.metrics {
            metrics.scheduler_budget_discarded.record(bytes.len());
        }
    }
    fn discard_inactive_inbox(&mut self, config: &RuntimeConfig) {
        self.rx_admission = Default::default();
        for peer in &mut self.peers {
            peer.discard_pending(&mut self.rx_usage, config.metrics.as_deref());
        }
        if let Some(metrics) = &config.metrics {
            for (_, bytes) in &self.pull.received_unreliable_messages {
                metrics.rejected.record(bytes.len());
            }
        }
        self.pull.received_unreliable_messages.clear();
    }
    fn receive<S: Storage>(
        &mut self,
        engine: &mut Engine<S>,
        config: &RuntimeConfig,
        events: &mut Events,
        local: PubKeyID,
        now: u64,
    ) -> io::Result<()> {
        let _timer = config.metrics.as_ref().map(|m| m.network_receive.start());
        self.payload.sync(engine, &self.peers, now);
        if matches!(config.payload_mode, PayloadMode::Merkle { .. }) {
            self.payload.sync_merkle(engine, &self.peers, now);
        }
        let scope = engine.view().map(|d| (d.height, d.round));
        if self.conflict_scope != scope {
            self.conflicts.clear();
            self.conflict_scope = scope;
        }
        // Only classify the independently byte/count-bounded transport handoff.
        // Move, never copy, bytes into a bounded session-owned carry queue. All
        // decoding, authentication and core work still happen below, at service
        // time, under the same per-tick budget (including cached completions).
        if config.fair_receive_admission {
            self.pull.received_unreliable_messages = self.rx_admission.reorder(
                &self.peers, std::mem::take(&mut self.pull.received_unreliable_messages), self.rx_limit, self.rx_peer_limit);
        }
        // Index the bounded current session table once, rather than scanning it
        // for every packet in a saturated pull.
        let current: HashMap<_, _> = self.peers.iter().enumerate()
            .map(|(index, peer)| (peer.address.connection_key(), index)).collect();
        while let Some((connection, bytes)) = self.pull.received_unreliable_messages.pop_front() {
            let Some(&index) = current.get(&connection) else {
                if let Some(metrics) = &config.metrics {
                    metrics.rejected.record(bytes.len());
                }
                continue;
            };
            if !plausible_received(&bytes) {
                if let Some(metrics) = &config.metrics {
                    metrics.rejected.record(bytes.len());
                }
                continue;
            }
            self.retain_received(index, bytes, config);
        }
        let completed = self.complete_cached_payloads(engine, config, events)?;
        for _ in completed..config.max_receive_per_tick {
            let n = self.peers.len();
            let Some(index) = (0..n)
                .map(|i| (self.rx_cursor + i) % n)
                .find(|&i| self.peers[i].pending.iter().any(|q| !q.messages.is_empty()))
            else {
                break;
            };
            self.rx_cursor = (index + 1) % n;
            let preferred = usize::from(!self.peers[index].next_control);
            let class = if self.peers[index].pending[preferred].messages.is_empty() {
                1 - preferred
            } else {
                preferred
            };
            self.peers[index].next_control = class != 0;
            let bytes = self.peers[index].pending[class].pop(false);
            self.rx_usage[class].remove(bytes.len());
            let mut outcome = ReceiveOutcome {
                metrics: config.metrics.as_deref(),
                bytes: bytes.len(),
                processed: false,
            };
            if bytes.first() == Some(&wire::HELLO_TAG) {
                if let Some((public, hot_key)) = verify_hello(&bytes, &self.peers[index].handshake, local) {
                    self.note_finalizer(public, &hot_key, index);
                    if let Some(member) = engine
                        .c()
                        .members()
                        .iter()
                        .position(|m| m.identity == public.0 && m.hot_key == hot_key)
                    {
                        if self.peers[index].public.is_some_and(|old| old != public) {
                            continue;
                        }
                        // The handshake hash is shared by both endpoints. Pick
                        // the same session even when their hellos arrive in
                        // opposite orders after simultaneous dials.
                        if let Some(old) = self
                            .peers
                            .iter()
                            .enumerate()
                            .position(|(i, p)| i != index && p.member == Some(member as u32))
                        {
                            if self.peers[old].handshake <= self.peers[index].handshake {
                                continue;
                            }
                            self.peers[old].member = None;
                            self.peers[old].public = None;
                            self.peers[old].last_sequence = None;
                            self.peers[old].status = None;
                            self.peers[old].discard_pending(&mut self.rx_usage, config.metrics.as_deref());
                            self.receiver.remove(member as u32);
                            self.responder.remove(member as u32);
                        }
                        let peer = &mut self.peers[index];
                        peer.public = Some(public);
                        peer.member = Some(member as u32);
                        outcome.processed = true;
                    }
                }
                continue;
            }
            let peer = &mut self.peers[index];
            let Some(member) = peer.member else {
                continue;
            };
            peer.last_packet_utc = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                .min(i64::MAX as u64) as i64;
            match bytes.first() {
                Some(tag) if *tag == wire::STATUS_TAG => {
                    let Ok(status) = wire::decode_status(&bytes) else {
                        continue;
                    };
                    if peer.last_sequence.is_some_and(|old| status.sequence <= old)
                        || status.request.is_some_and(|token| token > status.sequence)
                    {
                        continue;
                    }
                    peer.last_sequence = Some(status.sequence);
                    peer.status = Some((now, status.snapshot));
                    peer.last_height = status.snapshot.height;
                    let update = StatusUpdate {
                        peer: member,
                        generation: peer.generation,
                        sequence: status.sequence,
                        status: status.snapshot,
                    };
                    self.payload.status_hint(member, peer.generation, status.snapshot);
                    let _ = self.receiver.update(update, now);
                    let _ = self.responder.update(
                        RequestStatus {
                            update,
                            request: status.request,
                        },
                        now,
                    );
                    outcome.processed = true;
                }
                Some(tag) if *tag == wire::FRAME_TAG => {
                    let Some(_permit) = self.incoming.try_acquire() else {
                        continue;
                    };
                    let Ok(mut decoded) = wire::decode_frame(&bytes, config.limits()) else {
                        continue;
                    };
                    let request = decoded.request;
                    let generation = peer.generation;
                    let mut only_votes = false;
                    decoded.keep_verified_cosigs(engine.c(), engine.keys().watch(), engine.view().map(|d| d.height));
                    // Request tokens classify replies, never gate a late or
                    // unsolicited authenticated complete frame's validity.
                    outcome.processed = decoded.with_frame(|frame| {
                        only_votes = frame.proposal.is_none();
                        payload::complete(engine, frame, events, &mut self.conflicts, config)
                    })?;
                    if let Some(sequence) = request.filter(|_| only_votes && outcome.processed) {
                        self.receiver.answered_with_votes(RequestKey { peer: member, generation, sequence });
                    }
                }
                Some(&wire::OUTLINED_TAG | &wire::BODY_REQUEST_TAG | &wire::BODY_RESPONSE_TAG | &wire::BODY_ACK_TAG
                    | &payload::merkle_wire::HAVE | &payload::merkle_wire::WANT | &payload::merkle_wire::LEAF) => {
                    let generation = peer.generation;
                    let Some(_permit) = self.incoming.try_acquire() else { continue };
                    outcome.processed = self.receive_payload(engine, config, events, member, generation, &bytes, now)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn exchange<S: Storage>(
        &mut self,
        mut engine: Option<&mut Engine<S>>,
        config: &RuntimeConfig,
        key: &HotKeys,
        events: &mut Events,
        now: u64,
    ) -> io::Result<()> {
        let _timer = config.metrics.as_ref().map(|m| m.network_exchange.start());
        // Hello names the key the roster has for us, or our newest outside it.
        let hello_version = engine
            .as_deref()
            .and_then(|e| e.local_index().map(|i| e.c().members()[i].key_version))
            .unwrap_or_else(|| key.newest());
        // Status, evidence and Merkle attestations read Engine directly. Do not
        // sign/offer them from uncommitted publication state after a failure.
        if let Some(engine) = engine.as_deref_mut() {
            measure(config.metrics.as_ref().map(|m| &m.core_checkpoint), || {
                engine.publication_checkpoint()
            }).map_err(core_error)?;
        }
        // Accumulate locally so a pre-handoff error never records an offer.
        let mut offered = config.metrics.as_ref().map(|_| OfferedMetrics::default());
        let mut payload_offered = PayloadMetricsSnapshot::default();
        let mut push = NetworkThreadPush {
            // Never omit a base-protocol connection merely because the bounded
            // BFT peer table did not admit it: omission is a shared-session kill.
            wanted_connections: std::mem::take(&mut self.pull.current_connections),
            ..Default::default()
        };
        request_missing_seeds(&config.seeds, &mut push, &mut self.dial_at, now)?;
        let (proved, addresses) = self.keep_finalizers(config, &mut push, now);
        self.handle.set_finalizers(&proved, addresses);
        let mut signing_hellos = Duration::ZERO;
        for peer in &mut self.peers {
            // A hello carries a key and a signature, so repeating it to a whole roster is dear. A
            // peer whose statuses still arrive has ours.
            let signed = self.hellos.get(&peer.handshake).is_some_and(|(version, _)| *version == hello_version);
            let taken = signed && peer.status.is_some_and(|(at, _)| now.saturating_sub(at) < 1_000);
            if peer
                .last_hello
                .is_none_or(|old| now.saturating_sub(old) >= 1_000 && !taken)
            {
                if !signed {
                    if signing_hellos >= HELLO_SIGNING_BUDGET {
                        continue;
                    }
                    let started = Instant::now();
                    let hello = hello_packet_at(key, hello_version, &peer.handshake)?;
                    self.hellos.insert(peer.handshake, (hello_version, hello));
                    signing_hellos += started.elapsed();
                }
                let bytes = self.hellos[&peer.handshake].1.clone();
                if let Some(counts) = &mut offered {
                    counts.hello.record(bytes.len());
                }
                push.send_unreliable
                    .push((peer.address.connection_key(), bytes));
                peer.last_hello = Some(now);
            }
        }
        if let Some(engine) = engine.as_deref_mut() {
            self.payload.sync(engine, &self.peers, now);
            match config.payload_mode {
                PayloadMode::Inline => {},
                PayloadMode::Outlined => measure(config.metrics.as_ref().map(|m| &m.payload_offer), || {
                    self.payload.offer(engine, &self.peers, |connection| self.handle.send_backlog_bytes(connection, Channel::Bulk).or_else(|| synthetic_backlog(&self.synthetic, connection)) == Some(0), config, now, &mut push, &mut payload_offered)
                })?,
                PayloadMode::Merkle { .. } => {}, // Shards reserve after all other staged offers below.
            }
            let status = engine.status();
            // Votes arrive one by one, so a changed set of them waits for the interval: a status to
            // every peer for each vote would be quadratic traffic at every node.
            let news = status.map(|s| StatusSnapshot { prevotes: 0, precommits: 0, ..s });
            if news != self.last_status || now >= self.status_at {
                if let Some(snapshot) = status {
                    self.sequence = next(self.sequence)?;
                    self.receiver
                        .poll(snapshot, self.sequence, now)
                        .map_err(core_error)?;
                    let retries = self.receiver.retry_news();
                    let identity = |member: u32| {
                        let public = self.peers.iter().find(|p| p.member == Some(member)).and_then(|p| p.public);
                        public.map(|id| hex::encode(&id.0[..4])).unwrap_or_default()
                    };
                    // The first doubling is routine, and so is every one before the round starts, when
                    // peers have nothing to send.
                    let routine = config.request_timeout.saturating_mul(2);
                    let waiting = snapshot.step == Step::PreRound;
                    if let Some((member, delay)) = retries.doubled.filter(|(_, delay)| !waiting && *delay > routine) {
                        tracing::info!(
                            name: "bft.request_delay_doubled",
                            height = snapshot.height.0,
                            round = snapshot.round,
                            step = ?snapshot.step,
                            peer = %identity(member),
                            delay_seconds = delay as f64 / 1000.0,
                            "a peer left an evidence request unanswered, so the next one to it waits longer",
                        );
                    }
                    if let Some((member, left)) = retries.cleared {
                        tracing::info!(
                            name: "bft.request_delay_cleared",
                            height = snapshot.height.0,
                            round = snapshot.round,
                            peer = %identity(member),
                            left_seconds = left as f64 / 1000.0,
                            "a round started, so every peer can be asked for evidence at once",
                        );
                    }
                    for peer in &self.peers {
                        if let Some(member) = peer.member {
                            let request = self.receiver.request_for(member);
                            let bytes = wire::encode_status(wire::WireStatus {
                                sequence: self.sequence,
                                request,
                                snapshot,
                            })
                            .map_err(core_error)?;
                            if let Some(counts) = &mut offered {
                                counts.status.record(bytes.len());
                                counts.status_request_messages = counts
                                    .status_request_messages
                                    .saturating_add(u64::from(request.is_some()));
                            }
                            push.send_unreliable
                                .push((peer.address.connection_key(), bytes));
                        }
                    }
                }
                self.last_status = news;
                self.status_at = now
                    .checked_add(millis(config.status_interval)?)
                    .ok_or_else(|| core_error(Error::Exhausted))?;
            }
            for vote in events.votes.iter_mut().filter_map(Option::take) {
                if engine.view().is_none_or(|d| {
                    d.height != vote.content.height || d.round != vote.content.round
                }) {
                    continue;
                }
                let bytes = wire::encode_frame(
                    Frame {
                        message: Message::Ordinary,
                        outer: Some(&vote),
                        proposal: None,
                        groups: &[],
                    },
                    None,
                    config.limits(),
                )
                .map_err(core_error)?;
                // The engine repeats its votes until the round ends; only peers without them get them.
                let config_hash = engine.c().hash();
                let lacks = |p: &&Peer| {
                    p.member.is_some()
                        && !p.status.is_some_and(|(_, s)| s.config == config_hash && s.holds(&vote.content))
                };
                for peer in self.peers.iter().filter(lacks) {
                    if let Some(counts) = &mut offered {
                        counts.bare_votes.record(bytes.len());
                    }
                    push.send_unreliable
                        .push((peer.address.connection_key(), bytes.clone()));
                }
            }
            let mut sink = Replies {
                peers: &self.peers,
                handle: &self.handle,
                synthetic: &self.synthetic,
                limits: config.limits(),
                mode: config.payload_mode,
                config: engine.c().hash(),
                outgoing: &mut self.outgoing,
                error: None,
            };
            self.responder
                .poll(engine, now, &mut sink)
                .map_err(core_error)?;
            if let Some(error) = sink.error {
                return Err(core_error(error));
            }
        }
        let mut handoff_permits = Vec::with_capacity(self.outgoing.len());
        for Outgoing {
            key,
            bytes,
            permit,
            class,
            payload,
            live,
        } in self.outgoing.drain(..)
        {
            if let Some(peer) = self
                .peers
                .iter()
                .find(|p| p.member == Some(key.peer) && p.generation == key.generation)
            {
                if let Some(counts) = &mut offered {
                    class.record(counts, bytes.len());
                }
                if bytes.first() == Some(&wire::OUTLINED_TAG) && class == FrameClass::Evidence {
                    payload_offered.outlined_evidence_bytes = payload_offered.outlined_evidence_bytes.saturating_add(bytes.len() as u64);
                }
                if let Some((body_key, len)) = payload {
                    self.payload.body_offer(key.peer, key.generation, body_key, len, &mut payload_offered);
                }
                if live { push.send_unreliable.push((peer.address.connection_key(), bytes)); }
                else { push.send_bulk.push((peer.address.connection_key(), bytes)); }
                handoff_permits.push(permit);
            }
        }
        if let (Some(engine), PayloadMode::Merkle { leaf_bytes }) = (engine, config.payload_mode) {
            let mut capacity = [self.handle.send_capacity_snapshot(Channel::BftLive), self.handle.send_capacity_snapshot(Channel::Bulk)];
            add_synthetic_capacity(&mut capacity, &self.synthetic, &self.handle);
            measure(config.metrics.as_ref().map(|m| &m.payload_offer), || {
                self.payload.offer_merkle(engine, &self.peers, key, &capacity, config, now, &mut push, &mut payload_offered, leaf_bytes)
            })?;
        }
        // Cover both the synthetic peer path and STP, including queued votes,
        // recovery replays and requested evidence. STP may deliver earlier offers later.
        let permit = config.participation.permit().map_err(core_error)?;
        if !push.send_unreliable.is_empty() || !push.send_bulk.is_empty() || !push.send_bft_live.is_empty() {
            record_output(Output::Handoff);
        }
        if let (Some(metrics), Some(counts)) = (&config.metrics, offered) {
            metrics.offer(counts);
            metrics.payload.offer(payload_offered);
        }
        // Synthetic peers sit on this side of the transport: their packets bypass it both ways,
        // and the transport is never asked to keep a connection to them.
        self.synthetic.extend(crate::SYNTHETIC_BFT_PEERS_TO_ATTACH.lock().unwrap().drain(..));
        if !self.synthetic.is_empty() {
            let synthetic = &self.synthetic;
            for messages in [&mut push.send_unreliable, &mut push.send_bulk] {
                messages.retain(|(key, packet)| {
                    let Some(peer) = synthetic.iter().find(|p| p.address.connection_key() == *key) else { return true };
                    let _ = peer.outbound.send(packet.clone());
                    false
                });
            }
            push.wanted_connections.retain(|(address, _)| !synthetic.iter().any(|p| p.address == *address));
        }
        self.pull = measure(config.metrics.as_ref().map(|m| &m.transport_service), || {
            #[cfg(test)]
            if let Some(script) = &self.replay {
                return script.lock().unwrap().service(push);
            }
            self.handle.service(push)
        }).ok_or_else(|| io::Error::other("tenderlink shared transport stopped"))?;
        drop(permit);
        // Observe the native input before the test harness appends synthetic peers.
        if crate::PUBLISH_ENGINE_VIEW.load(Ordering::Relaxed) && network_trace::finality::feedback_enabled() {
            for (sender, packet) in &self.pull.received_unreliable_messages {
                if packet.first() != Some(&wire::FRAME_TAG) { continue; }
                if let Some((_, epoch)) = self.pull.current_connections.iter().find(|(addr, _)| addr.connection_key() == *sender) {
                    network_trace::finality::feedback(|| format!("NativeLiveReceive {} {} {}",
                        blake3::hash(epoch).to_hex(), packet.len(), blake3::hash(packet).to_hex()));
                }
            }
        }
        for peer in &self.synthetic {
            let key = peer.address.connection_key();
            self.pull.current_connections.push((peer.address.clone(), peer.handshake_hash));
            self.pull.received_unreliable_messages.extend(peer.inbound.try_iter().map(|packet| (key, packet)));
        }
        // App buffers were MOVED, not cloned, into the separately bounded
        // transport owner. Keep permits through the handoff, not a fake ACK.
        drop(handoff_permits);
        if let Some(metrics) = &config.metrics {
            for (_, bytes) in &self.pull.received_unreliable_messages {
                metrics.received.record(bytes.len());
            }
        }
        self.sessions(config, now)?;
        self.addresses = BftAddressMap::with_limit(config.max_bft_addresses);
        let connected: std::collections::HashSet<PubKeyID> = self.peers.iter().filter_map(|peer| peer.public).collect();
        for peer in &self.peers {
            if let Some(public) = peer.public {
                self.addresses.insert(&connected, &public, &peer.address);
                self.addresses
                    .last_packet_utcs
                    .insert(public, peer.last_packet_utc);
            }
        }
        Ok(())
    }
    fn peer_info(&self) -> Vec<PeerInfo> {
        self.peers
            .iter()
            .filter_map(|p| {
                p.public.map(|public| PeerInfo {
                    connected: true,
                    root_public_bft_key: Some(public),
                    latest_status_request_height: p.last_height,
                })
            })
            .collect()
    }
}

fn record_conflicts<S: Storage>(
    engine: &Engine<S>,
    frame: Frame<'_>,
    conflicts: &mut Vec<VoteConflict>,
    max: usize,
) {
    let Some(d) = engine.view() else {
        return;
    };
    for vote in frame
        .outer
        .into_iter()
        .chain(frame.groups.iter().flat_map(|g| g.votes.iter()))
    {
        if vote.content.height != d.height || vote.content.round != d.round {
            continue;
        }
        let row = match vote.content.kind {
            VoteKind::Prevote => engine.prevotes(),
            VoteKind::Precommit => engine.precommits(),
            VoteKind::Enter => continue,
        };
        let Some(first) = row
            .get(vote.content.signer as usize)
            .and_then(Option::as_ref)
        else {
            continue;
        };
        if first.content.id != vote.content.id
            && vote.verify(engine.c())
            && conflicts.len() < max.saturating_mul(2)
            && !conflicts.iter().any(|c| {
                c.first.content.kind == vote.content.kind
                    && c.first.content.signer == vote.content.signer
            })
        {
            conflicts.push(VoteConflict {
                first: first.clone(),
                second: vote.clone(),
            });
        }
    }
}

fn snapshot<'a, S: Storage>(
    engine: &'a Engine<S>,
    work: &HostWork,
    config: &'a RuntimeConfig,
    roster: &'a [SortedRosterMember],
    public_key: PubKeyID,
    conflicts: &'a [VoteConflict],
) -> Snapshot<'a> {
    let d = engine.view().expect("initialized");
    let pending = d.pending.map(|pending| {
        let proposal = engine.proposal(pending.proposal);
        PendingDecision {
            height: d.height,
            round: proposal.header.content.round,
            id: proposal.header.content.id,
            body: proposal.body,
            validity: d.statuses[pending.proposal.index],
            reason: work.reason(engine.body_tag(pending.proposal)),
            certificate: engine.group(pending.certificate),
        }
    });
    Snapshot {
        height: d.height,
        round: d.round,
        step: d.step,
        public_key,
        roster,
        active_roster_max_n: config.active_roster_max_n,
        engine_config: Some(engine.c()),
        namespace: engine.c().domain(),
        locked_round: d.locked_round,
        valid_round: d.valid_round,
        prevotes: engine.prevotes(),
        precommits: engine.precommits(),
        pending,
        conflicts,
        catching_up: false,
    }
}

// A fixed-age checkpoint, not a sliding debounce restarted by input. Scheduler
// and storage stalls can extend the interval; safety-critical fences never wait.
fn checkpoint_progress<S: Storage>(engine: &mut Engine<S>, now: u64, due: &mut u64) -> io::Result<()> {
    if now >= *due {
        let next = now.checked_add(1_000).ok_or_else(|| core_error(Error::Exhausted))?;
        engine.checkpoint().map_err(core_error)?;
        *due = next;
    }
    Ok(())
}

/// What the engine held at the end of its last pass. Only kept once a test sets
/// [`crate::PUBLISH_ENGINE_VIEW`], so a node pays one load per pass for it.
#[derive(Clone, Debug)]
pub struct EngineView {
    pub height: BftHeight64,
    pub round: u64,
    pub step: Step,
    /// What votes and proposals at this height are signed under.
    pub config: Config,
    pub roster: Vec<SortedRosterMember>,
    pub active_roster_max_n: usize,
    pub limits: wire::Limits,
}
static ENGINE_VIEW: std::sync::Mutex<Option<EngineView>> = std::sync::Mutex::new(None);

/// The engine as of its last pass, once [`crate::PUBLISH_ENGINE_VIEW`] is set and it has run one.
pub fn engine_view() -> Option<EngineView> {
    ENGINE_VIEW.lock().unwrap().clone()
}
fn publish_engine_view<S: Storage>(engine: &Engine<S>, config: &RuntimeConfig, roster: &[SortedRosterMember]) {
    if !crate::PUBLISH_ENGINE_VIEW.load(Ordering::Relaxed) {
        return;
    }
    let Some(d) = engine.view() else { return };
    *ENGINE_VIEW.lock().unwrap() = Some(EngineView {
        height: d.height,
        round: d.round,
        step: d.step,
        config: engine.c().clone(),
        roster: roster.to_vec(),
        active_roster_max_n: config.active_roster_max_n,
        limits: config.limits(),
    });
}

/// A frame carrying one bare vote by member `signer`, as a finalizer broadcasts it.
pub fn vote_packet(view: &EngineView, key: impl Into<HotKeys>, kind: VoteKind, height: BftHeight64, round: u64, id: Option<Id>, signer: u32) -> io::Result<Vec<u8>> {
    let vote = Vote::try_sign(&view.config, key, VoteContent { height, round, kind, id, signer }).map_err(core_error)?;
    wire::encode_frame(Frame { message: Message::Ordinary, outer: Some(&vote), proposal: None, groups: &[] }, None, view.limits).map_err(core_error)
}

/// A frame carrying member `signer`'s proposal of `body`, with no certificate, and the id it goes by.
pub fn proposal_packet(view: &EngineView, key: impl Into<HotKeys>, height: BftHeight64, round: u64, valid_round: Option<u64>, body: &[u8], signer: u32) -> io::Result<(Vec<u8>, Id)> {
    let id = view.config.body_id(body);
    let header = Header::try_sign(&view.config, key, ProposalContent { height, round, valid_round, id, signer }).map_err(core_error)?;
    let frame = Frame { message: Message::Ordinary, outer: None, proposal: Some(Proposal { header: &header, body }), groups: &[] };
    Ok((wire::encode_frame(frame, None, view.limits).map_err(core_error)?, id))
}

/// A status from a peer in `height` and `round` that holds no proposal and no vote there and asks
/// for one frame. A node sends a peer no vote that its status says it holds. `prevote_quorum` is
/// set so the node serves its proposal ahead of its prevote row.
pub fn status_packet_wanting_the_proposal(view: &EngineView, height: BftHeight64, round: u64, sequence: u64) -> io::Result<Vec<u8>> {
    wire::encode_status(wire::WireStatus {
        sequence,
        request: Some(sequence),
        snapshot: StatusSnapshot { config: view.config.hash(), height, round, step: Step::Propose, proposal: None, polka: None, prevote_quorum: true, justified: false, prevotes: 0, precommits: 0 },
    })
    .map_err(core_error)
}

/// What one packet a node sent carries, as far as consensus goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SentConsensus {
    Vote(VoteContent),
    Proposal(ProposalContent),
}

/// The votes and the proposal in a frame a node sent, its certificates' votes included, each with
/// the version of the co-signature it carries, if any; nothing for any other packet. An outlined
/// frame, which outlined and Merkle nodes send in place of a whole proposal, yields its proposal's
/// header without the body.
pub fn sent_consensus(packet: &[u8], limits: wire::Limits) -> Vec<(SentConsensus, Option<u64>)> {
    let consensus = |frame: Frame<'_>| {
        let cosigned = |cosig: Option<CoSig>| cosig.map(|cosig| cosig.key_version);
        let mut sent: Vec<_> = frame.outer.iter().map(|vote| (SentConsensus::Vote(vote.content), cosigned(vote.cosig.clone()))).collect();
        sent.extend(frame.proposal.iter().map(|proposal| (SentConsensus::Proposal(proposal.header.content), cosigned(proposal.header.cosig.clone()))));
        for group in frame.groups {
            sent.extend(group.votes.iter().map(|vote| (SentConsensus::Vote(vote.content), cosigned(vote.cosig.clone()))));
        }
        sent
    };
    match packet.first() {
        Some(&wire::FRAME_TAG) => wire::decode_frame(packet, limits).map_or(Vec::new(), |decoded| decoded.with_frame(consensus)),
        Some(&wire::OUTLINED_TAG) => wire::decode_outlined(packet, limits).map_or(Vec::new(), |decoded| decoded.with_body(&[], consensus)),
        _ => Vec::new(),
    }
}

/// A synthetic peer's send backlog, which is always empty: what the node sends it is handed over
/// within the same pass. The transport holds no session for it, so would answer `None`, and every
/// reply and payload offer would wait on it forever. `None` for any other peer.
fn synthetic_backlog(synthetic: &[crate::SyntheticBftPeerLink], connection: ConnectionKey) -> Option<u64> {
    synthetic.iter().any(|peer| peer.address.connection_key() == connection).then_some(0)
}

/// Adds each synthetic peer to Merkle's capacity snapshots as an idle transport peer: no backlog,
/// and the whole of a peer's outbox free.
fn add_synthetic_capacity(capacity: &mut [crate::transport::SendCapacitySnapshot; 2], synthetic: &[crate::SyntheticBftPeerLink], handle: &ConsumerHandle) {
    if synthetic.is_empty() {
        return;
    }
    let limits = handle.limits();
    for snapshot in capacity {
        snapshot.peers.extend(synthetic.iter().map(|peer| (peer.address.connection_key(), crate::transport::SendCapacity {
            backlog_bytes: 0,
            available_bytes: limits.peer_outbox_bytes as u64,
            outbox_slots: limits.peer_outbox_messages,
        })));
    }
}

/// Ends a loop pass: counts it, then idles until the next is due or [`crate::wake_engine`] asks
/// for one. A wake comes only for input that goes around the transport, such as a synthetic
/// peer's packets.
async fn end_pass(poll_interval: Duration) {
    crate::LOOP_PASSES.fetch_add(1, Ordering::Release);
    let _ = tokio::time::timeout(poll_interval, crate::ENGINE_WAKE.notified()).await;
}

/// Run until transport/storage/finite-domain failure or cancellation. The host
/// must bind the durable backend to this signing public key, and hold it for
/// this node alone.
pub async fn run<B: AtomicBlockStore + Send + 'static>(
    key: impl Into<HotKeys>,
    backend: B,
    config: RuntimeConfig,
    host: HostCallbacks,
) -> io::Result<()> {
    chain_height(config.initial_height)?;
    let mut store = Some(
        durable::DurableStore::open_buffered(
            backend,
            durable::Limits {
                max_members: config.max_members,
                max_body: config.max_body,
            },
        )
        .map_err(core_error)?,
    );
    if let Some(metrics) = &config.metrics {
        store = store.map(|store| store.with_metrics(metrics.durable.clone()));
    }
    let mut network = Network::new(&config)?;
    let mut engine: Option<Engine<durable::DurableStore<B>>> = None;
    let mut height = config.initial_height;
    let mut roster = config.initial_roster.clone();
    let mut namespace = config.vote_namespace;
    let key: HotKeys = key.into();
    let public_key = PubKeyID(key.identity());
    let mut work = HostWork::default();
    let mut events = Events::new(&config, host.votes_for.clone());
    let start = zebra_debug_time::std_instant_now();
    let mut last_tick = 0;
    let mut checkpoint_at = 1_000;
    let mut peers_at = 0;
    let mut acknowledged: Option<HostTip> = None;
    eprintln!("tenderlink: starting at height {height}; guided receiver-selected STP");
    loop {
        let now = {
            #[cfg(test)]
            if let Some(script) = &config.replay {
                script.lock().unwrap().times.pop_front()
                    .ok_or_else(|| io::Error::other("test pass script exhausted"))?
            } else {
                millis(zebra_debug_time::std_instant_now().saturating_duration_since(start))?
            }
            #[cfg(not(test))]
            millis(zebra_debug_time::std_instant_now().saturating_duration_since(start))?
        };
        // Request zero to observe the current trusted tip even while a saved
        // signing height is ahead of the reconstructed chain. No peer supplies it.
        let read_tip = (host.read_tip.0)(zcash_primitives::bft::BftHeight64(0));
        let tip = match (read_tip, acknowledged.take()) {
            (Some(a), Some(b)) => Some(if a.height >= b.height { a } else { b }),
            (a, b) => a.or(b),
        };
        if let Some(tip) = tip {
            let successor = chain_height(BftHeight64(next(tip.height.0)?))?;
            if successor >= height {
                if successor > height {
                    // Export pending/conflicting evidence with its OLD roster
                    // before trusted INIT retires the bounded height workspace.
                    if let Some(engine) = &mut engine {
                        measure(config.metrics.as_ref().map(|m| &m.core_checkpoint), || {
                            engine.publication_checkpoint()
                        }).map_err(core_error)?;
                        (host.access.0)(
                            &snapshot(
                                engine,
                                &work,
                                &config,
                                &roster,
                                public_key,
                                &network.conflicts,
                            ),
                            &network.addresses,
                        );
                    }
                    height = successor;
                    roster = tip.next_roster;
                    namespace = tip.next_vote_namespace.0;
                } else {
                    // At the same height configuration is immutable. The host
                    // may finish reconstructing the exact configuration we need.
                    let expected =
                        config.chain_config(&tip.next_roster, tip.next_vote_namespace.0)?;
                    let current = config.chain_config(&roster, namespace)?;
                    if expected != current {
                        return Err(invalid("host changed tenderlink configuration at the same height"));
                    }
                }
            }
        }
        let agreed = config.chain_config(&roster, namespace)?;
        let active = crate::active_roster_len(&roster, config.active_roster_max_n);
        network.set_rosters(&roster[..active], (config.next_roster.0)());
        if engine.is_none() {
            let saved = store.as_ref().and_then(Storage::descriptor).cloned();
            let waiting = saved.as_ref().is_some_and(|d| d.height > height);
            if !waiting {
                if let Some(agreed) = &agreed {
                    if saved
                        .as_ref()
                        .is_some_and(|d| d.height == height && d.config != agreed.hash())
                    {
                        return Err(invalid(
                            "restored tenderlink configuration disagrees with host chain",
                        ));
                    }
                    let storage = store.take().expect("unattached store");
                    let mut attached = if storage.descriptor().is_some() {
                        Engine::recover_with_emission(
                            storage,
                            key.clone(),
                            Emission::Guided,
                            &mut events,
                        )
                        .map_err(core_error)?
                    } else {
                        let mut fresh = Engine::boot(storage, key.clone(), agreed.clone())
                            .map_err(core_error)?;
                        fresh.set_emission(Emission::Guided);
                        fresh
                    };
                    attached
                        .init(agreed, height, start_delay(&host, height), &mut events)
                        .map_err(core_error)?;
                    engine = Some(attached);
                    last_tick = now;
                }
            }
            if engine.is_none() {
                if let Some(d) = saved {
                    (host.access.0)(
                        &Snapshot {
                            height: d.height,
                            round: d.round,
                            step: d.step,
                            public_key,
                            roster: &roster,
                            active_roster_max_n: config.active_roster_max_n,
                            engine_config: None,
                            namespace,
                            locked_round: d.locked_round,
                            valid_round: d.valid_round,
                            prevotes: &[],
                            precommits: &[],
                            pending: None,
                            conflicts: &[],
                            catching_up: true,
                        },
                        &network.addresses,
                    );
                }
                network.discard_inactive_inbox(&config);
                network.exchange::<durable::DurableStore<B>>(
                    None,
                    &config,
                    &key,
                    &mut events,
                    now,
                )?;
                last_tick = now;
                end_pass(config.poll_interval).await;
                continue;
            }
        }
        let engine = engine.as_mut().expect("attached");
        if engine.view().is_some_and(|d| height > d.height) {
            let Some(agreed) = &agreed else {
                // A chain with no active members cannot authorize new signing.
                // Keep the old descriptor intact until an authorized roster exists.
                work.retire();
                network.discard_inactive_inbox(&config);
                network.exchange::<durable::DurableStore<B>>(
                    None,
                    &config,
                    &key,
                    &mut events,
                    now,
                )?;
                last_tick = now;
                end_pass(config.poll_interval).await;
                continue;
            };
            work.retire();
            events = Events::new(&config, host.votes_for.clone());
            network.reset_scope(&config);
            engine
                .init(agreed, height, start_delay(&host, height), &mut events)
                .map_err(core_error)?;
            last_tick = now;
        }
        if engine
            .view()
            .is_some_and(|d| d.step == Step::PreRound && (host.has_candidate.0)(d.height))
        {
            engine.begin(&mut events).map_err(core_error)?;
            // The time spent waiting is no part of round 0.
            last_tick = now;
        }
        // Consume the elapsed interval before this tick's inputs can arm new
        // timers. Keep the tick-start timestamp so processing time is not lost.
        measure(config.metrics.as_ref().map(|m| &m.core_timer), || {
            engine.elapse_coalesced(now.saturating_sub(last_tick), &mut events)
        }).map_err(core_error)?;
        last_tick = now;
        measure(config.metrics.as_ref().map(|m| &m.core_checkpoint), || {
            checkpoint_progress(engine, now, &mut checkpoint_at)
        })?;
        network.receive(engine, &config, &mut events, public_key, now)?;
        work.schedule(engine, &host, &mut events, now, &config)?;
        acknowledged = work.poll(engine, &mut events, now, &config, &host).await?;
        if acknowledged.is_some() {
            continue;
        }
        work.schedule(engine, &host, &mut events, now, &config)?;
        measure(config.metrics.as_ref().map(|m| &m.core_checkpoint), || {
            engine.publication_checkpoint()
        }).map_err(core_error)?;
        (host.access.0)(
            &snapshot(
                engine,
                &work,
                &config,
                &roster,
                public_key,
                &network.conflicts,
            ),
            &network.addresses,
        );
        if now >= peers_at && work.peers.is_none() {
            work.peers = Some((host.update_peers.0)(network.peer_info()));
            peers_at = now
                .checked_add(1_000)
                .ok_or_else(|| core_error(Error::Exhausted))?;
        }
        network.exchange(Some(engine), &config, &key, &mut events, now)?;
        publish_engine_view(engine, &config, &roster);
        end_pass(config.poll_interval).await;
    }
}

#[cfg(test)]
mod catchup;
#[cfg(test)]
mod p108_pass_replay;
#[cfg(test)]
#[path = "../../../formal/consensus/p108_pilot/validation_effects.rs"]
pub(super) mod p108_validation_effects;
#[cfg(test)]
mod status_admission_correspondence;

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_zebra::{SigningKey, VerificationKeyBytes};
    use std::net::Ipv6Addr;

    /// Under this namespace the fixture's two members take round 0 in turn at heights 1 to 4, the
    /// second member first, as the scripted scenes assume.
    const NAMESPACE: Id = [9; 32];
    pub(super) fn fixture() -> (RuntimeConfig, SigningKey) {
        let identity = crate::stp::new_keypair_from_connect_magic1(
            crate::CONNECT_MAGIC1_PQ3,
        )
        .unwrap();
        // These tests inject synthetic sessions and never advertise our port.
        // Let STP choose it atomically; probe/drop/rebind races other fixtures.
        let transport =
            SharedTransport::new(vec![identity], 0, None, (1_000_000, 512 * 1024, 8 << 20));
        let roster = (1..=2)
            .map(|i| SortedRosterMember {
                hot_key: PublicKey::Ed25519(VerificationKeyBytes::from(&SigningKey::from([i; 32])).into()),
                key_version: 0,
                pub_key: PubKeyID(crate::engine::single_key_identity(&PublicKey::Ed25519(VerificationKeyBytes::from(&SigningKey::from([i; 32])).into()))),
                stake: 1,
                cumulative_stake: u64::from(i),
            })
            .collect();
        let mut config = RuntimeConfig::new(BftHeight64(1), roster, NAMESPACE, 2, transport, vec![]);
        config.max_body = 4096;
        config.max_connections = 2;
        (config, SigningKey::from([1; 32]))
    }
    pub(super) fn address(port: u16) -> STPAddress {
        let identity = crate::new_keypair_from_connect_magic1_with_seed(
            crate::CONNECT_MAGIC1_PQ3,
            [3; 32],
        )
        .unwrap();
        STPAddress::from(Ipv6Addr::LOCALHOST, port, &identity)
    }

    #[test]
    fn trace_contract_exchange_only_emits_a_bft_request_when_due() {
        let (mut config, key) = fixture();
        let seed = address(40_001);
        let probe = network_trace::testing::TraceProbe::new(&seed);
        config.seeds.push(seed);
        // Keep the dispatcher idle. No dial can reach STP or produce a reply.
        config.transport.dial_only(Default::default());
        config.transport.set_seed_trace(probe.observer());
        let mut network = Network::new(&config).unwrap();
        let mut events = Events::default();
        let mut exchange = |now| {
            network
                .exchange::<super::super::MemoryStore>(None, &config, &HotKeys::from(&key), &mut events, now)
                .unwrap();
        };
        probe.expect(&["BftRequested"], || exchange(0));
        probe.expect(&[], || exchange(999));
        probe.expect(&["BftRequested"], || exchange(1_000));
    }

    #[test]
    fn missing_seed_dial_is_requested_once_per_second() {
        let (mut config, key) = fixture();
        config.seeds.push(address(40_001));
        // Count attempted dials at the shared transport without opening a remote session.
        config.transport.dial_only(Default::default());
        let mut network = Network::new(&config).unwrap();
        let mut events = Events::default();
        for (now, expected) in [(0, 1), (999, 1), (1_000, 2)] {
            network
                .exchange::<super::super::MemoryStore>(None, &config, &HotKeys::from(&key), &mut events, now)
                .unwrap();
            assert_eq!(network.handle.stats().dials_not_allowed, expected);
        }
    }

    /// Random finalizers, strangers, impostors and forged hellos on random sessions that come and
    /// go, under rosters that change: a session counts as a finalizer's exactly when it proved an
    /// identity with the hot key one of the rosters seats it with, one session for each identity,
    /// and lost finalizers are redialled.
    #[test]
    fn fuzz_finalizer_sessions_are_kept_by_roster() {
        use rand::{Rng, SeedableRng, seq::IndexedRandom};
        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::rng().random());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(seed);
        let (mut proved_current, mut proved_next, mut crossed, mut redialled, mut forged, mut impostors) = (0, 0, 0, 0, 0, 0);
        let mut backed_off = 0;

        for _ in 0..40 {
            let (mut config, local) = fixture();
            config.transport.dial_only(Default::default());
            config.max_connections = 32;
            let seat = |key: &SigningKey| {
                let hot_key = PublicKey::Ed25519(VerificationKeyBytes::from(key).into());
                (PubKeyID(crate::engine::single_key_identity(&hot_key)), hot_key)
            };
            let local_id = seat(&local).0;
            let keys: Vec<SigningKey> = (2..12).map(|i| SigningKey::from([i; 32])).collect();
            let ids: Vec<(PubKeyID, PublicKey)> = keys.iter().map(seat).collect();
            let impostor = SigningKey::from([99; 32]);
            let mut network = Network::new(&config).unwrap();
            let c = config.chain_config(&config.initial_roster, config.vote_namespace).unwrap().unwrap();
            let mut engine = Engine::boot(super::super::MemoryStore::default(), local.clone(), c.clone()).unwrap();
            let mut events = Events::default();
            engine.init(&c, BftHeight64(1), 0, &mut events).unwrap();

            // What each finalizer key last proved: port and session, by the rule under test.
            let mut expected: std::collections::HashMap<PubKeyID, (u16, [u8; 64])> = Default::default();
            let (mut current, mut next): (Vec<(PubKeyID, PublicKey)>, Vec<(PubKeyID, PublicKey)>) = Default::default();
            let mut live: std::collections::BTreeMap<u16, [u8; 64]> = Default::default();
            // When each lost finalizer is next dialled, and how often it was since it was lost.
            let mut due: std::collections::HashMap<PubKeyID, (u64, u32)> = Default::default();
            let mut now = 0;
            // Slow steps with peers that seldom come back reach the longest wait between redials.
            let slow = rng.random_bool(0.3);
            for _ in 0..60 {
                now += rng.random_range(1..if slow { 400_000 } else { 4_000 });
                if current.is_empty() || rng.random_bool(if slow { 0.03 } else { 0.1 }) {
                    current = ids.iter().filter(|_| rng.random_bool(0.4)).cloned().collect();
                    next = ids.iter().filter(|_| rng.random_bool(0.4)).cloned().collect();
                    let roster: Vec<_> = current
                        .iter()
                        .map(|(pub_key, hot_key)| SortedRosterMember {
                            pub_key: *pub_key,
                            hot_key: hot_key.clone(),
                            key_version: 0,
                            stake: 1,
                            cumulative_stake: 0,
                        })
                        .collect();
                    network.set_rosters(&roster, next.clone().into());
                    let seated = |id: &PubKeyID| current.iter().chain(&next).any(|(seat, _)| seat == id);
                    expected.retain(|id, _| seated(id));
                }
                for port in 41_001..41_013 {
                    if rng.random_bool(0.2) {
                        live.remove(&port);
                    } else if rng.random_bool(if slow { 0.03 } else { 0.3 }) {
                        let mut session = [0; 64];
                        rng.fill(&mut session[..]);
                        live.insert(port, session);
                    }
                }
                network.pull.current_connections = live.iter().map(|(port, session)| (address(*port), *session)).collect();
                network.sessions(&config, now).unwrap();

                for (port, session) in &live {
                    if rng.random_bool(0.5) {
                        continue;
                    }
                    let key = keys.choose(&mut rng).unwrap();
                    let id = seat(key);
                    let mut hello = hello_packet(key, session);
                    let mut valid = rng.random_bool(0.8);
                    if valid && rng.random_bool(0.1) {
                        // A well-signed hello that names a finalizer's identity with another key.
                        let keys = HotKeys::with_key(id.0.0, 0, zcash_primitives::bft::scheme::SecretKey::Ed25519(impostor.clone()));
                        hello = hello_packet(&keys, session);
                        valid = false;
                        impostors += 1;
                    } else if !valid {
                        // Another session's hello, relayed, or a corrupt one.
                        if rng.random_bool(0.5) {
                            hello = hello_packet(key, &[7; 64]);
                        } else {
                            let at = rng.random_range(0..hello.len());
                            hello[at] ^= 1 << rng.random_range(0..8);
                        }
                        forged += 1;
                    }
                    network.pull.received_unreliable_messages.push_back((address(*port).connection_key(), hello));
                    network.receive(&mut engine, &config, &mut events, local_id, now).unwrap();
                    if valid && (current.contains(&id) || next.contains(&id)) {
                        let held = expected.get(&id.0).filter(|(port, session)| live.get(port) == Some(session));
                        if held.is_some_and(|(_, held)| held <= session) {
                            crossed += 1;
                        } else {
                            expected.insert(id.0, (*port, *session));
                        }
                    }
                }

                let mut push = NetworkThreadPush {
                    wanted_connections: network.pull.current_connections.clone(),
                    ..Default::default()
                };
                let (proved, addresses) = network.keep_finalizers(&config, &mut push, now);
                let tier = |id: &PubKeyID| {
                    if current.iter().any(|(seat, _)| seat == id) { PeerTier::CurrentRoster } else { PeerTier::NextRoster }
                };
                let mut want: Vec<_> = expected
                    .iter()
                    .filter(|(_, (port, session))| live.get(port) == Some(session))
                    .map(|(id, (port, session))| (address(*port).connection_key(), *session, tier(id)))
                    .collect();
                let mut got = proved;
                want.sort_unstable();
                got.sort_unstable();
                assert_eq!(got, want, "seed {seed}");
                proved_current += got.iter().filter(|p| p.2 == PeerTier::CurrentRoster).count();
                proved_next += got.iter().filter(|p| p.2 == PeerTier::NextRoster).count();

                for (id, (port, _)) in &expected {
                    assert!(addresses[&address(*port).connection_key()] >= tier(id), "seed {seed}");
                }
                assert!(addresses.len() <= expected.len(), "seed {seed}");
                let mut dials = Vec::new();
                for (id, (port, session)) in &expected {
                    if live.get(port) == Some(session) {
                        due.insert(*id, (now + 5_000, 0));
                    } else if !live.contains_key(port) && now >= due[id].0 {
                        let (at, tries) = due.get_mut(id).unwrap();
                        *at = now + (5_000 * 2u64.pow(*tries)).min(300_000);
                        *tries += 1;
                        backed_off = backed_off.max(*tries);
                        dials.push(*port);
                    }
                }
                let mut dialled: Vec<_> = push.initiate_connections.iter().map(|a| a.port).collect();
                dials.sort_unstable();
                dialled.sort_unstable();
                assert_eq!(dialled, dials, "seed {seed}");
                redialled += dials.len();
                let mut again = NetworkThreadPush { wanted_connections: push.wanted_connections, ..Default::default() };
                network.keep_finalizers(&config, &mut again, now);
                assert!(again.initiate_connections.is_empty(), "seed {seed}: redialled without waiting");
            }
        }
        eprintln!("{proved_current} current, {proved_next} next, {crossed} crossed, {redialled} redialled, {backed_off} dials in a row, {forged} forged");
        assert!(
            proved_current > 1_500 && proved_next > 750 && crossed > 200 && redialled > 700 && backed_off > 10 && forged > 500 && impostors > 50,
            "seed {seed}",
        );
    }

    /// Random sessions come, go and outnumber the slots while the hot key rotates: each session is
    /// signed for once under each key version, however often its slot is given away and taken
    /// back, every hello proves its own session, and ended sessions are forgotten.
    #[test]
    fn fuzz_each_session_is_greeted_with_one_signature() {
        use rand::{Rng, SeedableRng};
        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::rng().random());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(seed);
        let (mut signed, mut rotations, mut repeats) = (0, 0, 0);
        for _ in 0..10 {
            let (mut config, _) = fixture();
            config.transport.dial_only(Default::default());
            config.max_connections = rng.random_range(2..8);
            let transport = Arc::new(std::sync::Mutex::new(PassReplay::default()));
            config.replay = Some(transport.clone());
            let mut network = Network::new(&config).unwrap();
            let mut events = Events::default();
            let keys = HotKeys::derived([7; 32], Scheme::Ed25519, rng.random(), 0);
            let mut version = 0;
            let mut live: std::collections::BTreeMap<u16, [u8; 64]> = Default::default();
            let mut greeted = std::collections::HashSet::new();
            let mut now = 0;
            for _ in 0..100 {
                now += rng.random_range(1..1_500);
                for port in 41_001..41_013 {
                    if rng.random_bool(0.03) {
                        live.remove(&port);
                    } else if rng.random_bool(0.05) {
                        let mut session = [0; 64];
                        rng.fill(&mut session[..]);
                        live.insert(port, session);
                    }
                }
                if rng.random_bool(0.05) {
                    version += 1;
                    let public = keys.public_key(version).unwrap();
                    assert_eq!(keys.follow_published(Some((version, &public))), Some(version - 1));
                }
                let connections: Vec<_> = live.iter().map(|(port, session)| (address(*port), *session)).collect();
                network.pull.current_connections = connections.clone();
                transport.lock().unwrap().pulls.push_back(NetworkThreadPull { current_connections: connections, ..Default::default() });
                let rotates = now >= network.rotate_at;
                network.sessions(&config, now).unwrap();
                if rotates {
                    rotations += 1;
                    assert!(network.hellos.keys().all(|session| live.values().any(|l| l == session)), "seed {seed}");
                }
                network.exchange::<super::super::MemoryStore>(None, &config, &keys, &mut events, now).unwrap();
                for peer in network.peers.iter().filter(|peer| peer.last_hello == Some(now)) {
                    let (signed_with, hello) = &network.hellos[&peer.handshake];
                    assert_eq!(*signed_with, version, "seed {seed}");
                    let proved = verify_hello(hello, &peer.handshake, PubKeyID([8; 32]));
                    assert!(proved == Some((PubKeyID([7; 32]), keys.public_key(version).unwrap())), "seed {seed}");
                    repeats += usize::from(!greeted.insert((peer.handshake, version)));
                }
                assert_eq!(keys.hello_signatures(), greeted.len() as u64, "seed {seed}");
                assert_eq!(keys.signatures(), 0, "seed {seed}");
            }
            signed += greeted.len();
        }
        eprintln!("{signed} signed, {repeats} sent again, {rotations} rotations");
        assert!(signed > 100 && repeats > 300 && rotations > 100, "seed {seed}");
    }

    #[test]
    fn candidates_rotate_without_evicting_roster_or_dropping_shared_sessions() {
        let (config, _) = fixture();
        let mut network = Network::new(&config).unwrap();
        network.pull.current_connections = (1..=6)
            .map(|i| (address(40_000 + i), [i as u8; 64]))
            .collect();
        network.sessions(&config, 0).unwrap();
        let admitted = network.peers[0].address.connection_key();
        network.peers[0].member = Some(0);
        network.peers[0].public = Some(config.initial_roster[0].pub_key);
        let c = config
            .chain_config(&config.initial_roster, config.vote_namespace)
            .unwrap()
            .unwrap();
        let local = SigningKey::from([3; 32]); // observer can admit both remote roster members
        let mut engine = Engine::boot(
            super::super::MemoryStore::default(),
            local.clone(),
            c.clone(),
        )
        .unwrap();
        let mut events = Events::default();
        engine.init(&c, BftHeight64(1), 0, &mut events).unwrap();
        let mut seen = Vec::new();
        for now in [0, 2_000, 4_000, 6_000, 8_000, 10_000] {
            network.sessions(&config, now).unwrap();
            assert_eq!(network.peers.len(), 2);
            assert!(
                network
                    .peers
                    .iter()
                    .any(|p| p.member == Some(0) && p.address.connection_key() == admitted)
            );
            assert_eq!(
                network.pull.current_connections.len(),
                6,
                "base sessions remain wanted"
            );
            for peer in &network.peers {
                if !seen.contains(&peer.address.connection_key()) {
                    seen.push(peer.address.connection_key());
                }
                if peer.address.port == 40_006 {
                    network.pull.received_unreliable_messages.push_back((
                        peer.address.connection_key(),
                        hello_packet(&SigningKey::from([2; 32]), &peer.handshake),
                    ));
                }
            }
            network
                .receive(
                    &mut engine,
                    &config,
                    &mut events,
                    PubKeyID(VerificationKeyBytes::from(&local).into()),
                    now,
                )
                .unwrap();
        }
        assert!(
            network
                .peers
                .iter()
                .any(|p| p.member == Some(1) && p.address.port == 40_006)
        );
        assert_eq!(
            seen.len(),
            6,
            "a finalizer behind base peers eventually gets a hello window"
        );
    }

    #[test]
    fn saturated_receive_budget_rotates_sources_and_classes_and_leaves_timers_online() {
        let (mut config, key) = fixture();
        config.max_receive_per_tick = 1;
        let c = config
            .chain_config(&config.initial_roster, config.vote_namespace)
            .unwrap()
            .unwrap();
        let mut engine =
            Engine::boot(super::super::MemoryStore::default(), key.clone(), c.clone()).unwrap();
        let mut events = Events::default();
        engine.init(&c, BftHeight64(1), 0, &mut events).unwrap();
        let public = PubKeyID(VerificationKeyBytes::from(&key).into());
        let mut network = Network::new(&config).unwrap();
        network.pull.current_connections = (1..=2)
            .map(|i| (address(40_000 + i), [i as u8; 64]))
            .collect();
        network.sessions(&config, 0).unwrap();
        for (i, peer) in network.peers.iter_mut().enumerate() {
            peer.member = Some(i as u32);
        }
        let initial_timer = engine.view().unwrap().timers[0].remaining;
        let mut served = Vec::new();
        for tick in 0..12 {
            let before: Vec<_> = network.peers.iter().map(|p| p.last_sequence).collect();
            for peer in &network.peers {
                for sequence in 1..=100 {
                    let bytes = wire::encode_status(wire::WireStatus {
                        sequence: tick * 100 + sequence,
                        request: None,
                        snapshot: engine.status().unwrap(),
                    })
                    .unwrap();
                    network
                        .pull
                        .received_unreliable_messages
                        .push_back((peer.address.connection_key(), bytes));
                    // Invalid bulk still consumes a bounded processing turn.
                    let mut bulk = vec![0; 200];
                    bulk[0] = wire::FRAME_TAG;
                    network
                        .pull
                        .received_unreliable_messages
                        .push_back((peer.address.connection_key(), bulk));
                }
            }
            network
                .receive(&mut engine, &config, &mut events, public, tick)
                .unwrap();
            let changed: Vec<_> = network
                .peers
                .iter()
                .enumerate()
                .filter(|(i, p)| p.last_sequence != before[*i])
                .map(|(i, _)| i)
                .collect();
            assert!(changed.len() <= 1);
            served.extend(changed);
            assert!(network.pull.received_unreliable_messages.is_empty());
            engine.elapse(1, &mut events).unwrap();
        }
        assert_eq!(
            served,
            [0, 1, 0, 1, 0, 1],
            "body turns interleave instead of starving behind control"
        );
        assert_eq!(
            engine.view().unwrap().timers[0].remaining,
            initial_timer - 12
        );
    }

    pub(super) fn body(height: u32) -> Vec<u8> {
        use zcash_primitives::bft::FatPointerToBftBlock;
        BftBlock {
            version: 0,
            height: zcash_primitives::bft::BftHeight(height),
            previous_block_fat_ptr: FatPointerToBftBlock::null(),
            fat_pointer_history_root: [0; 32],
            headers: vec![],
            slashforks: vec![],
            do_not_include_until_bc_height: zcash_primitives::bft::BlockHeight64(0),
        }
        .to_proposal_bytes()
        .unwrap()
    }

    pub(super) fn decision_packet(c: &Config, bytes: &[u8], limits: wire::Limits) -> Vec<u8> {
        use super::super::{CertKind, Header, ProposalContent, VoteContent, Votes};
        let id = c.body_id(bytes);
        let header = Header::sign(
            c,
            &SigningKey::from([2; 32]),
            ProposalContent {
                height: BftHeight64(1),
                round: 0,
                valid_round: None,
                id,
                signer: 1,
            },
        );
        let votes: Vec<_> = (0..2)
            .map(|i| {
                Vote::sign(
                    c,
                    &SigningKey::from([i as u8 + 1; 32]),
                    VoteContent {
                        height: BftHeight64(1),
                        round: 0,
                        kind: VoteKind::Precommit,
                        id: Some(id),
                        signer: i,
                    },
                )
            })
            .collect();
        wire::encode_frame(
            Frame {
                message: Message::Dec,
                outer: None,
                proposal: Some(Proposal {
                    header: &header,
                    body: bytes,
                }),
                groups: &[Group {
                    kind: CertKind::Decision { round: 0, id },
                    votes: Votes::Dense(&votes),
                }],
            },
            None,
            limits,
        )
        .unwrap()
    }

    #[test]
    fn received_body_is_checked_before_pinning_or_validation_even_with_a_certificate() {
        let (config, key) = fixture();
        let c = config
            .chain_config(&config.initial_roster, config.vote_namespace)
            .unwrap()
            .unwrap();
        let mut engine =
            Engine::boot(super::super::MemoryStore::default(), key.clone(), c.clone()).unwrap();
        let mut events = Events::default();
        engine.init(&c, BftHeight64(1), 0, &mut events).unwrap();
        let mut network = Network::new(&config).unwrap();
        network
            .pull
            .current_connections
            .push((address(40_001), [1; 64]));
        network.sessions(&config, 0).unwrap();
        network.peers[0].member = Some(1);
        let mut trailing = body(1);
        trailing.push(0);
        let writes = engine.storage().writes;
        for bytes in [body(2), trailing, vec![0; 4]] {
            network.pull.received_unreliable_messages.push_back((
                address(40_001).connection_key(),
                decision_packet(&c, &bytes, config.limits()),
            ));
            network
                .receive(
                    &mut engine,
                    &config,
                    &mut events,
                    config.initial_roster[0].pub_key,
                    0,
                )
                .unwrap();
            assert!(engine.view().unwrap().pending.is_none());
            assert_eq!(engine.storage().writes, writes);
        }
        network.pull.received_unreliable_messages.push_back((
            address(40_001).connection_key(),
            decision_packet(&c, &body(1), config.limits()),
        ));
        network
            .receive(
                &mut engine,
                &config,
                &mut events,
                config.initial_roster[0].pub_key,
                0,
            )
            .unwrap();
        assert!(
            engine.view().unwrap().pending.is_some(),
            "canonical matching fixture is admitted"
        );
    }

    #[test]
    fn completed_validation_fences_new_signing_and_preserves_pending_and_conflicting_evidence() {
        use super::super::{MemoryStore, VoteContent};
        use std::sync::atomic::{AtomicU64, Ordering};
        let (config, key) = fixture();
        let c = config
            .chain_config(&config.initial_roster, config.vote_namespace)
            .unwrap()
            .unwrap();
        let mut engine = Engine::boot(MemoryStore::default(), key.clone(), c.clone()).unwrap();
        let mut events = Events::default();
        engine.init(&c, BftHeight64(1), 0, &mut events).unwrap();
        let mut network = Network::new(&config).unwrap();
        network
            .pull
            .current_connections
            .push((address(40_001), [1; 64]));
        network.sessions(&config, 0).unwrap();
        network.peers[0].member = Some(1);
        for id in [Some(c.body_id(&body(1))), None] {
            let vote = Vote::sign(
                &c,
                &SigningKey::from([2; 32]),
                VoteContent {
                    height: BftHeight64(1),
                    round: 0,
                    kind: VoteKind::Prevote,
                    id,
                    signer: 1,
                },
            );
            let bytes = wire::encode_frame(
                Frame {
                    message: Message::Ordinary,
                    outer: Some(&vote),
                    proposal: None,
                    groups: &[],
                },
                None,
                config.limits(),
            )
            .unwrap();
            network
                .pull
                .received_unreliable_messages
                .push_back((address(40_001).connection_key(), bytes));
            network
                .receive(
                    &mut engine,
                    &config,
                    &mut events,
                    config.initial_roster[0].pub_key,
                    0,
                )
                .unwrap();
        }
        network.pull.received_unreliable_messages.push_back((
            address(40_001).connection_key(),
            decision_packet(&c, &body(1), config.limits()),
        ));
        network
            .receive(
                &mut engine,
                &config,
                &mut events,
                config.initial_roster[0].pub_key,
                0,
            )
            .unwrap();
        let height = Arc::new(AtomicU64::new(0));
        let read_height = height.clone();
        let roster = config.initial_roster.clone();
        let host = HostCallbacks {
            propose: ClosureToProposeNewBlock(Arc::new(|| Box::pin(std::future::pending()))),
            validate: ClosureToValidateProposedBlock(Arc::new(move |_| {
                let height = height.clone();
                Box::pin(async move {
                    height.store(1, Ordering::SeqCst);
                    (TMStatus::Pass, TMStatusReason::None)
                })
            })),
            push_decided: ClosureToPushDecidedBlock(Arc::new(|_, _| {
                panic!("stale validation must not decide")
            })),
            read_tip: ClosureToReadDecidedTip(Arc::new(move |_| {
                Some(HostTip {
                    height: zcash_primitives::bft::BftHeight64(read_height.load(Ordering::SeqCst)),
                    certificate: zcash_primitives::bft::FatPointerToTFC::null(),
                    next_roster: roster.clone(),
                    next_vote_namespace: zcash_primitives::bft::VoteNamespace(NAMESPACE),
                })
            })),
            update_peers: ClosureToUpdatePeers(Arc::new(|_| Box::pin(async {}))),
            votes_for: VotesFor::default(),
            has_candidate: HasCandidate::default(),
            access: AccessEngine::default(),
        };
        let mut work = HostWork::default();
        work.schedule(&mut engine, &host, &mut events, 0, &config)
            .unwrap();
        let writes = engine.storage().writes;
        await_validator(&work);
        let acknowledged = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(work.poll(&mut engine, &mut events, 0, &config, &host))
            .unwrap()
            .unwrap();
        assert_eq!(acknowledged.height, zcash_primitives::bft::BftHeight64(1));
        assert_eq!(
            engine.storage().writes,
            writes,
            "completion must not apply validity or sign at stale height"
        );
        let view = snapshot(
            &engine,
            &work,
            &config,
            &config.initial_roster,
            config.initial_roster[0].pub_key,
            &network.conflicts,
        );
        let pending = view.pending.unwrap();
        assert_eq!(pending.validity, Status::Invalid);
        assert_eq!(pending.body, body(1));
        assert_eq!(pending.certificate.votes.len(), 2);
        assert_eq!(view.conflicts.len(), 1);
        assert_ne!(
            view.conflicts[0].first.content.id,
            view.conflicts[0].second.content.id
        );
    }

    #[test]
    fn metrics_default_zero_length_and_saturation() {
        let (config, _) = fixture();
        assert!(config.metrics.is_none());
        let metrics = RuntimeMetrics::default();
        assert_eq!(metrics.snapshot(), MetricsSnapshot::default());
        metrics.received.record(0);
        assert_eq!(
            metrics.snapshot().received,
            MessageCounts {
                messages: 1,
                bytes: 0
            }
        );
        metrics.received.add(MessageCounts {
            messages: u64::MAX,
            bytes: u64::MAX,
        });
        metrics.received.record(1);
        assert_eq!(
            metrics.snapshot().received,
            MessageCounts {
                messages: u64::MAX,
                bytes: u64::MAX
            }
        );
        let mut counts = OfferedMetrics::default();
        counts.hello.record(0);
        counts.status_request_messages = u64::MAX;
        metrics.offer(counts);
        metrics.offer(counts);
        assert_eq!(
            metrics.snapshot().offered.hello,
            MessageCounts {
                messages: 2,
                bytes: 0
            }
        );
        assert_eq!(metrics.snapshot().offered.status_request_messages, u64::MAX);
    }

    #[test]
    fn metrics_host_completion_excludes_pending_and_cancelled_futures() {
        use std::{cell::Cell, task::Waker};
        let metrics = RuntimeMetrics::default();
        let ready = Cell::new(false);
        let mut work = Box::pin(observe_completion(Some(&metrics.host_propose_completed), poll_fn(|_| {
            if ready.get() { Poll::Ready(None::<BlockValue>) } else { Poll::Pending }
        })));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(work.as_mut().poll(&mut cx).is_pending());
        assert_eq!(metrics.snapshot().phases.host_propose_completed.calls, 0);
        ready.set(true);
        assert!(matches!(work.as_mut().poll(&mut cx), Poll::Ready(None)));
        let before = metrics.snapshot();
        assert_eq!(before.phases.host_propose_completed.calls, 1, "None is a completed proposal attempt");
        let mut cancelled = Box::pin(observe_completion(
            Some(&metrics.host_propose_completed), std::future::pending::<()>(),
        ));
        assert!(cancelled.as_mut().poll(&mut cx).is_pending());
        drop(cancelled);
        assert_eq!(metrics.snapshot(), before);
    }

    #[test]
    fn metrics_body_check_precedes_core_receive_and_deltas_remain_separate() {
        let (config, _, mut engine, mut events, mut network) = metrics_fixture();
        let c = engine.c().clone();
        for height in [2, 1] {
            let packet = decision_packet(&c, &body(height), config.limits());
            let processed = wire::decode_frame(&packet, config.limits()).unwrap().with_frame(|frame| {
                payload::complete(&mut engine, frame, &mut events, &mut network.conflicts, &config).unwrap()
            });
            assert_eq!(processed, height == 1);
            let phases = config.metrics.as_ref().unwrap().snapshot().phases;
            assert_eq!(phases.body_check.calls, if height == 2 { 1 } else { 2 });
            assert_eq!(phases.core_receive.calls, u64::from(height == 1));
            assert_eq!(phases.network_receive.calls, 0, "this test bypasses network.receive");
        }
    }

    #[test]
    fn metrics_frame_classifier_uses_structure_not_size_or_request_token() {
        use super::super::{CertKind, Header, ProposalContent, VoteContent, Votes};
        let (config, key) = fixture();
        let c = config
            .chain_config(&config.initial_roster, config.vote_namespace)
            .unwrap()
            .unwrap();
        let id = c.body_id(&[]);
        let vote = Vote::sign(
            &c,
            &key,
            VoteContent {
                height: BftHeight64(1),
                round: 0,
                kind: VoteKind::Prevote,
                id: Some(id),
                signer: 0,
            },
        );
        let bare = Frame {
            message: Message::Ordinary,
            outer: Some(&vote),
            proposal: None,
            groups: &[],
        };
        for request in [None, Some(0), Some(1)] {
            assert_eq!(
                wire::encode_frame(bare, request, config.limits())
                    .unwrap()
                    .len(),
                142
            );
            assert_eq!(FrameClass::of(bare), FrameClass::BareVote);
        }
        let header = Header::sign(
            &c,
            &key,
            ProposalContent {
                height: BftHeight64(1),
                round: 0,
                valid_round: None,
                id,
                signer: 0,
            },
        );
        let groups = [Group {
            kind: CertKind::Decision { round: 0, id },
            votes: Votes::Dense(&[]),
        }];
        for evidence in [
            Frame {
                outer: None,
                ..bare
            },
            Frame {
                message: Message::Dec,
                ..bare
            },
            Frame {
                groups: &groups,
                ..bare
            },
            Frame {
                outer: None,
                groups: &groups,
                ..bare
            },
            Frame {
                outer: None,
                proposal: Some(Proposal {
                    header: &header,
                    body: &[],
                }),
                ..bare
            },
        ] {
            assert_eq!(FrameClass::of(evidence), FrameClass::Evidence);
            wire::encode_frame(evidence, None, config.limits()).unwrap();
        }
        assert_eq!(hello_packet(&key, &[0; 64]).len(), 132);
        assert_eq!(wire::STATUS_BYTES, 176);
    }

    pub(super) fn metrics_fixture() -> (
        RuntimeConfig,
        SigningKey,
        Engine<super::super::MemoryStore>,
        Events,
        Network,
    ) {
        let (mut config, key) = fixture();
        config.metrics = Some(Arc::new(RuntimeMetrics::default()));
        let c = config
            .chain_config(&config.initial_roster, config.vote_namespace)
            .unwrap()
            .unwrap();
        let mut engine =
            Engine::boot(super::super::MemoryStore::default(), key.clone(), c.clone()).unwrap();
        let mut events = Events::new(&config, VotesFor::default());
        engine.init(&c, BftHeight64(1), 0, &mut events).unwrap();
        let mut network = Network::new(&config).unwrap();
        network.pull.current_connections = (1..=2)
            .map(|i| (address(40_000 + i), [i as u8; 64]))
            .collect();
        network.sessions(&config, 0).unwrap();
        (config, key, engine, events, network)
    }

    fn assert_receive_bounds(network: &Network) -> ReceiveUsage {
        let mut actual = [ReceiveUsage::default(); 2];
        for peer in &network.peers {
            let mut peer_total = ReceiveUsage::default();
            for (class, queue) in peer.pending.iter().enumerate() {
                let usage = ReceiveUsage {
                    messages: queue.messages.len(),
                    bytes: queue.messages.iter().map(Vec::len).sum(),
                };
                assert_eq!(queue.usage, usage);
                actual[class] = actual[class].plus(usage);
                peer_total = peer_total.plus(usage);
            }
            assert!(peer_total.messages <= network.rx_peer_limit.messages);
            assert!(peer_total.bytes <= network.rx_peer_limit.bytes);
        }
        assert_eq!(actual, network.rx_usage);
        let total = actual[0].plus(actual[1]);
        assert!(total.messages <= network.rx_limit.messages);
        assert!(total.bytes <= network.rx_limit.bytes);
        total
    }

    #[test]
    fn crossed_dials_select_the_same_session_in_either_hello_order() {
        for order in [[0, 1], [1, 0]] {
            let (config, _, mut engine, mut events, mut network) = metrics_fixture();
            let local = config.initial_roster[0].pub_key;
            let remote = SigningKey::from([2; 32]);
            let mut deliver = |net: &mut Network, i: usize, message| {
                let key = net.peers[i].address.connection_key();
                net.pull.received_unreliable_messages.push_back((key, message));
                net.receive(&mut engine, &config, &mut events, local, 0).unwrap();
            };
            let hashes = [network.peers[0].handshake, network.peers[1].handshake];
            let hello = |i: usize| hello_packet(&remote, &hashes[i]);
            let [a, b] = order;
            deliver(&mut network, a, hello(a));
            let first = network.peers[a].generation;
            // A hello bound to another session must never displace a valid one.
            deliver(&mut network, b, hello(a));
            assert_eq!(network.peers[a].member, Some(1));
            assert_eq!(network.peers[b].member, None);
            deliver(&mut network, b, hello(b));
            assert_eq!(network.peers[0].member, Some(1));
            assert_eq!(network.peers[1].member, None);
            assert_eq!(network.peer_info().len(), 1);
            let selected = network.peers[0].generation;
            if a == 1 {
                assert_ne!(selected, first);
            } else {
                assert_eq!(selected, first);
            }
            for i in [1, 0, 1] {
                deliver(&mut network, i, hello(i));
            }
            assert_eq!(network.peers[0].generation, selected);
            // When the winner disappears a fresh hello on the survivor can
            // make progress, even if that session was discovered first.
            network.pull.current_connections.retain(|(_, hash)| hash[0] == 2);
            network.sessions(&config, 1).unwrap();
            deliver(&mut network, 0, hello(1));
            assert_eq!(network.peers[0].member, Some(1));
            assert!(network.peers[0].generation > selected);
        }
    }

    #[test]
    fn receive_carry_survives_multiple_full_processing_budgets_without_scheduler_loss() {
        let (mut config, _, mut engine, mut events, mut network) = metrics_fixture();
        config.max_receive_per_tick = 128; // unchanged balanced benchmark budget
        network.peers[0].member = Some(1);
        let connection = network.peers[0].address.connection_key();
        for sequence in 1..=257 {
            let bytes = wire::encode_status(wire::WireStatus {
                sequence, request: None, snapshot: engine.status().unwrap(),
            }).unwrap();
            network.pull.received_unreliable_messages.push_back((connection, bytes));
        }
        for (tick, served) in [128, 256, 257].into_iter().enumerate() {
            network.sessions(&config, tick as u64).unwrap();
            network.receive(&mut engine, &config, &mut events, config.initial_roster[0].pub_key, tick as u64).unwrap();
            assert_eq!(network.peers[0].last_sequence, Some(served));
            assert_eq!(assert_receive_bounds(&network).messages, 257 - served as usize);
            let m = config.metrics.as_ref().unwrap().snapshot();
            assert_eq!(m.processed.messages, served);
            assert_eq!(m.processed.bytes, served * wire::STATUS_BYTES as u64);
            assert_eq!(m.rejected, MessageCounts::default());
            assert_eq!(m.scheduler_budget_discarded, MessageCounts::default());
            assert_eq!(m.received, MessageCounts::default(), "carry is not another transport handoff");
        }
    }

    #[test]
    fn malformed_fixed_controls_cannot_fill_the_control_queue_ahead_of_valid_status() {
        let (mut config, _, mut engine, mut events, mut network) = metrics_fixture();
        config.max_receive_per_tick = 1;
        network.rx_limit = ReceiveUsage { messages: 2, bytes: 300 };
        network.rx_peer_limit = network.rx_limit;
        network.peers[0].member = Some(1);
        let connection = network.peers[0].address.connection_key();
        let mut bad_version = vec![0; wire::STATUS_BYTES];
        bad_version[0] = wire::STATUS_TAG;
        for bytes in [
            vec![wire::STATUS_TAG; 120],
            vec![0; 120],
            vec![wire::STATUS_TAG; 120],
            bad_version,
        ] {
            network
                .pull
                .received_unreliable_messages
                .push_back((connection, bytes));
        }
        let status = wire::encode_status(wire::WireStatus {
            sequence: 1,
            request: None,
            snapshot: engine.status().unwrap(),
        })
        .unwrap();
        network
            .pull
            .received_unreliable_messages
            .push_back((connection, status));
        network
            .receive(
                &mut engine,
                &config,
                &mut events,
                config.initial_roster[0].pub_key,
                0,
            )
            .unwrap();
        assert_eq!(network.peers[0].last_sequence, Some(1));
        assert_eq!(assert_receive_bounds(&network).messages, 0);
        let metrics = config.metrics.as_ref().unwrap().snapshot();
        assert_eq!(metrics.rejected.messages, 4);
        assert_eq!(metrics.scheduler_budget_discarded.messages, 0);
    }

    #[test]
    fn unreserved_same_class_ingress_can_starve_a_healthy_status() {
        // P-091 negative control: fair service cannot process a packet that
        // never enters the queue. This deliberately constrains the global
        // control budget to two messages for two admitted peers.
        let (mut config, _, mut engine, mut events, mut network) = metrics_fixture();
        config.fair_receive_admission = false; // Explicit legacy negative control.
        config.max_receive_per_tick = 1;
        network.rx_limit = ReceiveUsage {
            messages: 2,
            bytes: 2 * wire::STATUS_BYTES,
        };
        network.rx_peer_limit = network.rx_limit;
        for (index, peer) in network.peers.iter_mut().enumerate() {
            peer.member = Some(index as u32);
        }
        let busy = network.peers[0].address.connection_key();
        let honest = network.peers[1].address.connection_key();
        let snapshot = engine.status().unwrap();
        let status = |sequence| {
            wire::encode_status(wire::WireStatus {
                sequence,
                request: None,
                snapshot,
            })
            .unwrap()
        };
        for tick in 0..4 {
            network
                .pull
                .received_unreliable_messages
                .push_back((busy, status(2 * tick + 1)));
            network
                .pull
                .received_unreliable_messages
                .push_back((busy, status(2 * tick + 2)));
            network
                .pull
                .received_unreliable_messages
                .push_back((honest, status(1)));
            network
                .receive(
                    &mut engine,
                    &config,
                    &mut events,
                    config.initial_roster[0].pub_key,
                    tick,
                )
                .unwrap();
            assert_eq!(network.peers[1].last_sequence, None);
            assert!(assert_receive_bounds(&network).messages <= 2);
        }
        assert_eq!(network.peers[0].last_sequence, Some(5));
        assert_eq!(network.peers[1].last_sequence, None);
        assert!(config.metrics.as_ref().unwrap().snapshot().scheduler_budget_discarded.messages >= 4);
    }

    #[test]
    fn default_peer_inbox_cap_preserves_a_healthy_status_turn_against_one_busy_peer() {
        let (mut config, _, mut engine, mut events, mut network) = metrics_fixture();
        config.max_receive_per_tick = 1;
        assert!(network.rx_limit.messages > network.rx_peer_limit.messages);
        for (index, peer) in network.peers.iter_mut().enumerate() {
            peer.member = Some(index as u32);
        }
        let busy = network.peers[0].address.connection_key();
        let honest = network.peers[1].address.connection_key();
        let status = wire::encode_status(wire::WireStatus {
            sequence: 1,
            request: None,
            snapshot: engine.status().unwrap(),
        })
        .unwrap();
        for _ in 0..network.rx_peer_limit.messages {
            network
                .pull
                .received_unreliable_messages
                .push_back((busy, status.clone()));
        }
        network
            .pull
            .received_unreliable_messages
            .push_back((honest, status));
        network
            .receive(&mut engine, &config, &mut events, config.initial_roster[0].pub_key, 0)
            .unwrap();
        network
            .receive(&mut engine, &config, &mut events, config.initial_roster[0].pub_key, 1)
            .unwrap();
        assert_eq!(network.peers[1].last_sequence, Some(1));
        assert!(assert_receive_bounds(&network).messages <= network.rx_peer_limit.messages);
    }

    #[test]
    fn authenticated_status_gets_a_turn_when_eight_untrusted_sessions_fill_default_capacity() {
        // P-091/NET-R002 regression. Eight independent STP sessions each use
        // the default per-peer quota. Their complete hellos are signed for
        // the wrong STP session and fail authentication at service time.
        // A ninth, already authenticated finalizer still gets one status slot.
        let (mut config, key) = fixture();
        config.max_connections = 9;
        config.max_receive_per_tick = 1;
        config.metrics = Some(Arc::new(RuntimeMetrics::default()));
        let c = config
            .chain_config(&config.initial_roster, config.vote_namespace)
            .unwrap()
            .unwrap();
        let mut engine =
            Engine::boot(super::super::MemoryStore::default(), key, c.clone()).unwrap();
        let mut events = Events::new(&config, VotesFor::default());
        engine.init(&c, BftHeight64(1), 0, &mut events).unwrap();
        let mut network = Network::new(&config).unwrap();
        network.pull.current_connections = (1..=9)
            .map(|i| (address(40_000 + i), [i as u8; 64]))
            .collect();
        network.sessions(&config, 0).unwrap();
        assert_eq!(network.peers.len(), 9);
        assert_eq!(network.rx_limit.messages, 8 * network.rx_peer_limit.messages);
        network.peers[8].member = Some(1);
        let honest = network.peers[8].address.connection_key();
        let status = wire::encode_status(wire::WireStatus {
            sequence: 1,
            request: None,
            snapshot: engine.status().unwrap(),
        })
        .unwrap();
        let bad_hello = hello_packet(&SigningKey::from([2; 32]), &[255; 64]);
        for tick in 0..9 {
            if tick == 0 {
                for index in 0..8 {
                    let connection = network.peers[index].address.connection_key();
                    for _ in 0..network.rx_peer_limit.messages {
                        network
                            .pull
                            .received_unreliable_messages
                            .push_back((connection, bad_hello.clone()));
                    }
                }
            } else {
                let connection = network.peers[(tick - 1) % 8].address.connection_key();
                network
                    .pull
                    .received_unreliable_messages
                    .push_back((connection, bad_hello.clone()));
            }
            network
                .pull
                .received_unreliable_messages
                .push_back((honest, status.clone()));
            network
                .receive(
                    &mut engine,
                    &config,
                    &mut events,
                    config.initial_roster[0].pub_key,
                    tick as u64,
                )
                .unwrap();
            assert!(assert_receive_bounds(&network).messages <= network.rx_limit.messages);
        }
        assert_eq!(network.peers[8].last_sequence, Some(1));
    }

    #[test]
    fn receive_carry_count_and_byte_caps_reclaim_both_classes_without_copying_fifo_heads() {
        for byte_bound in [false, true] {
            for peer_bound in [false, true] {
                for class in 0..2 {
                    let (config, _, _, _, mut network) = metrics_fixture();
                    let limit = ReceiveUsage {
                        messages: if byte_bound { 100 } else { 4 },
                        bytes: if byte_bound { 400 } else { 10_000 },
                    };
                    network.rx_limit = if peer_bound { ReceiveUsage { messages: 200, bytes: 20_000 } } else { limit };
                    network.rx_peer_limit = if peer_bound { limit } else { network.rx_limit };
                    let tag = if class == 0 { wire::STATUS_TAG } else { wire::BODY_RESPONSE_TAG };
                    let head = vec![tag; 100];
                    let pointer = head.as_ptr();
                    network.retain_received(0, head, &config);
                    for i in 1..4 {
                        network.retain_received(if peer_bound { 0 } else { usize::from(i == 3) }, vec![tag; 100], &config);
                    }
                    assert_eq!(assert_receive_bounds(&network).messages, 4);
                    // The same class cannot grow past either cap, even by one.
                    network.retain_received(0, vec![tag; 1], &config);
                    assert_eq!(assert_receive_bounds(&network).messages, 4);
                    // Fresh opposite-class traffic reclaims a borrowed tail.
                    let opposite = if class == 0 { wire::BODY_RESPONSE_TAG } else { wire::STATUS_TAG };
                    network.retain_received(0, vec![opposite; 100], &config);
                    assert_eq!(assert_receive_bounds(&network).messages, 4);
                    assert_eq!(network.peers[0].pending[1 - class].usage.messages, 1);
                    assert_eq!(network.peers[0].pending[class].messages.front().unwrap().as_ptr(), pointer);
                    let dropped = config.metrics.as_ref().unwrap().snapshot().scheduler_budget_discarded;
                    assert_eq!(dropped, MessageCounts { messages: 2, bytes: 101 });
                }
            }
        }
    }

    #[test]
    fn receive_carry_tiny_limits_never_round_up_or_accumulate_uncharged_bytes() {
        for messages in 1..=3 {
            for bytes in 1..=3 {
                let (config, _, _, _, mut network) = metrics_fixture();
                network.rx_limit = ReceiveUsage { messages, bytes };
                network.rx_peer_limit = network.rx_limit;
                let mut offered = MessageCounts::default();
                for i in 0..96 {
                    let tag = if i % 2 == 0 { wire::STATUS_TAG } else { wire::BODY_RESPONSE_TAG };
                    let packet = vec![tag; i % 5];
                    offered.record(packet.len());
                    network.retain_received(i % 2, packet, &config);
                    let total = assert_receive_bounds(&network);
                    let dropped = config.metrics.as_ref().unwrap().snapshot().scheduler_budget_discarded;
                    assert_eq!(offered.messages, dropped.messages + total.messages as u64);
                    assert_eq!(offered.bytes, dropped.bytes + total.bytes as u64);
                }
                network.discard_inactive_inbox(&config);
                assert_eq!(assert_receive_bounds(&network), ReceiveUsage::default());
                let m = config.metrics.as_ref().unwrap().snapshot();
                assert_eq!(offered.messages, m.scheduler_budget_discarded.messages + m.rejected.messages);
                assert_eq!(offered.bytes, m.scheduler_budget_discarded.bytes + m.rejected.bytes);
            }
        }
    }

    #[test]
    fn receive_carry_global_reclaim_skips_protected_peers_and_rotates_donors() {
        for byte_bound in [false, true] {
            for class in 0..2 {
                let (mut config, _, _, _, mut network) = metrics_fixture();
                config.max_connections = 3;
                network.pull.current_connections.push((address(40_003), [3; 64]));
                network.sessions(&config, 1).unwrap();
                network.rx_limit = ReceiveUsage {
                    messages: if byte_bound { 100 } else { 10 },
                    bytes: if byte_bound { 1_000 } else { 10_000 },
                };
                network.rx_peer_limit = ReceiveUsage {
                    messages: if byte_bound { 100 } else { 4 },
                    bytes: if byte_bound { 400 } else { 1_000 },
                };
                let tag = if class == 0 { wire::STATUS_TAG } else { wire::BODY_RESPONSE_TAG };
                let opposite = if class == 0 { wire::BODY_RESPONSE_TAG } else { wire::STATUS_TAG };
                for (peer, messages) in [(0, 2), (1, 4), (2, 4)] {
                    for _ in 0..messages {
                        network.retain_received(peer, vec![tag; 100], &config);
                    }
                }
                assert_eq!(assert_receive_bounds(&network).messages, 10);
                for cursor in [2, 0] {
                    network.retain_received(0, vec![opposite; 100], &config);
                    assert_eq!(network.rx_evict_cursor, cursor);
                    assert_eq!(network.rx_cursor, 0, "eviction does not move processing cursor");
                    assert_eq!(network.peers[0].pending[class].usage.messages, 2);
                    assert_eq!(assert_receive_bounds(&network).messages, 10);
                }
                for peer in &network.peers[1..] {
                    assert_eq!(peer.pending[class].usage.messages, 3);
                }
                // Now the incoming peer is full. Its protected opposite class
                // cannot be evicted, nor can another peer pay its local deficit.
                let before = network.rx_usage;
                network.retain_received(0, vec![opposite; 100], &config);
                assert_eq!(network.rx_usage, before);
                assert_eq!(config.metrics.as_ref().unwrap().snapshot().scheduler_budget_discarded.messages, 3);
            }
        }
    }

    #[test]
    fn receive_carry_whole_tail_granularity_rejects_without_partial_evictions() {
        let (config, _, _, _, mut network) = metrics_fixture();
        for cap in [3, 400] {
            network.rx_limit = ReceiveUsage { messages: 20, bytes: cap };
            network.rx_peer_limit = network.rx_limit;
            let packet = vec![wire::BODY_RESPONSE_TAG; cap];
            let pointer = packet.as_ptr();
            network.retain_received(0, packet, &config);
            network.retain_received(0, vec![wire::STATUS_TAG], &config);
            assert_eq!(assert_receive_bounds(&network).bytes, cap);
            assert_eq!(network.peers[0].pending[1].messages.front().unwrap().as_ptr(), pointer);
            network.discard_inactive_inbox(&config);
        }
        // Several small borrowed tails could cover the deficit, but no ONE
        // tail suffices. Do not pop any of them before rejecting the newcomer.
        for bytes in [200, 50, 50, 50, 50] {
            network.retain_received(0, vec![wire::BODY_RESPONSE_TAG; bytes], &config);
        }
        let before = network.rx_usage;
        let dropped = config.metrics.as_ref().unwrap().snapshot().scheduler_budget_discarded;
        network.retain_received(0, vec![wire::STATUS_TAG; 100], &config);
        assert_eq!(network.rx_usage, before);
        assert_eq!(assert_receive_bounds(&network), ReceiveUsage { messages: 5, bytes: 400 });
        let after = config.metrics.as_ref().unwrap().snapshot().scheduler_budget_discarded;
        assert_eq!(after.messages, dropped.messages + 1);
        assert_eq!(after.bytes, dropped.bytes + 100);
    }

    #[test]
    fn receive_carry_borrows_byte_reservations_for_large_whole_frames() {
        let (config, _, _, _, mut network) = metrics_fixture();
        // Same geometry as bench_transport_limits: 10/40 MiB bodies get
        // 16/64 MiB peer queues. Retention must not impose an 8/32 MiB max frame.
        for max_body in [10 << 20, 40 << 20] {
            let limits = wire::Limits { max_members: 7, max_body };
            let frame = limits.max_frame_bytes().unwrap();
            let cap = frame.next_power_of_two();
            network.rx_limit.bytes = (64 << 20).max(cap);
            network.rx_peer_limit.bytes = (8 << 20).max(cap);
            for tag in [wire::FRAME_TAG, wire::BODY_RESPONSE_TAG, wire::OUTLINED_TAG] {
                let packet = vec![tag; frame];
                let pointer = packet.as_ptr();
                network.retain_received(0, packet, &config);
                assert_eq!(assert_receive_bounds(&network).bytes, frame);
                let class = usize::from(tag != wire::OUTLINED_TAG);
                assert_eq!(network.peers[0].pending[class].messages.front().unwrap().as_ptr(), pointer);
                network.discard_inactive_inbox(&config);
            }
            // The original full bound, not a per-class half, is the boundary.
            network.retain_received(0, vec![wire::BODY_RESPONSE_TAG; cap], &config);
            assert_eq!(assert_receive_bounds(&network).bytes, cap);
            network.retain_received(0, vec![wire::BODY_RESPONSE_TAG], &config);
            assert_eq!(assert_receive_bounds(&network).bytes, cap);
            network.discard_inactive_inbox(&config);
            network.retain_received(0, vec![wire::BODY_RESPONSE_TAG; cap + 1], &config);
            assert_eq!(assert_receive_bounds(&network), ReceiveUsage::default());
        }
    }

    #[test]
    fn receive_carry_releases_on_replacement_retirement_rotation_and_scope_reset() {
        let (config, _, mut engine, mut events, mut network) = metrics_fixture();
        let connection = network.peers[0].address.connection_key();
        let old_generation = network.peers[0].generation;
        network.retain_received(0, vec![wire::STATUS_TAG; 144], &config);
        network.pull.current_connections[0].1 = [99; 64];
        network.sessions(&config, 1).unwrap();
        assert_eq!(assert_receive_bounds(&network), ReceiveUsage::default());
        let index = network.peers.iter().position(|p| p.address.connection_key() == connection).unwrap();
        assert_ne!(network.peers[index].generation, old_generation);
        network.retain_received(index, vec![wire::STATUS_TAG; 144], &config);
        network.pull.current_connections.retain(|(address, _)| address.connection_key() != connection);
        network.sessions(&config, 2).unwrap();
        assert_eq!(assert_receive_bounds(&network), ReceiveUsage::default());
        network.retain_received(0, vec![wire::STATUS_TAG; 144], &config);
        network.sessions(&config, 2_000).unwrap(); // unauthenticated hello-window rotation
        assert_eq!(assert_receive_bounds(&network), ReceiveUsage::default());
        for inactive in [false, true] {
            network.retain_received(0, vec![wire::BODY_RESPONSE_TAG; 200], &config);
            network.pull.received_unreliable_messages.push_back((network.peers[0].address.connection_key(), vec![wire::STATUS_TAG; 144]));
            if inactive { network.discard_inactive_inbox(&config); }
            else { network.reset_scope(&config); }
            assert_eq!(assert_receive_bounds(&network), ReceiveUsage::default());
            assert!(network.pull.received_unreliable_messages.is_empty());
        }
        let c = engine.c().clone();
        engine.init(&c, BftHeight64(2), 0, &mut events).unwrap();
        network.receive(&mut engine, &config, &mut events, config.initial_roster[0].pub_key, 2_001).unwrap();
        let m = config.metrics.as_ref().unwrap().snapshot();
        assert_eq!(m.rejected, MessageCounts { messages: 7, bytes: 3 * 144 + 2 * (200 + 144) });
        assert_eq!(m.processed, MessageCounts::default());
        assert_eq!(m.scheduler_budget_discarded, MessageCounts::default());
    }

    #[test]
    fn receive_carry_does_not_pre_authenticate_stale_or_invalid_input() {
        let (mut config, _, mut engine, mut events, mut network) = metrics_fixture();
        config.max_receive_per_tick = 1;
        let old_hash = network.peers[0].handshake;
        network.pull.current_connections[0].1 = [99; 64];
        network.sessions(&config, 1).unwrap();
        let index = network.peers.iter().position(|p| p.handshake == [99; 64]).unwrap();
        let connection = network.peers[index].address.connection_key();
        let status = wire::encode_status(wire::WireStatus {
            sequence: 1, request: None, snapshot: engine.status().unwrap(),
        }).unwrap();
        network.pull.received_unreliable_messages.extend([
            (connection, hello_packet(&SigningKey::from([2; 32]), &old_hash)),
            (connection, status.clone()),
            (address(40_099).connection_key(), status.clone()),
        ]);
        for tick in 1..=2 {
            network.receive(&mut engine, &config, &mut events, config.initial_roster[0].pub_key, tick).unwrap();
        }
        assert!(network.peers[index].member.is_none());
        assert_eq!(config.metrics.as_ref().unwrap().snapshot().rejected.messages, 3);
        assert_eq!(assert_receive_bounds(&network), ReceiveUsage::default());
        network.peers[index].member = Some(1);
        network.pull.received_unreliable_messages.extend([
            (connection, status.clone()), (connection, status), (connection, vec![wire::FRAME_TAG; 200]),
        ]);
        for tick in 3..=5 {
            network.receive(&mut engine, &config, &mut events, config.initial_roster[0].pub_key, tick).unwrap();
            assert_eq!(assert_receive_bounds(&network).messages, 5 - tick as usize);
        }
        let m = config.metrics.as_ref().unwrap().snapshot();
        assert_eq!(m.processed.messages, 1);
        assert_eq!(m.rejected.messages, 5);
        assert_eq!(m.scheduler_budget_discarded, MessageCounts::default());
    }

    #[test]
    fn metrics_receive_outcomes_include_zero_length_rejection_and_budget_surplus() {
        let (mut config, _, mut engine, mut events, mut network) = metrics_fixture();
        config.max_receive_per_tick = 1;
        network.peers[0].member = Some(1);
        let connection = network.peers[0].address.connection_key();
        let status = wire::encode_status(wire::WireStatus {
            sequence: 1,
            request: None,
            snapshot: engine.status().unwrap(),
        })
        .unwrap();
        let mut bulk = vec![0; 200];
        bulk[0] = wire::FRAME_TAG;
        network.pull.received_unreliable_messages.extend([
            (connection, status),
            (connection, bulk),
            (connection, vec![]),
            (address(40_003).connection_key(), vec![]),
        ]);
        network
            .receive(
                &mut engine,
                &config,
                &mut events,
                config.initial_roster[0].pub_key,
                0,
            )
            .unwrap();
        let snapshot = config.metrics.as_ref().unwrap().snapshot();
        assert_eq!(
            snapshot.processed,
            MessageCounts {
                messages: 1,
                bytes: wire::STATUS_BYTES as u64
            }
        );
        assert_eq!(
            snapshot.rejected,
            MessageCounts {
                messages: 2,
                bytes: 0
            }
        );
        assert_eq!(snapshot.scheduler_budget_discarded, MessageCounts::default());
        assert_eq!(
            network.rx_usage[0].plus(network.rx_usage[1]),
            ReceiveUsage {
                messages: 1,
                bytes: 200
            }
        );
        assert!(network.pull.received_unreliable_messages.is_empty());
        assert_eq!(network.incoming.in_use(), 0);
        for tick in 1..=2 {
            network.receive(&mut engine, &config, &mut events, config.initial_roster[0].pub_key, tick).unwrap();
        }
        assert_eq!(network.rx_usage, [ReceiveUsage::default(); 2]);
        assert_eq!(
            config.metrics.as_ref().unwrap().snapshot().rejected,
            MessageCounts { messages: 3, bytes: 200 }
        );
        network
            .pull
            .received_unreliable_messages
            .extend([(connection, vec![]), (connection, vec![1, 2, 3])]);
        network.discard_inactive_inbox(&config);
        assert_eq!(
            config.metrics.as_ref().unwrap().snapshot().rejected,
            MessageCounts { messages: 5, bytes: 203 }
        );
        // These fixtures bypass service; raw arrival counts are tested over STP.
        assert_eq!(
            config.metrics.as_ref().unwrap().snapshot().received,
            MessageCounts::default()
        );
    }

    #[test]
    fn metrics_receive_rejections_follow_existing_admission_results() {
        let (config, _, mut engine, mut events, mut network) = metrics_fixture();
        let connection = network.peers[0].address.connection_key();
        let unauthenticated = network.peers[1].address.connection_key();
        let status = wire::encode_status(wire::WireStatus {
            sequence: 1,
            request: None,
            snapshot: engine.status().unwrap(),
        })
        .unwrap();
        let empty_decision = wire::encode_frame(
            Frame {
                message: Message::Dec,
                outer: None,
                proposal: None,
                groups: &[],
            },
            None,
            config.limits(),
        )
        .unwrap();
        let invalid_body = decision_packet(engine.c(), &body(2), config.limits());
        let valid_body = decision_packet(engine.c(), &body(1), config.limits());
        let mut expected_processed = MessageCounts::default();
        let mut expected_rejected = MessageCounts::default();
        for (source, bytes, processed) in [
            (
                connection,
                hello_packet(&SigningKey::from([2; 32]), &network.peers[0].handshake),
                true,
            ),
            (connection, vec![wire::HELLO_TAG], false),
            (connection, status.clone(), true),
            (connection, status.clone(), false), // stale sequence
            (connection, vec![wire::STATUS_TAG], false),
            (connection, vec![wire::FRAME_TAG], false),
            (connection, empty_decision, false), // decoded, rejected by core
            (connection, invalid_body, false),   // decoded, canonical height mismatch
            (connection, valid_body, true),
            (unauthenticated, status, false),
            (connection, vec![], false),
        ] {
            if processed {
                &mut expected_processed
            } else {
                &mut expected_rejected
            }
            .record(bytes.len());
            network
                .pull
                .received_unreliable_messages
                .push_back((source, bytes));
            network
                .receive(
                    &mut engine,
                    &config,
                    &mut events,
                    config.initial_roster[0].pub_key,
                    0,
                )
                .unwrap();
            assert_eq!(network.incoming.in_use(), 0);
        }
        let snapshot = config.metrics.as_ref().unwrap().snapshot();
        assert_eq!(snapshot.processed, expected_processed);
        assert_eq!(snapshot.rejected, expected_rejected);
        assert_eq!(
            snapshot.scheduler_budget_discarded,
            MessageCounts::default()
        );
        assert!(engine.view().unwrap().pending.is_some());
    }

    #[test]
    fn proposal_pause_covers_late_validation_and_recovery_but_allows_votes() {
        let (config, key, mut engine, mut events, _) = metrics_fixture();
        let c = engine.c().clone();
        engine.init(&c, BftHeight64(2), 0, &mut events).unwrap();
        let tag = engine.proposal_tag().unwrap();
        config.participation.pause_proposals(true);
        engine.supply_proposal(tag, b"late", Status::Valid, &mut events).unwrap();
        assert!(engine.view().unwrap().proposal_intent.is_some());
        assert!(engine.storage().own_header().is_none());
        let mut engine = Engine::recover_with_emission(
            engine.into_storage(), key, Emission::Guided, &mut events,
        ).unwrap();
        assert!(engine.storage().own_header().is_none());
        engine.vote(VoteKind::Prevote, None, &mut events).unwrap();
        assert!(engine.storage().own(VoteKind::Prevote).is_some());

        config.participation.pause_proposals(false);
        engine.init(&c, BftHeight64(4), 0, &mut events).unwrap();
        let tag = engine.proposal_tag().unwrap();
        engine.supply_proposal(tag, b"fresh", Status::Valid, &mut events).unwrap();
        assert!(engine.view().unwrap().proposal_published);
    }

    #[test]
    fn b4_stop_blocks_new_votes_and_recovery_of_unsigned_intents() {
        let (config, key, mut engine, mut events, _) = metrics_fixture();
        config.participation.stop();
        // Timeout votes bypass the proposal eligibility callback. Interrupt
        // one just after its intent becomes durable, then reopen that image.
        let k = VoteKind::Prevote;
        assert_eq!(engine.vote(k, None, &mut events), Err(Error::Inactive));
        assert!(engine.view().unwrap().intents[k.index()].is_some());
        assert!(engine.storage().own(k).is_none());
        let mut restored = Events::new(&config, VotesFor::default());
        let result = Engine::recover_with_emission(
            engine.into_storage(), key, Emission::Guided, &mut restored,
        );
        assert!(matches!(result, Err(Error::Inactive)));
    }

    #[test]
    fn b4_stop_pending_decision_suspends_output_until_host_resolves_it() {
        let (config, _) = fixture();
        let events = Events::new(&config, VotesFor::default());
        config.participation.suspend();
        assert!(config.participation.suspended());
        assert!(config.participation.proposals_paused());
        assert_eq!(events.with_signing_permit(Some(VoteKind::Prevote), || Ok(())), Err(Error::Inactive));
        config.participation.resume();
        assert!(!config.participation.suspended());
        assert!(events.with_signing_permit(Some(VoteKind::Prevote), || Ok(())).is_ok());
        config.participation.suspend();
        config.participation.stop();
        config.participation.resume();
        assert!(!config.participation.suspended());
        assert_eq!(events.with_signing_permit(None, || Ok(())), Err(Error::Inactive));
    }

    #[test]
    fn b4_stop_blocks_a_vote_already_queued_for_transport() {
        let (config, key, mut engine, mut events, mut network) = metrics_fixture();
        for (index, peer) in network.peers.iter_mut().enumerate() {
            peer.member = Some(index as u32);
        }
        engine.set_emission(Emission::Guided);
        engine.vote(VoteKind::Prevote, None, &mut events).unwrap();
        assert!(events.votes[VoteKind::Prevote.index()].is_some());
        config.participation.stop();
        let error = network.exchange(Some(&mut engine), &config, &HotKeys::from(&key), &mut events, 0).unwrap_err();
        assert_eq!(error.to_string(), core_error(Error::Inactive).to_string());
        assert_eq!(config.metrics.unwrap().snapshot().offered.bare_votes.messages, 0);
    }

    #[test]
    fn b4_stop_serializes_with_the_signer() {
        let (config, _) = fixture();
        let events = Events::new(&config, VotesFor::default());
        events.with_signing_permit(Some(VoteKind::Precommit), || {
            assert!(matches!(config.participation.0.try_lock(), Err(std::sync::TryLockError::WouldBlock)));
            Ok(())
        }).unwrap();
        config.participation.stop();
        for kind in [None, Some(VoteKind::Enter), Some(VoteKind::Prevote), Some(VoteKind::Precommit)] {
            let result: super::super::Result<()> =
                events.with_signing_permit(kind, || panic!("signer ran after stop"));
            assert_eq!(result, Err(Error::Inactive));
        }
    }

    #[test]
    fn metrics_offers_count_recipients_only_at_handoff_and_keep_permits() {
        use super::super::VoteContent;
        let (config, key, mut engine, mut events, mut network) = metrics_fixture();
        for (i, peer) in network.peers.iter_mut().enumerate() {
            peer.member = Some(i as u32);
        }
        events.votes[VoteKind::Prevote.index()] = Some(Vote::sign(
            engine.c(),
            &key,
            VoteContent {
                height: BftHeight64(1),
                round: 0,
                kind: VoteKind::Prevote,
                id: None,
                signer: 0,
            },
        ));
        let bytes = decision_packet(engine.c(), &body(1), config.limits());
        let evidence_bytes = bytes.len() as u64;
        let budget = AdmissionBudget::new(2);
        for generation in [network.peers[0].generation, u64::MAX] {
            network.outgoing.push(Outgoing {
                key: RequestKey {
                    peer: 0,
                    generation,
                    sequence: 1,
                },
                bytes: bytes.clone(),
                permit: budget.try_acquire().unwrap(),
                class: FrameClass::Evidence,
                payload: Some((wire::BodyKey { config: engine.c().hash(), height: BftHeight64(1), id: engine.c().body_id(&body(1)) }, body(1).len())),
                live: false,
            });
        }
        assert_eq!(budget.in_use(), 2);
        network
            .exchange(Some(&mut engine), &config, &HotKeys::from(&key), &mut events, 0)
            .unwrap();
        assert_eq!(budget.in_use(), 0);
        let offered = config.metrics.as_ref().unwrap().snapshot().offered;
        assert_eq!(
            offered.hello,
            MessageCounts {
                messages: 2,
                bytes: 264
            }
        );
        assert_eq!(
            offered.status,
            MessageCounts {
                messages: 2,
                bytes: 2 * wire::STATUS_BYTES as u64
            }
        );
        // INIT's ENTER and the explicit PREVOTE each have two recipients.
        assert_eq!(
            offered.bare_votes,
            MessageCounts {
                messages: 4,
                bytes: 568
            }
        );
        assert_eq!(
            offered.evidence,
            MessageCounts {
                messages: 1,
                bytes: evidence_bytes
            }
        );
        assert_eq!(offered.status_request_messages, 0);
        let payload = config.metrics.as_ref().unwrap().snapshot().payload;
        assert_eq!(payload.payload_bytes, body(1).len() as u64);
        assert_eq!(payload.offered_data, MessageCounts::default());
        assert_eq!(payload.duplicate_payload_bytes, 0);
    }

    #[test]
    fn metrics_offers_exclude_pre_handoff_failure_but_include_failed_service() {
        let (config, key, mut engine, mut events, mut network) = metrics_fixture();
        network.sequence = u64::MAX;
        assert!(
            network
                .exchange(Some(&mut engine), &config, &HotKeys::from(&key), &mut events, 0)
                .is_err()
        );
        assert_eq!(
            config.metrics.as_ref().unwrap().snapshot().offered,
            OfferedMetrics::default()
        );
        let phases = config.metrics.as_ref().unwrap().snapshot().phases;
        assert_eq!(phases.network_exchange.calls, 1);
        assert_eq!(phases.transport_service.calls, 0);
        // Replacing this BFT handle causes service to fail after the offer boundary.
        let _replacement = config.transport.attach(Consumer::Bft);
        assert!(
            network
                .exchange::<super::super::MemoryStore>(None, &config, &HotKeys::from(&key), &mut events, 1_000)
                .is_err()
        );
        assert_eq!(
            config.metrics.as_ref().unwrap().snapshot().offered.hello,
            MessageCounts {
                messages: 2,
                bytes: 264
            }
        );
        let phases = config.metrics.as_ref().unwrap().snapshot().phases;
        assert_eq!(phases.network_exchange.calls, 2);
        assert_eq!(phases.transport_service.calls, 1, "failed service is still timed");
        assert!(phases.network_exchange.wall_ns >= phases.transport_service.wall_ns);
    }

    #[test]
    fn progress_checkpoint_is_fixed_age_despite_continuous_service() {
        use std::sync::Mutex;
        #[derive(Clone)]
        struct Disk {
            image: Arc<Mutex<Option<Vec<u8>>>>,
            writes: Arc<AtomicU64>,
            size: usize,
        }
        impl AtomicBlockStore for Disk {
            fn block_size(&self) -> usize { self.size }
            fn load(&mut self, bytes: &mut [u8]) -> super::super::Result<bool> {
                let image = self.image.lock().unwrap();
                if let Some(image) = image.as_ref() {
                    bytes.copy_from_slice(image);
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
            fn replace(&mut self, bytes: &[u8]) -> super::super::Result<()> {
                assert_eq!(bytes.len(), self.size);
                *self.image.lock().unwrap() = Some(bytes.to_vec());
                self.writes.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        }
        let (config, key) = fixture();
        let c = config.chain_config(&config.initial_roster, config.vote_namespace).unwrap().unwrap();
        let limits = durable::Limits { max_members: config.max_members, max_body: config.max_body };
        let disk = Disk {
            image: Arc::new(Mutex::new(None)),
            writes: Arc::new(AtomicU64::new(0)),
            size: durable::image_size(limits).unwrap(),
        };
        let store = durable::DurableStore::open_buffered(disk.clone(), limits).unwrap();
        let mut engine = Engine::boot(store, key, c.clone()).unwrap();
        engine.set_emission(Emission::Guided);
        let mut events = Events::default();
        engine.init(&c, BftHeight64(1), 10_000, &mut events).unwrap();
        let initial = disk.writes.load(Ordering::SeqCst);
        let mut due = 1_000;
        for now in (25..=2_000).step_by(25) {
            engine.elapse_coalesced(25, &mut events).unwrap();
            // A status/old-evidence publication opportunity must not turn every
            // poll into a full-image replacement or reset the checkpoint age.
            engine.publication_checkpoint().unwrap();
            checkpoint_progress(&mut engine, now, &mut due).unwrap();
            assert_eq!(disk.writes.load(Ordering::SeqCst), initial + now / 1_000);
            assert_eq!(due, (now / 1_000 + 1) * 1_000);
        }
        let cold = durable::DurableStore::open(disk.clone(), limits).unwrap();
        assert_eq!(cold.descriptor().unwrap().height_remaining, 8_000);
        checkpoint_progress(&mut engine, 2_999, &mut due).unwrap();
        assert_eq!(disk.writes.load(Ordering::SeqCst), initial + 2);
    }

    /// Wait until the validator thread has answered the outstanding request.
    fn await_validator(work: &HostWork) {
        for _ in 0..10_000 {
            if work.asker.asked.is_none() || work.asker.port.as_ref().is_some_and(|p| p.is_answered()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("the validator did not answer");
    }

    #[test]
    fn host_retries_share_immutable_body_but_recheck_validity_and_retire_it() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (mut config, key) = fixture();
        config.metrics = Some(Arc::new(RuntimeMetrics::default()));
        let c = config
            .chain_config(&config.initial_roster, config.vote_namespace)
            .unwrap()
            .unwrap();
        let mut engine = Engine::boot(super::super::MemoryStore::default(), key, c.clone()).unwrap();
        let mut events = Events::default();
        engine.set_emission(Emission::Guided);
        engine.init(&c, BftHeight64(1), 0, &mut events).unwrap();
        let bytes = body(1);
        let packet = decision_packet(&c, &bytes, config.limits());
        wire::decode_frame(&packet, config.limits()).unwrap().with_frame(|frame| {
            engine.receive(frame, None, &mut events).unwrap()
        });
        let calls = Arc::new(AtomicUsize::new(0));
        let observed_calls = calls.clone();
        let host = HostCallbacks {
            propose: ClosureToProposeNewBlock(Arc::new(|| Box::pin(std::future::pending()))),
            validate: ClosureToValidateProposedBlock(Arc::new(move |value| {
                assert_eq!(value.0, bytes);
                let call = observed_calls.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
                    if call == 0 { (TMStatus::Fail, TMStatusReason::ValidatorUnreachable) } else { (TMStatus::Pass, TMStatusReason::None) }
                })
            })),
            push_decided: ClosureToPushDecidedBlock(Arc::new(|_, _| Box::pin(std::future::pending()))),
            read_tip: ClosureToReadDecidedTip(Arc::new(|_| None)),
            update_peers: ClosureToUpdatePeers(Arc::new(|_| Box::pin(async {}))),
            votes_for: VotesFor::default(),
            has_candidate: HasCandidate::default(),
            access: AccessEngine::default(),
        };
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let mut work = HostWork::default();
        work.schedule(&mut engine, &host, &mut events, 0, &config).unwrap();
        assert_eq!(work.validations.len(), 1);
        let allocation = Arc::downgrade(&work.validations[0].value);
        let tag = work.validations[0].tag;
        await_validator(&work);
        rt.block_on(work.poll(&mut engine, &mut events, 0, &config, &host)).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(engine.view().unwrap().step, Step::Propose);
        work.schedule(&mut engine, &host, &mut events, 1, &config).unwrap();
        assert!(work.asker.asked.is_none() && !work.validations[0].ready, "no retry without a retry event");
        events.retries[0] = Some(tag);
        work.schedule(&mut engine, &host, &mut events, 2, &config).unwrap();
        assert!(std::ptr::eq(allocation.as_ptr(), Arc::as_ptr(&work.validations[0].value)),
                "retry reuses the exact immutable allocation");
        await_validator(&work);
        rt.block_on(work.poll(&mut engine, &mut events, 2, &config, &host)).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2, "Host verdict is not cached");
        assert_eq!(engine.view().unwrap().step, Step::Decided);
        work.schedule(&mut engine, &host, &mut events, 3, &config).unwrap();
        assert!(work.validations.is_empty());
        assert!(allocation.upgrade().is_none(), "resolved generation drops its cached body");
        work.retire();
        assert!(work.decision.is_none());
        let phases = config.metrics.as_ref().unwrap().snapshot().phases;
        assert_eq!(phases.host_schedule.calls, 4);
        assert_eq!(phases.host_poll.calls, 2);
        assert_eq!(phases.host_validate_completed.calls, 2);
        assert_eq!(phases.core_host_completion.calls, 2);
        assert_eq!(phases.host_propose_completed.calls, 0);
        assert!(phases.host_poll.wall_ns >= phases.core_host_completion.wall_ns);
    }

    fn blocked_validator() -> (
        HostCallbacks,
        std::sync::mpsc::Sender<()>,
        Arc<std::sync::atomic::AtomicUsize>,
    ) {
        use std::sync::{Mutex, atomic::{AtomicUsize, Ordering}, mpsc};
        // Each check blocks the validator thread until the test releases it.
        let (release, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let calls = Arc::new(AtomicUsize::new(0));
        let observed_calls = calls.clone();
        let host = HostCallbacks {
            propose: ClosureToProposeNewBlock(Arc::new(|| Box::pin(std::future::pending()))),
            validate: ClosureToValidateProposedBlock(Arc::new(move |_| {
                observed_calls.fetch_add(1, Ordering::SeqCst);
                gate.lock().unwrap().recv().unwrap();
                Box::pin(async { (TMStatus::Pass, TMStatusReason::None) })
            })),
            push_decided: ClosureToPushDecidedBlock(Arc::new(|_, _| Box::pin(std::future::pending()))),
            read_tip: ClosureToReadDecidedTip(Arc::new(|_| None)),
            update_peers: ClosureToUpdatePeers(Arc::new(|_| Box::pin(async {}))),
            votes_for: VotesFor::default(),
            has_candidate: HasCandidate::default(),
            access: AccessEngine::default(),
        };
        (host, release, calls)
    }

    #[test]
    fn blocked_validator_cannot_extend_the_prevote_deadline() {
        let (config, key) = fixture();
        let c = config.chain_config(&config.initial_roster, config.vote_namespace).unwrap().unwrap();
        let mut engine = Engine::boot(super::super::MemoryStore::default(), key, c.clone()).unwrap();
        let mut events = Events::default();
        engine.set_emission(Emission::Guided);
        engine.init(&c, BftHeight64(1), 0, &mut events).unwrap();
        let deadline = config.timeouts.propose;
        engine.elapse_coalesced(deadline - 1, &mut events).unwrap();
        let packet = decision_packet(&c, &body(1), config.limits());
        wire::decode_frame(&packet, config.limits()).unwrap().with_frame(|frame| {
            // Deliver just the proposal, without the decision certificate.
            let proposal = Frame { message: Message::Ordinary, groups: &[], ..frame };
            engine.receive(proposal, None, &mut events).unwrap()
        });
        let (host, release, _) = blocked_validator();
        let mut work = HostWork::default();
        work.schedule(&mut engine, &host, &mut events, deadline - 1, &config).unwrap();
        assert!(work.asker.asked.is_some());
        assert!(engine.own_current(VoteKind::Prevote).is_none());
        engine.elapse_coalesced(1, &mut events).unwrap();
        assert_eq!(engine.own_current(VoteKind::Prevote).unwrap().content.id, None);
        assert!(!work.asker.port.as_ref().unwrap().is_free());
        release.send(()).unwrap();
        await_validator(&work);
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(work.poll(&mut engine, &mut events, deadline, &config, &host)).unwrap();
        assert!(work.asker.asked.is_none());
        assert_eq!(engine.own_current(VoteKind::Prevote).unwrap().content.id, None);
    }

    #[test]
    fn validation_rotates_across_roles_despite_replacement_and_retries() {
        let (host, release, calls) = blocked_validator();
        let mut work = HostWork::default();
        let pending = BodyTag { height: BftHeight64(1), header: [7; 32], generation: 1 };
        for i in 0..9 {
            // Both competing tags change between admissions. The pending
            // generation stays due, even if every current retry is ready.
            let own = ProposalTag { height: BftHeight64(1), round: i };
            let current = BodyTag { height: BftHeight64(1), header: [3; 32], generation: i + 2 };
            work.acquisition = Some(Acquisition {
                tag: own, work: None, body: Some(Arc::new(BlockValue(vec![0]))),
            });
            work.validations = [current, pending].map(|tag| Validation {
                tag, value: Arc::new(BlockValue(vec![1])), reason: TMStatusReason::None, ready: true,
            }).into();
            let expected = [Asked::Own(own), Asked::Body(current), Asked::Body(pending)][i as usize % 3];
            work.schedule_validation(&host, Some(current), Some(pending)).unwrap();
            assert_eq!(work.asker.asked.unwrap().0, expected);
            let next = work.first_validation;
            work.schedule_validation(&host, Some(current), Some(pending)).unwrap();
            assert_eq!(work.first_validation, next, "busy polls cannot consume a turn");
            release.send(()).unwrap();
            await_validator(&work);
            let mut cx = Context::from_waker(std::task::Waker::noop());
            assert_eq!(work.asker.poll(&mut cx, None).unwrap().0, expected);
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 9);
    }

    #[test]
    fn one_validity_request_is_out_and_a_stale_answer_only_frees_the_channel() {
        use std::sync::atomic::Ordering;
        let (config, key) = fixture();
        let c = config
            .chain_config(&config.initial_roster, config.vote_namespace)
            .unwrap()
            .unwrap();
        let mut engine = Engine::boot(super::super::MemoryStore::default(), key, c.clone()).unwrap();
        let mut events = Events::default();
        engine.set_emission(Emission::Guided);
        engine.init(&c, BftHeight64(1), 0, &mut events).unwrap();
        let packet = decision_packet(&c, &body(1), config.limits());
        wire::decode_frame(&packet, config.limits()).unwrap().with_frame(|frame| {
            engine.receive(frame, None, &mut events).unwrap()
        });
        let (host, release, calls) = blocked_validator();
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let mut work = HostWork::default();
        work.schedule(&mut engine, &host, &mut events, 0, &config).unwrap();
        let tag = work.validations[0].tag;
        assert_eq!(work.asker.asked.map(|(asked, _)| asked), Some(Asked::Body(tag)));
        // A retry while the request is out waits for the channel: nothing is queued.
        events.retries[0] = Some(tag);
        work.schedule(&mut engine, &host, &mut events, 1, &config).unwrap();
        assert!(work.validations[0].ready, "the retry is due, not submitted");
        // A restart of this height's work drops what the request was for, not the request.
        work.retire();
        assert!(work.validations.is_empty());
        assert!(work.asker.asked.is_some(), "the request stays out until it answers");
        release.send(()).unwrap();
        await_validator(&work);
        rt.block_on(work.poll(&mut engine, &mut events, 1, &config, &host)).unwrap();
        assert!(work.asker.asked.is_none(), "the answer frees the channel");
        assert_eq!(engine.view().unwrap().step, Step::Propose, "a stale answer is dropped");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // The body is retained again and asked afresh; this answer applies.
        events.retries = [None; 2];
        work.schedule(&mut engine, &host, &mut events, 2, &config).unwrap();
        assert_eq!(work.asker.asked.map(|(asked, _)| asked), Some(Asked::Body(tag)));
        release.send(()).unwrap();
        await_validator(&work);
        rt.block_on(work.poll(&mut engine, &mut events, 2, &config, &host)).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(engine.view().unwrap().step, Step::Decided);
    }

    #[test]
    fn delayed_validation_cannot_complete_reacquired_decision() {
        for (emission, misattribute_answer) in [Emission::Reference, Emission::CompactLive, Emission::Guided]
            .into_iter().flat_map(|mode| [false, true].map(|control| (mode, control)))
        {
            let (config, key) = fixture();
            let c = config.chain_config(&config.initial_roster, config.vote_namespace).unwrap().unwrap();
            let mut engine = Engine::boot(super::super::MemoryStore::default(), key, c.clone()).unwrap();
            let mut events = Events::default();
            engine.set_emission(emission);
            engine.init(&c, BftHeight64(1), 0, &mut events).unwrap();
            let packet = decision_packet(&c, &body(1), config.limits());
            let receive = |engine: &mut Engine<super::super::MemoryStore>, events: &mut Events| {
                wire::decode_frame(&packet, config.limits()).unwrap().with_frame(|frame| {
                    engine.receive(frame, None, events).unwrap()
                });
            };
            receive(&mut engine, &mut events);
            let (host, release, calls) = blocked_validator();
            let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
            let mut work = HostWork::default();
            work.schedule(&mut engine, &host, &mut events, 0, &config).unwrap();
            let old = work.validations[0].tag;
            // Isolate retirement from protocol reachability: release the retained
            // references, then reacquire the identical signed decision via receive.
            work.retire();
            let mut d = engine.d().clone();
            d.slot = None;
            d.pending = None;
            engine.commit(d).unwrap();
            receive(&mut engine, &mut events);
            work.schedule(&mut engine, &host, &mut events, 1, &config).unwrap();
            let new = work.validations[0].tag;
            assert_eq!(old.header, new.header);
            assert_ne!(old.generation, new.generation);
            assert_eq!(work.asker.asked.unwrap().0, Asked::Body(old));
            assert!(work.validations[0].ready);
            if misattribute_answer {
                // Negative control: model loss of the outstanding request's identity.
                work.asker.asked.as_mut().unwrap().0 = Asked::Body(new);
            }
            release.send(()).unwrap();
            await_validator(&work);
            rt.block_on(work.poll(&mut engine, &mut events, 1, &config, &host)).unwrap();
            assert_eq!(engine.view().unwrap().step == Step::Decided, misattribute_answer);
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
            if !misattribute_answer {
                work.schedule(&mut engine, &host, &mut events, 2, &config).unwrap();
                assert_eq!(work.asker.asked.unwrap().0, Asked::Body(new));
                release.send(()).unwrap();
                await_validator(&work);
                rt.block_on(work.poll(&mut engine, &mut events, 2, &config, &host)).unwrap();
                assert_eq!(engine.view().unwrap().step, Step::Decided);
                assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
            }
        }
    }

    include!("runtime/p108_public_retirement.rs");

    #[test]
    fn hello_admission_requires_a_distinct_remote_identity_and_current_session() {
        let local = SigningKey::from([1; 32]);
        let remote = SigningKey::from([2; 32]);
        let identity = |key: &SigningKey| PubKeyID(crate::engine::single_key_identity(&PublicKey::Ed25519(VerificationKeyBytes::from(key).into())));
        let public = identity(&local);
        let remote_public = identity(&remote);
        assert_eq!(
            verify_hello(&hello_packet(&local, &[3; 64]), &[3; 64], public),
            None
        );
        assert_eq!(
            verify_hello(&hello_packet(&remote, &[3; 64]), &[3; 64], public),
            Some((remote_public, PublicKey::Ed25519(VerificationKeyBytes::from(&remote).into())))
        );
        assert_eq!(
            verify_hello(&hello_packet(&remote, &[3; 64]), &[4; 64], public),
            None
        );
    }
}
