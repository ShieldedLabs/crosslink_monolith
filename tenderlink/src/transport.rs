//! Shared STP transport for Crosslink's base and BFT protocols.
//!
//! One network thread drives the [`Pump`]. [`NetworkThreadHandle`] owns the
//! [`LockfreeEndpoint`]. Both protocols share one endpoint, key and port.
//!
//! Each sync loop attaches to [`SharedTransport`] as a [`Consumer`]. On each
//! tick it submits connection requests and outgoing messages through its
//! [`ConsumerHandle`] and receives live connections and incoming messages.
//! Either loop can drain STP under a short lock. The first byte selects the
//! protocol's bounded inbox, so neither loop waits for the other's tick.
//!
//! A connection stays open while either consumer wants it. Either consumer
//! can close it for both (see [`ConsumerHandle::service`]).
//!
//! Every queue is bounded:
//! - the three STP rings (send, control, receive) by [`TransportLimits::rings`];
//! - each peer's three local outboxes (one per [`Channel`]) by
//!   [`TransportLimits::peer_outbox_bytes`] and [`TransportLimits::peer_outbox_messages`]
//!   each, so at most three times those per peer in total (24 MiB / 12288 messages by default);
//! - each consumer's inbox by [`TransportLimits::consumer_inbox_bytes`] and
//!   [`TransportLimits::consumer_inbox_messages`];
//! - connection attempts in flight, and so queued connect commands, by
//!   [`TransportLimits::max_pending_connects`];
//! - disconnect intents by the peer table itself: closing is a flag on the peer's entry, set
//!   once and cleared when STP's control ring takes the disconnect, so repeated service calls
//!   with the ring full queue nothing new.
//!
//! Three channels, each its own STP send queue per connection: [`Channel::BftLive`] for
//! tenderlink's consensus traffic, [`Channel::Control`] for the base protocol's small messages
//! (status, requests) and [`Channel::Bulk`] for whole blocks and historical BFT decisions. STP
//! shares a connection's bandwidth between its busy queues by equal-weight byte service, so a
//! vote or a status does not wait behind a block to the same peer, and tenderlink's resends
//! cannot crowd out the base protocol's requests. A consumer's `send_unreliable` goes on its
//! own live channel (BftLive or Control) and `send_bulk` on Bulk.
//!
//! Flow control is early, not drop-after-producing: a message leaves a (peer, channel) outbox
//! for the shared send ring only when STP can take it at once (see `flush_outboxes`), control
//! outboxes before bulk ones, and producers ask [`NetworkThreadHandle::send_budget`] before
//! building large messages. Outbox drops are counted in [`TransportStats`]; they are
//! the overflow path, not the steady-state one.
//!
//! [`TransportLimits::max_upload_bytes_per_second`] caps the message bytes the node hands STP
//! per second, over all peers and both consumers (see `ByteLimiter`). Only [`Channel::Bulk`]
//! waits for it: consensus traffic, statuses and requests always go, so the cap cannot stall
//! BFT or cut a peer off, but they count against it and bulk gets what they leave. Held bulk
//! stays in its outbox, which lowers `send_budget`, so producers stop building responses rather
//! than having them dropped. STP's own overhead (headers, FEC, ACKs) comes on top of the cap.
//! [`TransportLimits::max_download_bytes_per_second`] counts every message that arrives; a peer
//! cannot be stopped from sending, so the base protocol asks for no blocks, BFT decisions or
//! transaction bodies while [`ConsumerHandle::may_download`] says arrivals are over it.
//!
//! STP is best-effort. A message accepted here can still be lost on the wire, so request /
//! response protocols on top keep their own timeouts and retries.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use shielded_transport_pigeon::pump::{Event, LockfreeEndpoint, RingConfig};
use shielded_transport_pigeon::stp::{
    ConnectionKey, Dscp, IdentityKeyPair, MAGIC2_APP_CROSSLINK, NetworkThreadOptions, Pump, RateLimits,
    STPAddress, new_pump_with_options,
};

#[cfg(feature = "bench")]
pub(crate) mod protocol;
pub mod admission_plan;
mod live_admission;
#[cfg(test)]
mod wan_tests;
#[cfg(test)]
mod refused_projection;
pub mod capacity_plan;
mod joint_dials;
mod shared_leases;
pub use shared_leases::{DialAvailabilitySnapshot, SharedRequestToken};
pub use joint_dials::RecoverySession;
mod seed_recovery;
mod seed_rotation;

/// Advisory send capacity for one connected peer and channel.
///
/// `backlog_bytes` includes local outbox bytes and STP's remaining planned-send
/// payload bytes, not receiver custody or all native/FEC/rescue allocations.
/// `outbox_slots` counts only LOCAL outbox slots: STP has a separate native
/// message bound and does not expose its outstanding message count.
/// Subtract every message staged since this observation before encoding more.
/// This is not a reservation against another producer on the shared channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendCapacity {
    pub backlog_bytes: u64,
    pub available_bytes: u64,
    pub outbox_slots: usize,
}

/// Capacity observations for every connected transport peer, including peers
/// not admitted by a particular consumer. The aggregate uses saturating sums.
#[derive(Debug, Default)]
pub struct SendCapacitySnapshot {
    pub backlog_bytes: u64,
    pub peers: Vec<(ConnectionKey, SendCapacity)>,
}

/// Which STP send queue of a connection a message travels on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// Tenderlink's consensus traffic (votes, proposals, hello); flushed to STP first.
    BftLive = 0,
    /// The base protocol's small messages (status, requests).
    Control = 1,
    /// Large payloads: whole blocks, historical BFT decisions.
    Bulk = 2,
}

impl Channel {
    /// In flush order.
    pub const ALL: [Channel; 3] = [Channel::BftLive, Channel::Control, Channel::Bulk];

    fn queue(self) -> usize {
        self as usize
    }
}

/// The first byte of every message names its family, then its type within the family. Bit 7
/// picks the family:
/// - [`MESSAGE_FAMILY_BASE`] (0x00..=0x7F): the base protocol, PoW sync and transaction relay.
///   It does not depend on BFT, so it can ship without it. Its types are new_network's
///   `PACKET_TYPE_*`.
/// - [`MESSAGE_FAMILY_BFT`] (0x80..=0xFF): tenderlink. Bit 6 flags a status block after the
///   header, and bits 0..=5 are the type.
///
/// One byte routes any message to its consumer; STP cannot, since a received message does not
/// say which send queue it travelled on.
pub const MESSAGE_FAMILY_MASK: u8 = 0x80;
pub const MESSAGE_FAMILY_BASE: u8 = 0x00;
pub const MESSAGE_FAMILY_BFT: u8 = 0x80;

/// The family of a message, from its first byte.
pub fn message_family(first_byte: u8) -> u8 {
    first_byte & MESSAGE_FAMILY_MASK
}

/// Largest message either sync loop sends. A whole Zcash block (2 MB at most) plus its
/// header fits with room to spare; the receive side refuses anything bigger.
pub const MAX_MESSAGE_SIZE: usize = 4 << 20;

/// The STP application ID (`magic2`) of the network with this magic. An STP handshake completes only
/// between endpoints that share one, so nodes of different networks cannot connect, even when they
/// learn each other's addresses and share a genesis block. Distinct magics give distinct IDs, none of
/// them zero, which STP reserves.
pub const fn application_id(network_magic: [u8; 4]) -> u64 {
    MAGIC2_APP_CROSSLINK ^ u32::from_le_bytes(network_magic) as u64
}

#[derive(Debug, Clone)]
pub struct TransportLimits {
    /// The only STP application this endpoint speaks: see [`application_id`].
    pub application_id: u64,
    pub max_message_size: usize,
    pub rings: RingConfig,
    /// Bytes one (peer, channel) outbox may hold before new messages to it are dropped.
    pub peer_outbox_bytes: usize,
    /// Messages one (peer, channel) outbox may hold before new messages to it are dropped.
    pub peer_outbox_messages: usize,
    /// A (peer, channel)'s next message enters STP's send ring only if that STP queue has
    /// nothing untransmitted or the message still fits under this many bytes. It is
    /// clamped to the core's minimum per-peer queue capacity
    /// (`min(send_buffer_params.1, send_buffer_params.2)`) so a message in
    /// the shared ring is always admissible (see `flush_outboxes`).
    pub peer_high_water_bytes: u64,
    pub max_pending_connects: usize,
    /// A connection attempt with no outcome after this long is forgotten locally. See also
    /// [`STARTED_DIAL_TIMEOUT`].
    pub connect_timeout: Duration,
    /// A connection the caller stops listing as wanted is closed once it is this old.
    pub unwanted_grace: Duration,
    /// Messages one consumer's inbox may hold before new ones for it are dropped.
    pub consumer_inbox_messages: usize,
    /// Bytes one consumer's inbox may hold before new messages for it are dropped.
    pub consumer_inbox_bytes: usize,
    /// Messages, and bytes, one peer may hold in one consumer's inbox: a peer sending faster
    /// than the consumer drains loses its own messages, not other peers'.
    pub consumer_inbox_peer_messages: usize,
    pub consumer_inbox_peer_bytes: usize,
    /// Connections a peer opened to us that we keep at once; more are closed as they arrive.
    pub max_inbound_connections: usize,
    /// Message bytes per second the node hands STP, over every peer and channel; 0 for no cap.
    pub max_upload_bytes_per_second: u64,
    /// Message bytes per second arriving from every peer that [`NetworkThreadHandle::may_download`]
    /// keeps under; 0 for no cap. Peers send what they like, so the consumers enforce it by
    /// asking for nothing large while it is over.
    pub max_download_bytes_per_second: u64,
    /// Established or reconnecting outbound sessions plus pending local dials.
    pub max_outbound_connections: usize,
    /// DATA pacing and congestion feedback for the shared STP endpoint.
    pub rate_limits: RateLimits,
}

impl Default for TransportLimits {
    fn default() -> Self {
        Self {
            application_id: MAGIC2_APP_CROSSLINK,
            max_message_size: MAX_MESSAGE_SIZE,
            rings: RingConfig {
                send: 1024,
                control: 256,
                receive: 4096,
            },
            peer_outbox_bytes: 8 << 20,
            peer_outbox_messages: 4096,
            peer_high_water_bytes: 512 * 1024,
            max_pending_connects: 256,
            connect_timeout: Duration::from_secs(60),
            unwanted_grace: Duration::from_secs(30),
            // Twice the receive ring, and room for a few whole blocks and decision batches.
            consumer_inbox_messages: 8192,
            consumer_inbox_bytes: 64 << 20,
            // An eighth of the inbox: eight peers at their cap fill it.
            consumer_inbox_peer_messages: 1024,
            consumer_inbox_peer_bytes: 8 << 20,
            max_inbound_connections: 64,
            max_upload_bytes_per_second: 0,
            max_download_bytes_per_second: 0,
            max_outbound_connections: 32,
            rate_limits: RateLimits {
                out_total: Some(10_000),
                in_total: Some(10_000),
                ..RateLimits::default()
            },
        }
    }
}

const NANOS_PER_SECOND: i128 = 1_000_000_000;

/// A dial that has left our queue holds its place at least this long, or the place could be lent
/// again while STP still dials. STP gives a dial 30 s; the rest is for STP to pick the dial up and
/// for its report to reach us.
const STARTED_DIAL_TIMEOUT: Duration = Duration::from_secs(45);

/// For this long after we give up a dial, a report that a dial to that peer timed out is about the
/// dial we gave up: STP gives a later one 30 s of its own.
const LATE_TIMEOUT_WINDOW: Duration = Duration::from_secs(30);

/// A peer keeps its slot at least this long: time for a finalizer to prove its key with a hello, so
/// newcomers cannot push it out first.
const EVICTION_GRACE: Duration = Duration::from_secs(20);

/// The /16 of an IPv4 address or the /32 of an IPv6 one: a crude stand-in for who runs the
/// address. Many addresses inside one prefix are cheap, and addresses across many are not.
pub fn address_prefix(ip: std::net::Ipv6Addr) -> u128 {
    u128::from(ip) >> if ip.to_ipv4_mapped().is_some() { 16 } else { 96 }
}

/// The [`address_prefix`] whose peers share a limit on connection slots. `None` for loopback,
/// private and link-local addresses, which nobody can hold from across the internet.
pub fn address_group(ip: std::net::Ipv6Addr) -> Option<u128> {
    let local = match ip.to_ipv4_mapped() {
        Some(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        None => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    };
    (!local).then(|| address_prefix(ip))
}

/// How many of `slots` the unprotected peers of one address group may hold.
fn group_share(slots: usize) -> usize {
    slots.div_ceil(8)
}

/// How many of `slots` are kept for finalizers over other peers. The rest stay open to everyone,
/// so a hostile roster cannot cut a node off from the PoW network.
fn finalizer_share(slots: usize) -> usize {
    slots.div_ceil(2)
}

/// What a peer is to finality, in the order we give up connections: `Other` first.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PeerTier {
    #[default]
    Other,
    /// Proved the key of a finalizer on the next roster.
    NextRoster,
    /// Proved the key of a finalizer on the current roster.
    CurrentRoster,
}

/// A token bucket over message bytes, counted in byte-nanoseconds so refills are exact. It holds
/// at most a quarter second of the rate, more than either loop's idle tick, so bulk held for the
/// next service loses no throughput.
///
/// Held traffic goes while the credit is positive and may take it negative (`charge`): a block
/// larger than the bucket still goes, and the debt holds back what follows until the average is
/// back under the rate. Upload's unheld traffic (`charge_floored`) takes the credit down to at
/// most a second's debt, so bulk resumes within a second of it stopping, however far it went
/// over the cap. Download charges everything in full: what peers send unasked is bandwidth
/// spent all the same, so it delays what we ask for.
#[derive(Debug, Clone, Default)]
struct ByteLimiter {
    bytes_per_second: u64,
    credit: i128,
    last: Option<Instant>,
}

impl ByteLimiter {
    fn new(bytes_per_second: u64) -> Self {
        Self { bytes_per_second, ..Default::default() }
    }

    fn burst(&self) -> i128 {
        self.bytes_per_second as i128 * NANOS_PER_SECOND / 4
    }

    fn refill(&mut self, now: Instant) {
        if self.bytes_per_second == 0 {
            return;
        }
        let Some(last) = self.last.replace(now) else {
            self.credit = self.burst();
            return;
        };
        let elapsed = now.saturating_duration_since(last).as_nanos() as i128;
        let room = (self.burst() - self.credit).max(0);
        self.credit += (self.bytes_per_second as i128).saturating_mul(elapsed).min(room);
    }

    fn may_go(&self) -> bool {
        self.bytes_per_second == 0 || self.credit > 0
    }

    fn charge(&mut self, bytes: usize) {
        if self.bytes_per_second != 0 {
            self.credit -= bytes as i128 * NANOS_PER_SECOND;
        }
    }

    fn charge_floored(&mut self, bytes: usize) {
        if self.bytes_per_second != 0 {
            let floor = -(self.bytes_per_second as i128) * NANOS_PER_SECOND;
            self.credit = (self.credit - bytes as i128 * NANOS_PER_SECOND).max(floor.min(self.credit));
        }
    }
}

#[derive(Default)]
pub struct NetworkThreadPush {
    pub initiate_connections: Vec<STPAddress>,
    pub wanted_connections: Vec<(STPAddress, [u8; 64])>,
    /// Messages for [`Channel::Control`].
    pub send_unreliable: Vec<(ConnectionKey, Vec<u8>)>,
    /// Messages for [`Channel::Bulk`].
    pub send_bulk: Vec<(ConnectionKey, Vec<u8>)>,
    /// Messages for [`Channel::BftLive`]. A [`ConsumerHandle`] fills it from a BFT consumer's
    /// `send_unreliable`.
    pub send_bft_live: Vec<(ConnectionKey, Vec<u8>)>,
}

#[derive(Default)]
pub struct NetworkThreadPull {
    pub current_connections: Vec<(STPAddress, [u8; 64])>,
    pub received_unreliable_messages: VecDeque<(ConnectionKey, Vec<u8>)>,
}

/// Aggregate public group and capacity observations under one transport lock.
/// Seed sessions include both directions. None of these counts measures ownership.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Connectivity {
    pub inbound_groups: usize,
    pub outbound_groups: usize,
    pub inbound_occupied: usize,
    pub outbound_occupied: usize,
    pub reconnecting: usize,
    pub configured: usize,
    pub visible_seeds: usize,
    pub pending_seeds: usize,
    pub pending: usize,
    pub queued: usize,
    pub withdrawn: u64,
    pub recalled: u64,
}

/// Local counters, plus STP's own ring counters at the time of the call.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TransportStats {
    pub outbox_dropped_messages: u64,
    pub outbox_dropped_bytes: u64,
    pub send_to_unknown_peer_dropped: u64,
    pub oversized_dropped: u64,
    pub connects_skipped: u64,
    pub connects_failed: u64,
    pub ring_sent: u64,
    pub ring_received: u64,
    pub ring_receive_dropped_full: u64,
    pub ring_inbound_refused_full: u64,
    pub ring_send_head_blocked: u64,
    pub ring_send_dropped_unknown: u64,
    pub ring_send_dropped_oversized: u64,
    /// Received messages dropped because the session they arrived on was replaced before their
    /// consumer took them: they belong to a session the consumer no longer has.
    pub stale_session_messages: u64,
    /// Messages a consumer sent for a session that was replaced before they were queued: the
    /// consumer had not yet seen the new session, so they were meant for the old one.
    pub stale_session_sends: u64,
    /// Received messages dropped because their consumer's inbox was full or it was not attached.
    pub inbox_dropped_messages: u64,
    pub inbox_dropped_bytes: u64,
    /// Connections a consumer killed (stopped wanting after being offered them).
    pub kills: u64,
    /// Connects not made because their key was killed recently.
    pub redials_skipped: u64,
    /// Dials of keys outside `SharedTransport::dial_only`, dropped.
    pub dials_not_allowed: u64,
    /// Connections a peer opened that no slot could be found for, closed at once.
    pub inbound_refused: u64,
    /// Unsent ordinary requests withdrawn for the recovery place.
    pub seed_queue_recalls: u64,
    /// Live outbound sessions recalled for seed recovery, included in evicted.
    pub seed_live_recalls: u64,
    /// Unsent loans withdrawn under joint accounting.
    pub borrowed_queue_recalls: u64,
    /// Established loans recalled under joint accounting.
    pub borrowed_live_recalls: u64,
    /// Connections closed to make room for another.
    pub evicted: u64,
    /// Dials not made because their address group already holds its share of outbound slots.
    pub dials_past_group_share: u64,
}

#[derive(Default)]
struct Outbox {
    messages: VecDeque<Vec<u8>>,
    bytes: usize,
}

impl Outbox {
    fn clear(&mut self) {
        self.messages.clear();
        self.bytes = 0;
    }
}

struct PeerState {
    address: STPAddress,
    handshake_hash: [u8; 64],
    connected_at: Instant,
    /// When the peer took its slot. A new session in the same slot leaves it alone, or a peer could
    /// repeat its handshake to stay within the eviction grace for good.
    admitted_at: Instant,
    outboxes: [Outbox; Channel::ALL.len()], // indexed by Channel

    /// The caller no longer wants this session; a disconnect is owed to STP. The peer is
    /// hidden from callers meanwhile and leaves the table once STP accepts the disconnect.
    closing: bool,
    /// Opened by the peer, not dialled by us; counted against `max_inbound_connections`.
    inbound: bool,
    /// Proved on this session. A new session starts as `Other`.
    tier: PeerTier,
    /// STP is replacing this association; retain its admission/close intent, not its sends.
    /// Hidden until Connected or ConnectFailed; requests coalesce locally while STP owns progress.
    reconnecting: bool,
}

impl PeerState {
    fn is_connected(&self) -> bool {
        !self.closing && !self.reconnecting
    }
}

struct PumpThread {
    cancel: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl PumpThread {
    fn start(mut pump: Pump, port: u16) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        let join = std::thread::Builder::new()
            .name(format!("stp-pump-{port}"))
            .spawn(move || {
                // run_for parks on the socket/wake when idle, so this does not spin; the
                // slice bounds how long a stop request waits to be noticed.
                while !stop.load(Ordering::Acquire) {
                    pump.run_for(Duration::from_millis(50));
                }
                // Dropping the pump closes the UDP socket.
            })
            .expect("failed to spawn the STP network thread");
        Self {
            cancel,
            join: Some(join),
        }
    }

    fn stop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            if join.join().is_err() {
                tracing::error!(name: "network.transport_thread_panicked", "STP network thread panicked");
            }
        }
    }
}

/// Local command provenance, never a socket-send or wire-initiator receipt.
struct OutboundAdmission {
    address: STPAddress,
    requested_at: Instant,
    epoch: Option<[u8; 64]>,
}

/// The transport of one sync loop. See the module docs.
pub struct NetworkThreadHandle {
    #[cfg(feature = "seed-simulation")]
    simulated: Option<simulation::Control>,
    seed_trace: Option<network_trace::SeedTrace>,
    endpoint: LockfreeEndpoint,
    pump: PumpThread,
    my_public_keys: Vec<Vec<u8>>,
    limits: TransportLimits,
    peers: HashMap<ConnectionKey, PeerState>,
    connecting: HashMap<ConnectionKey, Instant>,
    /// For each dial in `connecting` that has left our queue, the time there and the time it left.
    started_dials: HashMap<ConnectionKey, (Instant, Instant)>,
    /// When we gave up a dial that STP had not reported on.
    given_up_dials: HashMap<ConnectionKey, Instant>,
    accepted_outbound: HashMap<ConnectionKey, OutboundAdmission>,
    /// Peers the operator configured: outside the group shares, and never evicted.
    configured: seed_rotation::ConfiguredPeers,
    recovery: seed_recovery::Recovery,
    joint_policy: Option<capacity_plan::CapacityPolicy>,
    shared_leases: shared_leases::SharedLeases,
    admission_policy: Option<admission_plan::Policy>,
    pub(super) trial: Option<(ConnectionKey, Instant)>,
    joint_seed_demand: usize,
    /// Where finalizers last proved their keys. Dials to them have their own share of the
    /// outbound slots.
    finalizer_addresses: HashMap<ConnectionKey, PeerTier>,
    /// Connects not yet accepted by STP's control ring; each is also in `connecting`.
    pending_connects: VecDeque<STPAddress>,
    stats: TransportStats,
    flush_cursor: usize,
    upload: ByteLimiter,
    download: ByteLimiter,
    #[cfg(feature = "bench")]
    protocol_request: Option<protocol::Request>,
}

impl Drop for NetworkThreadHandle {
    fn drop(&mut self) {
        // Close cancels (does not flush) and wakes the pump; then stop and join its thread.
        self.endpoint.close();
        self.pump.stop();
    }
}

/// One exchange with the network thread. `None` means the network thread has stopped (its
/// socket failed or it panicked) or that this consumer was replaced; callers keep their
/// previous connection list rather than an empty one.
pub fn service_connections(
    handle: &mut ConsumerHandle,
    push: NetworkThreadPush,
) -> Option<NetworkThreadPull> {
    handle.service(push)
}

/// Which protocol a consumer of a [`SharedTransport`] speaks: it receives that family's
/// messages, and its small messages travel on that protocol's live channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consumer {
    /// new_network: PoW sync and Crosslink's extensions to it ([`MESSAGE_FAMILY_BASE`]).
    Base = 0,
    /// tenderlink ([`MESSAGE_FAMILY_BFT`]).
    Bft = 1,
}

impl Consumer {
    const COUNT: usize = 2;

    fn of_message(first_byte: u8) -> Consumer {
        if message_family(first_byte) == MESSAGE_FAMILY_BFT {
            Consumer::Bft
        } else {
            Consumer::Base
        }
    }
}

/// Assumption the hub's kill detection rests on: a consumer leaves a connection out of its
/// `wanted_connections` only to kill it. Both sync loops build that list from the connections
/// the last service returned, and take a peer out of it only on a kill path. A removal for any
/// other reason (idle, over a peer limit) would be read as a kill and close the connection for
/// every consumer, so every site that removes a connection from that list names this.
///
/// A key whose handshake hash changes is a new session (STP replaces a restarted peer's session
/// in place, so the key never leaves the list). A consumer must treat it as one: per-session
/// state kept by key alone (tenderlink's ID verification) is stale and would kill the new one.
pub const ASSUME_WANTED_OMITS_ONLY_KILLS: () = ();

/// A killed connection's key is not re-dialled for 1 s, doubling per kill up to 64 s; the
/// strikes are forgotten once the backoff has lapsed for another `REDIAL_BACKOFF_MAX`.
const REDIAL_BACKOFF_MIN: Duration = Duration::from_secs(1);
const REDIAL_BACKOFF_MAX: Duration = Duration::from_secs(64);

struct Redial {
    strikes: u32,
    retry_at: Instant,
}

/// Called when messages for a consumer arrive between its services, so it can service sooner
/// than its own idle wait would. It must be cheap and must not block: the dispatch thread calls
/// it, and wakes that arrive together should share one service (tenderlink's `wake_engine`, the
/// sync loop's `wake_sync_thread`).
pub type Waker = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct ConsumerState {
    /// See [`Waker`]; `None` for a consumer that only services on its own schedule.
    waker: Option<Waker>,
    /// Bumped on every attach, so a replaced handle neither services nor detaches its successor.
    generation: u64,
    attached: bool,
    wanted: Vec<(STPAddress, [u8; 64])>,
    /// The sessions (key, handshake hash) the last service handed this consumer. One it no
    /// longer wants is one it killed.
    offered: HashMap<ConnectionKey, [u8; 64]>,
    /// Each message with the session (handshake hash) it arrived on.
    inbox: SessionMessages,
    inbox_bytes: usize,
    admission: Option<live_admission::FairInbox>,
    ingress_claims: Option<live_admission::IngressClaims>,
    shared_intents: HashMap<ConnectionKey, shared_leases::Intent>,
    shared_serial: u64,
    /// Each peer's (messages, bytes) in `inbox`; emptied with it.
    inbox_by_peer: HashMap<ConnectionKey, (usize, usize)>,
}

/// Received messages, each with the session (handshake hash) it arrived on. A key's session can
/// change between a message's arrival and its consumer taking it (STP replaces a restarted peer's
/// session in place), so a message is only handed over if its session is still the key's.
type SessionMessages = VecDeque<(ConnectionKey, [u8; 64], Vec<u8>)>;

struct Hub {
    handle: NetworkThreadHandle,
    consumers: [ConsumerState; Consumer::COUNT],
    redial: HashMap<ConnectionKey, Redial>,
    lock_times: [LockTimes; Consumer::COUNT],
    /// If set, the only keys dialled, whichever consumer asks (`SharedTransport::dial_only`).
    dial_only: Option<HashSet<ConnectionKey>>,
}

/// The longest one consumer's `service` waited for the hub's lock, and held it, since these
/// were last taken (`ConsumerHandle::take_lock_times`): the cost of sharing the transport.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LockTimes {
    pub wait_max: Duration,
    pub hold_max: Duration,
}

/// One STP endpoint, key and port, shared by a node's protocols. Cloning shares it; the
/// endpoint closes when the last clone and consumer handle are gone. See the module docs.
#[derive(Clone)]
pub struct SharedTransport(Arc<Mutex<Hub>>);

/// A protocol's attachment to a [`SharedTransport`], used as its own transport was.
pub struct ConsumerHandle {
    hub: Arc<Mutex<Hub>>,
    consumer: Consumer,
    generation: u64,
}

fn lock(hub: &Mutex<Hub>) -> MutexGuard<'_, Hub> {
    // A consumer that panicked mid-service leaves the hub consistent enough to keep serving the
    // other: every step re-derives its state from STP's events and the next push.
    hub.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl SharedTransport {
    /// Bind `port` and start the network thread, with the bounds of [`TransportLimits::default`].
    pub fn new(
        keypairs: Vec<IdentityKeyPair>,
        port: u16,
        max_pps: Option<u64>,
        send_buffer_params: (u32, u32, u32),
    ) -> Self {
        Self::with_limits(keypairs, port, max_pps, send_buffer_params, TransportLimits::default())
    }

    pub fn with_limits(
        keypairs: Vec<IdentityKeyPair>,
        port: u16,
        max_pps: Option<u64>,
        send_buffer_params: (u32, u32, u32),
        limits: TransportLimits,
    ) -> Self {
        Self::bind(keypairs, port, max_pps, send_buffer_params, limits, None)
    }

    /// Bind only this local IP, rather than all interfaces. Useful for isolated
    /// component hosts; this does not change the permitted outgoing peer set.
    /// Only Linux can bind one address: other systems listen on every interface.
    pub fn with_bind_ip(
        keypairs: Vec<IdentityKeyPair>,
        port: u16,
        max_pps: Option<u64>,
        send_buffer_params: (u32, u32, u32),
        limits: TransportLimits,
        bind_ip: std::net::IpAddr,
    ) -> Self {
        Self::bind(keypairs, port, max_pps, send_buffer_params, limits, Some(bind_ip))
    }

    fn bind(
        keypairs: Vec<IdentityKeyPair>,
        port: u16,
        max_pps: Option<u64>,
        send_buffer_params: (u32, u32, u32),
        limits: TransportLimits,
        bind_ip: Option<std::net::IpAddr>,
    ) -> Self {
        let (mut handle, pump) = NetworkThreadHandle::new_unstarted_on(
            keypairs, port, max_pps, send_buffer_params, limits, bind_ip,
        );
        handle.pump = PumpThread::start(pump, port);
        let hub = Arc::new(Mutex::new(Hub {
            handle,
            consumers: Default::default(),
            redial: HashMap::new(),
            lock_times: Default::default(),
            dial_only: None,
        }));
        Self::spawn_dispatcher(&hub, port);
        Self(hub)
    }

    /// The dispatch thread: when STP has events, it drains them into the consumers' inboxes and
    /// wakes those that received messages, so a consumer hears of them now rather than at the end
    /// of its idle wait. Nothing else moves messages between services. It holds the hub only
    /// weakly: dropping the last clone and handle closes the endpoint, whose readiness wakes the
    /// thread to find the hub gone and exit.
    fn spawn_dispatcher(hub: &Arc<Mutex<Hub>>, port: u16) {
        let ready = lock(hub).handle.endpoint.readiness();
        let hub = Arc::downgrade(hub);
        std::thread::Builder::new()
            .name(format!("stp-dispatch-{port}"))
            .spawn(move || {
                let mut observed = 0u64;
                loop {
                    ready.wait(&mut observed);
                    let Some(hub) = hub.upgrade() else { return };
                    let wakers = {
                        let mut hub = lock(&hub);
                        if hub.handle.is_finished() {
                            return;
                        }
                        hub.dispatch()
                    };
                    for wake in wakers {
                        wake();
                    }
                }
            })
            .expect("failed to spawn the STP dispatch thread");
    }

    /// Original local dial-admission time for an accepted connect command
    /// bound to this exact current outbound address and first session epoch.
    /// This is not a socket-send receipt, proof of wire initiation, or evidence
    /// that a particular consumer caused the dial. Selection callers must
    /// check their offer predates this time; old held/started work is not new.
    pub fn outbound_admitted_at(&self, address: &STPAddress, handshake: [u8; 64]) -> Option<Instant> {
        let hub = lock(&self.0);
        hub.handle.outbound_admitted_at(address, handshake)
    }

    /// Observe one configured seed on both consumers and the dispatcher.
    pub fn set_seed_trace(&self, trace: network_trace::SeedTrace) {
        let mut hub = lock(&self.0);
        let handle = &mut hub.handle;
        trace.session(&handle.peers, |s| s.is_connected().then_some(&s.address));
        handle.seed_trace = Some(trace);
    }

    /// Dial only `keys`, whichever consumer asks: addresses learned from peers, and hole-punch
    /// requests, are not dialled. Peers may still dial us. For fixed topologies (test networks,
    /// a node kept behind its own relays).
    pub fn dial_only(&self, keys: HashSet<ConnectionKey>) {
        lock(&self.0).dial_only = Some(keys);
    }

    /// Exempt the operator's own `keys` from the address group shares and from eviction.
    pub fn set_configured_peers(&self, keys: HashSet<ConnectionKey>) {
        let mut ordered: Vec<_> = keys.into_iter().collect();
        ordered.sort_unstable();
        self.set_configured_seed_order(ordered);
    }

    /// Preserve the first occurrence of each configured key. Base and BFT
    /// share one cursor. Replacing the configuration restarts the rotation.
    pub fn set_configured_seed_order(&self, keys: impl IntoIterator<Item = ConnectionKey>) {
        let configured = keys.into_iter().collect();
        let mut hub = lock(&self.0);
        hub.handle.configured = configured;
        hub.handle.joint_seed_demand = 0;
        hub.handle.recovery.connected();
    }

    /// Snapshot for operator reporting. No peer addresses leave the hub.
    pub fn connectivity(&self) -> Connectivity {
        lock(&self.0).handle.connectivity()
    }

    /// Opt in to one seed recovery place while retaining at least this
    /// many ordinary outbound peers during live recall. None disables it.
    pub fn set_seed_recovery_floor(&self, floor: Option<std::num::NonZeroUsize>) {
        lock(&self.0).handle.recovery.configure(floor);
    }

    /// Experimentally account for public seed, finalizer and ordinary dials
    /// together. Overrides one-place recovery while enabled. Validate before
    /// changing policy. Use before the first dial to avoid legacy overbooking.
    pub fn set_joint_dial_policy(
        &self,
        policy: Option<capacity_plan::CapacityPolicy>,
    ) -> Result<(), capacity_plan::CapacityError> {
        let mut hub = lock(&self.0);
        if hub.handle.shared_leases.policy.is_some() {
            if policy == hub.handle.joint_policy { return Ok(()); }
            return Err(capacity_plan::CapacityError::SharedLeaseBusy);
        }
        if let Some(policy) = policy {
            hub.handle.joint_plan(policy)?;
        }
        hub.handle.joint_policy = policy;
        hub.handle.joint_seed_demand = 0;
        Ok(())
    }

    /// Delay established recall after a configured session disappears.
    pub fn set_seed_recall_grace(&self, grace: Duration) {
        lock(&self.0).handle.recovery.grace = grace;
    }

    /// Enable bounded fair consumer delivery, including consumers attached later.
    /// Established STP sessions provide transport authentication only: this is not
    /// proof of independent operators or application-level authorization. Current
    /// and next proved finalizers use the consensus class; all other live STP
    /// sessions use the ordinary class. Refused fitting heads get rotating
    /// claims on released capacity for one consumer-service interval. This
    /// requires recurring service and a fitting reoffer during a claimed
    /// interval; it does not imply STP ingress fairness or wire delivery.
    pub fn set_authenticated_admission(
        &self,
        policy: Option<admission_plan::Policy>,
    ) -> Result<(), admission_plan::Error> {
        if let Some(policy) = policy {
            admission_plan::AdmissionPlan::new(policy)?;
            let hub = lock(&self.0);
            if policy.global.count > hub.handle.limits.consumer_inbox_messages
                || policy.global.bytes > hub.handle.limits.consumer_inbox_bytes
            {
                return Err(admission_plan::Error::IncompatibleMinima);
            }
        }
        let mut hub = lock(&self.0);
        hub.handle.admission_policy = policy;
        for consumer in &mut hub.consumers {
            consumer.admission = None;
            consumer.ingress_claims = None;
        }
        Ok(())
    }

    /// Attach `consumer`. Attaching it again replaces the earlier handle, which from then on
    /// services nothing: a restarted tenderlink takes over from the one it replaces.
    pub fn attach(&self, consumer: Consumer) -> ConsumerHandle {
        self.attach_waking(consumer, None)
    }

    /// [`Self::attach`], with `waker` called when messages for `consumer` arrive between its
    /// services (see [`Waker`]).
    pub fn attach_with_waker(&self, consumer: Consumer, waker: Waker) -> ConsumerHandle {
        self.attach_waking(consumer, Some(waker))
    }

    fn attach_waking(&self, consumer: Consumer, waker: Option<Waker>) -> ConsumerHandle {
        let mut hub = lock(&self.0);
        let state = &mut hub.consumers[consumer as usize];
        let generation = state.generation.wrapping_add(1);
        *state = ConsumerState { generation, attached: true, waker, ..Default::default() };
        ConsumerHandle { hub: Arc::clone(&self.0), consumer, generation }
    }
}

impl Drop for ConsumerHandle {
    fn drop(&mut self) {
        let mut hub = lock(&self.hub);
        let state = &mut hub.consumers[self.consumer as usize];
        if state.generation == self.generation {
            *state = ConsumerState { generation: state.generation, ..Default::default() };
            if self.consumer == Consumer::Bft {
                hub.handle.set_finalizers(&[], HashMap::new());
            }
        }
    }
}

impl ConsumerHandle {
    /// One exchange, as with an unshared transport, except that:
    /// - only this consumer's family of messages comes back;
    /// - `send_unreliable` goes on this consumer's live channel ([`Channel::Control`] for the
    ///   base protocol, [`Channel::BftLive`] for tenderlink);
    /// - a connection stays open while any consumer lists it as wanted, so leaving one out is
    ///   not enough to close it. Leaving out a connection this consumer was handed last time is
    ///   a kill, which is how both protocols drop a peer: it closes the connection for every
    ///   consumer, and our re-dials of that key back off (1 s doubling to 64 s), so a peer one
    ///   protocol keeps killing is not re-dialled at once by the other. The peer may still
    ///   dial us again at once: the backoff covers only our own dials.
    ///
    /// `None` if the network thread has stopped or this handle was replaced.
    pub fn service(&mut self, push: NetworkThreadPush) -> Option<NetworkThreadPull> {
        let asked = Instant::now();
        let mut hub = lock(&self.hub);
        let got = Instant::now();
        if hub.consumers[self.consumer as usize].generation != self.generation || hub.handle.is_finished() {
            return None;
        }
        let pull = hub.service(self.consumer, push);
        let times = &mut hub.lock_times[self.consumer as usize];
        times.wait_max = times.wait_max.max(got - asked);
        times.hold_max = times.hold_max.max(got.elapsed());
        Some(pull)
    }

    /// Replace what the transport knows of finalizers: the sessions that proved a finalizer's key,
    /// at most one for each key, and the addresses finalizers last proved theirs from.
    pub fn set_finalizers(
        &self,
        proved: &[(ConnectionKey, [u8; 64], PeerTier)],
        addresses: HashMap<ConnectionKey, PeerTier>,
    ) {
        let mut hub = lock(&self.hub);
        if hub.consumers[self.consumer as usize].generation == self.generation {
            hub.handle.set_finalizers(proved, addresses);
        }
    }

    /// Each consumer's longest lock wait and hold in `service` since the last call, indexed by
    /// [`Consumer`]; resets them.
    pub fn take_lock_times(&self) -> [LockTimes; Consumer::COUNT] {
        std::mem::take(&mut lock(&self.hub).lock_times)
    }

    pub fn limits(&self) -> TransportLimits {
        lock(&self.hub).handle.limits().clone()
    }

    pub fn is_connected(&self, peer: ConnectionKey) -> bool {
        lock(&self.hub).handle.is_connected(peer)
    }

    /// See [`NetworkThreadHandle::may_download`].
    pub fn may_download(&self) -> bool {
        lock(&self.hub).handle.may_download()
    }

    /// See [`NetworkThreadHandle::send_backlog_bytes`].
    pub fn send_backlog_bytes(&self, peer: ConnectionKey, channel: Channel) -> Option<u64> {
        lock(&self.hub).handle.send_backlog_bytes(peer, channel)
    }

    /// See [`NetworkThreadHandle::send_budget`].
    pub fn send_budget(&self, peer: ConnectionKey, channel: Channel) -> u64 {
        lock(&self.hub).handle.send_budget(peer, channel)
    }

    /// See [`NetworkThreadHandle::send_capacity`].
    pub fn send_capacity(&self, peer: ConnectionKey, channel: Channel) -> Option<SendCapacity> {
        let hub = lock(&self.hub);
        if hub.consumers[self.consumer as usize].generation != self.generation || hub.handle.is_finished() {
            return None;
        }
        hub.handle.send_capacity(peer, channel)
    }

    /// Observe all peers under one hub lock. Another consumer can enqueue after
    /// the lock is released; this is advisory admission, not reserved capacity.
    pub fn send_capacity_snapshot(&self, channel: Channel) -> SendCapacitySnapshot {
        let hub = lock(&self.hub);
        if hub.consumers[self.consumer as usize].generation != self.generation || hub.handle.is_finished() {
            return SendCapacitySnapshot::default();
        }
        hub.handle.send_capacity_snapshot(channel)
    }

    pub fn stats(&self) -> TransportStats {
        lock(&self.hub).handle.stats()
    }
}

impl Hub {
    fn service(&mut self, me: Consumer, push: NetworkThreadPush) -> NetworkThreadPull {
        self.service_with_clock(me, push, Instant::now)
    }

    // Share a clock for redial backoff and local attempt expiry. STP times its own handshakes.
    fn service_with_clock(
        &mut self,
        me: Consumer,
        push: NetworkThreadPush,
        clock: impl Fn() -> Instant,
    ) -> NetworkThreadPull {
        let now = clock();
        let NetworkThreadPush { mut initiate_connections, wanted_connections, send_unreliable, send_bulk, send_bft_live } = push;

        let wanted: HashSet<ConnectionKey> = wanted_connections.iter().map(|(a, _)| a.connection_key()).collect();
        // Only the session the consumer was handed: if the key has since reconnected, the
        // consumer has not seen the new session and cannot have meant to kill it.
        let () = ASSUME_WANTED_OMITS_ONLY_KILLS;
        let peers = &self.handle.peers;
        let killed: Vec<ConnectionKey> = self.consumers[me as usize]
            .offered
            .iter()
            .filter(|(key, hash)| !wanted.contains(key) && peers.get(key).is_some_and(|s| s.handshake_hash == **hash))
            .map(|(key, _)| *key)
            .collect();
        if !killed.is_empty() {
            // Bounded by the peers killed within the last two backoff maxima.
            self.redial.retain(|_, r| now < r.retry_at + REDIAL_BACKOFF_MAX);
        }
        for peer in killed {
            self.handle.close_now(peer);
            self.handle.stats.kills += 1;
            let redial = self.redial.entry(peer).or_insert(Redial { strikes: 0, retry_at: now });
            redial.strikes = redial.strikes.saturating_add(1);
            redial.retry_at = now + REDIAL_BACKOFF_MIN.saturating_mul(1 << (redial.strikes - 1).min(6)).min(REDIAL_BACKOFF_MAX);
        }
        self.consumers[me as usize].wanted = wanted_connections;

        if let Some(trace) = &self.handle.seed_trace {
            let caller = match me {
                Consumer::Base => network_trace::Caller::Base,
                Consumer::Bft => network_trace::Caller::Bft,
            };
            trace.requested(caller, &initiate_connections);
        }
        initiate_connections = self.retain_shared_intents(me, initiate_connections, now);
        let asked = initiate_connections.len();
        let redial = &self.redial;
        initiate_connections.retain(|a| redial.get(&a.connection_key()).is_none_or(|r| now >= r.retry_at));
        self.handle.stats.redials_skipped += (asked - initiate_connections.len()) as u64;
        if let Some(allowed) = &self.dial_only {
            let asked = initiate_connections.len();
            initiate_connections.retain(|a| allowed.contains(&a.connection_key()));
            self.handle.stats.dials_not_allowed += (asked - initiate_connections.len()) as u64;
        }

        let mut inner = NetworkThreadPush {
            initiate_connections,
            wanted_connections: self.consumers.iter().filter(|c| c.attached).flat_map(|c| c.wanted.iter().cloned()).collect(),
            send_bulk,
            send_bft_live,
            ..Default::default()
        };
        match me {
            Consumer::Base => inner.send_unreliable = send_unreliable,
            Consumer::Bft => inner.send_bft_live.extend(send_unreliable),
        }
        let (current_connections, received) = self.handle.service_sessions(
            inner, &self.consumers[me as usize].offered, clock(),
        );
        self.route(received);
        self.consume_shared_intents();

        let mine = &mut self.consumers[me as usize];
        mine.offered = current_connections.iter().map(|(a, hash)| (a.connection_key(), *hash)).collect();
        let inbox = if let Some(policy) = self.handle.admission_policy {
            let admission = mine.admission.get_or_insert_with(|| live_admission::FairInbox::new(policy));
            admission.take(&self.handle.peers, &mut mine.inbox, &mut self.handle.stats)
        } else {
            std::mem::take(&mut mine.inbox)
        };
        mine.inbox_bytes = 0;
        mine.inbox_by_peer.clear();
        for (peer, _, message) in &mine.inbox {
            mine.inbox_bytes += message.len();
            let counts = mine.inbox_by_peer.entry(*peer).or_default();
            counts.0 += 1;
            counts.1 += message.len();
        }
        if let Some(policy) = self.handle.admission_policy {
            mine.ingress_claims.get_or_insert_with(|| live_admission::IngressClaims::new(policy))
                .boundary(&self.handle.peers, &mine.inbox, &self.handle.limits);
        }
        NetworkThreadPull {
            received_unreliable_messages: self.handle.current_session_messages(&current_connections, inbox),
            current_connections,
        }
    }

    /// Drain STP's events now and route what arrived, for the dispatch thread: the wakers of the
    /// consumers that received messages, to call once the hub is unlocked.
    fn dispatch(&mut self) -> Vec<Waker> {
        let mut received = SessionMessages::new();
        self.handle.drain_events(&mut received, Instant::now());
        let got = self.route(received);
        self.consumers
            .iter()
            .zip(got)
            .filter(|(consumer, got)| *got && consumer.attached)
            .filter_map(|(consumer, _)| consumer.waker.clone())
            .collect()
    }

    /// Put each received message in its consumer's inbox, within the inbox bounds; which
    /// consumers received any.
    fn route(&mut self, received: SessionMessages) -> [bool; Consumer::COUNT] {
        let mut got = [false; Consumer::COUNT];
        let mut claims_pruned = [false; Consumer::COUNT];
        let mut indexes: [live_admission::InboxIndex<'_>; Consumer::COUNT] = Default::default();
        let limits = &self.handle.limits;
        let peers = &self.handle.peers;
        for (peer, session, message) in received {
            let Some(&first) = message.first() else { continue };
            let consumer = Consumer::of_message(first);
            let finalizer_status = self.handle.admission_policy.is_none() && consumer == Consumer::Bft
                && first == crate::engine::wire::STATUS_TAG
                && message.len() == crate::engine::wire::STATUS_BYTES
                && message.get(1) == Some(&crate::engine::wire::VERSION)
                && self.handle.peers.get(&peer).is_some_and(|state| {
                    state.handshake_hash == session && state.tier == PeerTier::CurrentRoster
                });
            let to = &mut self.consumers[consumer as usize];
            let index = &mut indexes[consumer as usize];
            if let Some(policy) = self.handle.admission_policy {
                if !claims_pruned[consumer as usize] {
                    to.ingress_claims.get_or_insert_with(|| live_admission::IngressClaims::new(policy))
                        .prune(peers, &to.inbox);
                    claims_pruned[consumer as usize] = true;
                }
                live_admission::reclaim_excess(peers, to, index, (peer, session, message.len()), policy, limits, &mut self.handle.stats);
            }
            let claim_allows = to.ingress_claims.as_ref().is_none_or(|claims| {
                claims.allows(peers, (peer, session, message.len()), to.inbox.len(), to.inbox_bytes, limits)
            });
            let (peer_messages, peer_bytes) = to.inbox_by_peer.get(&peer).copied().unwrap_or_default();
            // Give a proved current-roster finalizer one status slot when unauthenticated
            // traffic has filled the BFT inbox. Only replace a complete
            // lower-tier record; never borrow another finalizer's quota.
            if finalizer_status && to.attached && peer_messages == 0
                && message.len() <= limits.consumer_inbox_peer_bytes
                && (to.inbox.len() >= limits.consumer_inbox_messages
                    || to.inbox_bytes + message.len() > limits.consumer_inbox_bytes)
            {
                let victim = to.inbox.iter().rposition(|(old_peer, old_session, old_message)| {
                    let lower_tier = peers.get(old_peer).is_none_or(|state| {
                        state.handshake_hash != *old_session || state.tier == PeerTier::Other
                    });
                    lower_tier
                        && to.inbox_bytes - old_message.len() + message.len()
                            <= limits.consumer_inbox_bytes
                });
                if let Some(victim) = victim {
                    let (old_peer, _, old_message) = to.inbox.remove(victim).expect("found victim");
                    to.inbox_bytes -= old_message.len();
                    let remove_peer = {
                        let old = to.inbox_by_peer.get_mut(&old_peer).expect("counted victim");
                        old.0 -= 1;
                        old.1 -= old_message.len();
                        old.0 == 0
                    };
                    if remove_peer {
                        to.inbox_by_peer.remove(&old_peer);
                    }
                    self.handle.stats.inbox_dropped_messages += 1;
                    self.handle.stats.inbox_dropped_bytes += old_message.len() as u64;
                }
            }
            if !to.attached
                || !claim_allows
                || to.inbox.len() >= limits.consumer_inbox_messages
                || to.inbox_bytes + message.len() > limits.consumer_inbox_bytes
                || peer_messages >= limits.consumer_inbox_peer_messages
                || peer_bytes + message.len() > limits.consumer_inbox_peer_bytes
            {
                if to.attached {
                    if let Some(claims) = &mut to.ingress_claims {
                        claims.refused(peers, &to.inbox, index, (peer, session, message.len()), limits);
                    }
                }
                self.handle.stats.inbox_dropped_messages += 1;
                self.handle.stats.inbox_dropped_bytes += message.len() as u64;
                continue;
            }
            if let Some(claims) = &mut to.ingress_claims {
                claims.accepted(peers, peer, session);
            }
            index.pushed(peers, peer, session, message.len());
            to.inbox_bytes += message.len();
            to.inbox_by_peer.insert(peer, (peer_messages + 1, peer_bytes + message.len()));
            to.inbox.push_back((peer, session, message));
            got[Consumer::of_message(first) as usize] = true;
        }
        got
    }
}

impl NetworkThreadHandle {
    fn outbound_admitted_at(&self, address: &STPAddress, handshake: [u8; 64]) -> Option<Instant> {
        if address.key.len() != 32 { return None; }
        let peer = self.peers.get(&address.connection_key())?;
        if !peer.is_connected() || peer.inbound || peer.address != *address || peer.handshake_hash != handshake { return None; }
        self.accepted_outbound.get(&address.connection_key())
            .filter(|record| record.address == *address && record.epoch == Some(handshake))
            .map(|record| record.requested_at)
    }

    pub fn new(
        keypairs: Vec<IdentityKeyPair>,
        port: u16,
        max_pps: Option<u64>,
        send_buffer_params: (u32, u32, u32),
        limits: TransportLimits,
    ) -> Self {
        let (handle, pump) =
            Self::new_unstarted(keypairs, port, max_pps, send_buffer_params, limits);
        let mut handle = handle;
        handle.pump = PumpThread::start(pump, port);
        handle
    }

    /// The handle with its pump not yet running; tests drive the pump by hand.
    fn new_unstarted(
        keypairs: Vec<IdentityKeyPair>,
        port: u16,
        max_pps: Option<u64>,
        send_buffer_params: (u32, u32, u32),
        limits: TransportLimits,
    ) -> (Self, Pump) {
        Self::new_unstarted_on(keypairs, port, max_pps, send_buffer_params, limits, None)
    }

    fn new_unstarted_on(
        keypairs: Vec<IdentityKeyPair>,
        port: u16,
        max_pps: Option<u64>,
        send_buffer_params: (u32, u32, u32),
        mut limits: TransportLimits,
        bind_ip: Option<std::net::IpAddr>,
    ) -> (Self, Pump) {
        // STP binds one address only on Linux, and panics when asked to elsewhere.
        let bind_ip = bind_ip.filter(|_| cfg!(target_os = "linux"));
        // The core's per-peer queue capacity never drops below min(min, max) of these bounds.
        let core_floor = send_buffer_params.1.min(send_buffer_params.2) as u64;
        limits.peer_high_water_bytes = limits.peer_high_water_bytes.min(core_floor);
        let my_public_keys = keypairs.iter().map(|kp| kp.public.clone()).collect();
        let (pump, endpoint) = new_pump_with_options(
            keypairs,
            port,
            max_pps,
            send_buffer_params,
            limits.max_message_size,
            NetworkThreadOptions {
                application_protocols: vec![limits.application_id],
                rings: limits.rings.clone(),
                send_queue_count: Channel::ALL.len(),
                rate_limits: limits.rate_limits,
                bind_ip,
                ..Default::default()
            },
        );
        let handle = Self {
            #[cfg(feature = "seed-simulation")]
            simulated: None,
            seed_trace: None,
            endpoint,
            pump: PumpThread {
                cancel: Arc::new(AtomicBool::new(false)),
                join: None,
            },
            my_public_keys,
            upload: ByteLimiter::new(limits.max_upload_bytes_per_second),
            download: ByteLimiter::new(limits.max_download_bytes_per_second),
            limits,
            peers: HashMap::new(),
            connecting: HashMap::new(),
            started_dials: HashMap::new(),
            given_up_dials: HashMap::new(),
            accepted_outbound: HashMap::new(),
            configured: Default::default(),
            recovery: Default::default(),
            joint_policy: None,
            shared_leases: Default::default(),
            admission_policy: None,
            trial: None,
            joint_seed_demand: 0,
            finalizer_addresses: HashMap::new(),
            pending_connects: VecDeque::new(),
            stats: TransportStats::default(),
            flush_cursor: 0,
            #[cfg(feature = "bench")]
            protocol_request: None,
        };
        (handle, pump)
    }

    pub fn limits(&self) -> &TransportLimits {
        &self.limits
    }

    pub fn is_connected(&self, peer: ConnectionKey) -> bool {
        self.peers.get(&peer).is_some_and(PeerState::is_connected)
    }

    /// Whether arrivals are under [`TransportLimits::max_download_bytes_per_second`]: ask peers
    /// for blocks and other large data only while it is true.
    pub fn may_download(&mut self) -> bool {
        self.download.refill(Instant::now());
        self.download.may_go()
    }

    /// Bytes handed to us for `peer` on `channel` and not yet transmitted: our outbox plus
    /// STP's queue. `None` if `peer` is not connected.
    pub fn send_backlog_bytes(&self, peer: ConnectionKey, channel: Channel) -> Option<u64> {
        let state = self.peers.get(&peer).filter(|s| s.is_connected())?;
        let outbox = &state.outboxes[channel as usize];
        Some(
            (outbox.bytes as u64)
                .saturating_add(self.endpoint.queued_send_bytes(peer, channel.queue())),
        )
    }

    /// How many more bytes may be queued to `peer` on `channel` now without risking an
    /// outbox drop. Ask before building a large message; 0 means wait for the backlog.
    pub fn send_budget(&self, peer: ConnectionKey, channel: Channel) -> u64 {
        self.send_capacity(peer, channel).map_or(0, |capacity| capacity.available_bytes)
    }

    /// Observe byte headroom and local outbox slots without allocating a payload.
    /// A staged batch must debit both fields before constructing each message.
    /// Neither observation is a delivery acknowledgement or a reservation.
    pub fn send_capacity(&self, peer: ConnectionKey, channel: Channel) -> Option<SendCapacity> {
        let state = self.peers.get(&peer).filter(|s| s.is_connected())?;
        let outbox = &state.outboxes[channel as usize];
        let backlog_bytes = (outbox.bytes as u64)
            .saturating_add(self.endpoint.queued_send_bytes(peer, channel.queue()));
        let outbox_slots = self.limits.peer_outbox_messages.saturating_sub(outbox.messages.len());
        Some(SendCapacity {
            backlog_bytes,
            available_bytes: if outbox_slots == 0 { 0 } else {
                (self.limits.peer_outbox_bytes as u64).saturating_sub(backlog_bytes)
            },
            outbox_slots,
        })
    }

    /// Include all connected peers, not merely a consumer's authenticated subset.
    /// Native planned work can drain while observed; native memory/count bounds
    /// remain independent of this advisory payload-byte snapshot.
    pub fn send_capacity_snapshot(&self, channel: Channel) -> SendCapacitySnapshot {
        let mut snapshot = SendCapacitySnapshot::default();
        for peer in self.peers.keys().copied() {
            if let Some(capacity) = self.send_capacity(peer, channel) {
                snapshot.backlog_bytes = snapshot.backlog_bytes.saturating_add(capacity.backlog_bytes);
                snapshot.peers.push((peer, capacity));
            }
        }
        snapshot
    }

    pub fn stats(&self) -> TransportStats {
        let ring = self.endpoint.stats();
        TransportStats {
            ring_sent: ring.sent,
            ring_received: ring.received,
            ring_receive_dropped_full: ring.receive_dropped_full,
            ring_inbound_refused_full: ring.inbound_refused_full,
            ring_send_head_blocked: ring.send_head_blocked,
            ring_send_dropped_unknown: ring.send_dropped_unknown,
            ring_send_dropped_oversized: ring.send_dropped_oversized,
            ..self.stats
        }
    }

    /// Whether the network thread has stopped (socket closed or endpoint closed).
    pub fn is_finished(&self) -> bool {
        self.endpoint.is_finished()
    }

    pub fn service(&mut self, push: NetworkThreadPush) -> NetworkThreadPull {
        let (current_connections, received) = self.service_sessions(push, &HashMap::new(), Instant::now());
        NetworkThreadPull {
            received_unreliable_messages: self.current_session_messages(&current_connections, received),
            current_connections,
        }
    }

    /// Of `received`, the messages whose session is still their key's in `current`, untagged.
    /// The rest arrived on a session since replaced or closed, which the consumer no longer has
    /// (tenderlink would check an old session's ID hello against the new hash, and kill it).
    fn current_session_messages(
        &mut self,
        current: &[(STPAddress, [u8; 64])],
        received: SessionMessages,
    ) -> VecDeque<(ConnectionKey, Vec<u8>)> {
        let sessions: HashMap<ConnectionKey, [u8; 64]> = current.iter().map(|(a, hash)| (a.connection_key(), *hash)).collect();
        let mut stale = 0;
        let kept = received
            .into_iter()
            .filter_map(|(peer, session, message)| {
                if sessions.get(&peer) == Some(&session) {
                    Some((peer, message))
                } else {
                    stale += 1;
                    None
                }
            })
            .collect();
        self.stats.stale_session_messages += stale;
        kept
    }

    /// [`Self::service`], with each received message still tagged with its session. `sent_for`
    /// is the session the sender last saw for each key: a message is only queued if that is still
    /// the key's session. Draining events can replace a session just before the sends are
    /// queued, and a send made for the old one (tenderlink's ID hello is signed over its hash)
    /// would fail on the new one.
    fn service_sessions(
        &mut self,
        push: NetworkThreadPush,
        sent_for: &HashMap<ConnectionKey, [u8; 64]>,
        now: Instant,
    ) -> (Vec<(STPAddress, [u8; 64])>, SessionMessages) {
        let mut received = SessionMessages::new();

        self.drain_events(&mut received, now);
        self.close_unwanted(&push.wanted_connections, now);
        let lease_mode = self.confirmed_capacity();
        let queued: HashSet<_> = self.pending_connects.iter().map(STPAddress::connection_key).collect();
        let expired_unsent: Vec<_> = self.connecting.iter()
            .filter(|(key, started)| queued.contains(key) && now.saturating_duration_since(**started) >= self.limits.connect_timeout)
            .map(|(key, _)| *key).collect();
        for key in expired_unsent { self.shared_leases.terminal(key); }
        if lease_mode {
            self.give_up_lost_dials(now);
        }
        self.connecting.retain(|key, started| now.duration_since(*started) < self.limits.connect_timeout
            || (lease_mode && !queued.contains(key)));
        // Invariant: every queued connect is a live attempt and keys are unique, so the queue
        // never exceeds max_pending_connects even when attempts time out and are re-requested
        // while the control ring stays full.
        if let Some((key, started)) = self.trial {
            if self.connecting.get(&key) != Some(&started)
                && !self.peers.get(&key).is_some_and(|s| s.is_connected() && !s.inbound)
            {
                self.trial = None;
            }
        }
        let connecting = &self.connecting;
        self.pending_connects
            .retain(|a| connecting.contains_key(&a.connection_key()));
        let requests = self.configured.order(push.initiate_connections);
        for address in self.prepare_shared_requests(requests, now) {
            self.initiate(address, now);
        }
        self.flush_controls();
        self.note_started_dials(now);
        let sends = [
            (Channel::BftLive, push.send_bft_live),
            (Channel::Control, push.send_unreliable),
            (Channel::Bulk, push.send_bulk),
        ];
        for (channel, messages) in sends {
            for (peer, message) in messages {
                let replaced = sent_for
                    .get(&peer)
                    .is_some_and(|session| self.peers.get(&peer).is_some_and(|state| state.handshake_hash != *session));
                if replaced {
                    self.stats.stale_session_sends += 1;
                    continue;
                }
                self.enqueue(peer, channel, message);
            }
        }
        self.flush_outboxes();

        let current_connections = self
            .peers
            .values()
            .filter(|state| state.is_connected())
            .map(|state| (state.address.clone(), state.handshake_hash))
            .collect();
        (current_connections, received)
    }

    /// STP reports nothing about a dial it ignores, such as one to an endpoint that has an
    /// unfinished incoming handshake.
    fn give_up_lost_dials(&mut self, now: Instant) {
        self.given_up_dials
            .retain(|_, at| now.saturating_duration_since(*at) < LATE_TIMEOUT_WINDOW);
        let lost: Vec<_> = self
            .started_dials
            .iter()
            .filter(|(key, (requested, started))| {
                self.connecting.get(key) == Some(requested)
                    && now.saturating_duration_since(*requested) >= self.limits.connect_timeout
                    && now.saturating_duration_since(*started) >= STARTED_DIAL_TIMEOUT
            })
            .map(|(key, _)| *key)
            .collect();
        for key in lost {
            self.shared_leases.terminal(key);
            self.connecting.remove(&key);
            if self.accepted_outbound.get(&key).is_some_and(|record| record.epoch.is_none()) {
                self.accepted_outbound.remove(&key);
            }
            self.given_up_dials.insert(key, now);
            self.stats.connects_failed += 1;
        }
    }

    fn note_started_dials(&mut self, now: Instant) {
        let queued: HashSet<_> = self.pending_connects.iter().map(STPAddress::connection_key).collect();
        self.started_dials = self
            .connecting
            .iter()
            .filter(|(key, _)| !queued.contains(key))
            .map(|(key, requested)| {
                let started = self
                    .started_dials
                    .get(key)
                    .filter(|(dial, _)| dial == requested)
                    .map_or(now, |(_, started)| *started);
                (*key, (*requested, started))
            })
            .collect();
    }

    /// Whether the event is STP's late report on a dial that we gave up and counted as failed. It
    /// says nothing about a later dial to the same peer.
    fn is_late_timeout(&mut self, event: &Event, now: Instant) -> bool {
        use shielded_transport_pigeon::pump::ConnectFailure;

        let Event::ConnectFailed { address, reason: ConnectFailure::TimedOut } = event else {
            return false;
        };
        let peer = address.connection_key();
        !self.peers.get(&peer).is_some_and(|p| p.reconnecting)
            && self
                .given_up_dials
                .remove(&peer)
                .is_some_and(|at| now.saturating_duration_since(at) < LATE_TIMEOUT_WINDOW)
    }

    fn drain_events(&mut self, received: &mut SessionMessages, now: Instant) {
        // Bounded: about one ring's worth plus what lands while we drain. The pump keeps
        // running on its own thread regardless of how often this is called.
        let max_events = self.limits.rings.receive.saturating_mul(2).max(64);
        for _ in 0..max_events {
            let Some(event) = self.endpoint.try_recv() else {
                break;
            };
            self.handle_event(event, received, now);
        }
    }

    fn handle_event(
        &mut self,
        event: Event,
        received: &mut SessionMessages,
        now: Instant,
    ) {
        use shielded_transport_pigeon::pump::DisconnectReason;

        if self.is_late_timeout(&event, now) {
            return;
        }
        if self.confirmed_capacity() {
            match &event {
                Event::Disconnected { peer, reason: DisconnectReason::Local } if !self.shared_leases.is_retiring(peer) => return,
                Event::Disconnected { peer, reason } if !matches!(reason, DisconnectReason::NetworkChanged | DisconnectReason::Replaced) => self.shared_leases.terminal(*peer),
                Event::ConnectFailed { address, .. } if self.connecting.contains_key(&address.connection_key())
                    || self.peers.get(&address.connection_key()).is_some_and(|p| p.reconnecting)
                    || self.shared_leases.is_retiring(&address.connection_key()) => self.shared_leases.terminal(address.connection_key()),
                _ => {}
            }
        }
        match &event {
            Event::Connected { peer, address, handshake_hash, .. } => {
                let invalid = self.accepted_outbound.get(peer).is_some_and(|record|
                    record.address != *address || record.epoch.is_some_and(|epoch|epoch != *handshake_hash)
                    || self.peers.get(peer).is_some_and(|old| old.reconnecting || old.handshake_hash != *handshake_hash));
                if invalid {
                    self.accepted_outbound.remove(peer);
                } else if let Some(record) = self.accepted_outbound.get_mut(peer) {
                    if record.epoch.is_none() {
                        if self.peers.contains_key(peer) { self.accepted_outbound.remove(peer); }
                        else { record.epoch = Some(*handshake_hash); }
                    }
                }
            }
            Event::Disconnected {peer, ..} => { self.accepted_outbound.remove(peer); }
            Event::ConnectFailed {address, ..} => {
                let key = address.connection_key();
                // A late failure cannot erase provenance of a fresh established epoch.
                if self.accepted_outbound.get(&key).is_some_and(|record|record.epoch.is_none())
                    || self.peers.get(&key).is_some_and(|peer|peer.reconnecting) {
                    self.accepted_outbound.remove(&key);
                }
            }
            _ => {}
        }
        if let Some((key, _)) = self.trial {
            let retired = match &event {
                Event::Disconnected { peer, .. } => *peer == key,
                Event::ConnectFailed { address, .. } => address.connection_key() == key && self.connecting.contains_key(&key),
                Event::Connected { peer, handshake_hash, .. } if *peer == key =>
                    self.peers.get(peer).is_some_and(|p| p.handshake_hash != *handshake_hash),
                _ => false,
            };
            if retired { self.trial = None; }
        }
        if let Event::Disconnected { peer, .. } = &event {
            if self.configured.contains(peer) && self.is_connected(*peer) {
                self.recovery.lost_at = Some(now);
            }
        }
        match event {
            Event::Connected { peer, address, handshake_hash, .. } => {
                // A peer we did not dial opened it. Retained reconnects keep their original
                // admission and inbound slot, even though STP now initiates the handshake.
                let lease_retiring = self.shared_leases.is_retiring(&peer);
                let inbound = self.connecting.remove(&peer).is_none() && !lease_retiring;
                self.pending_connects.retain(|a| a.connection_key() != peer);
                if !self.peers.contains_key(&peer) && !self.make_room(peer, inbound, now) {
                    self.stats.inbound_refused += u64::from(inbound);
                    self.peers.insert(peer, PeerState {
                        address,
                        handshake_hash,
                        connected_at: now,
                        admitted_at: now,
                        outboxes: Default::default(),
                        closing: true,
                        inbound,
                        tier: PeerTier::Other,
                        reconnecting: false,
                    });
                    return;
                }
                let state = self.peers.entry(peer).or_insert_with(|| PeerState {
                    address: address.clone(),
                    handshake_hash,
                    connected_at: now,
                    admitted_at: now,
                    outboxes: Default::default(),
                    closing: false,
                    inbound,
                    tier: PeerTier::Other,
                    reconnecting: false,
                });
                if state.handshake_hash != handshake_hash || state.reconnecting {
                    // A new session never inherits old sends or cancels a pending local close.
                    state.address = address;
                    state.handshake_hash = handshake_hash;
                    state.connected_at = now;
                    state.tier = PeerTier::Other;
                    state.outboxes.iter_mut().for_each(Outbox::clear);
                    state.reconnecting = false;
                }
                state.closing |= lease_retiring;
                if state.is_connected() && self.configured.contains(&peer) {
                    if self.joint_policy.is_none() {
                        self.recovery.connected();
                    }
                }
            }
            Event::ConnectFailed { address, .. } => {
                let peer = address.connection_key();
                self.connecting.remove(&peer);
                self.pending_connects.retain(|a| a.connection_key() != peer);
                // Release a failed automatic reconnect immediately. A late failure must not
                // remove a fresh session that has already reported Connected for this key.
                if self.peers.get(&peer).is_some_and(|s| s.reconnecting) {
                    self.peers.remove(&peer);
                }
                if let Some(trace) = &self.seed_trace {
                    trace.failed(&address);
                }
                self.stats.connects_failed += 1;
            }
            Event::Disconnected { peer, reason: DisconnectReason::NetworkChanged | DisconnectReason::Replaced } => {
                if let Some(state) = self.peers.get_mut(&peer) {
                    state.reconnecting = true;
                    state.outboxes.iter_mut().for_each(Outbox::clear);
                }
            }
            Event::Disconnected { peer, .. } => {
                self.peers.remove(&peer);
            }
            Event::Message { peer, data } => {
                self.download.refill(now);
                self.download.charge(data.len());
                if let Some(state) = self.peers.get(&peer).filter(|state| state.is_connected()) {
                    received.push_back((peer, state.handshake_hash, data));
                }
                return; // Messages never change session visibility.
            }
        }
        if let Some(trace) = &self.seed_trace {
            trace.session(&self.peers, |s| s.is_connected().then_some(&s.address));
        }
    }

    fn connectivity(&self) -> Connectivity {
        let mut inbound = HashSet::new();
        let mut outbound = HashSet::new();
        let mut result = Connectivity {
            configured: self.configured.len(),
            pending_seeds: self.connecting.keys().filter(|k| self.configured.contains(k)).count(),
            pending: self.connecting.len(),
            queued: self.pending_connects.len(),
            withdrawn: self.stats.seed_queue_recalls + self.stats.borrowed_queue_recalls,
            recalled: self.stats.seed_live_recalls + self.stats.borrowed_live_recalls,
            ..Default::default()
        };
        for (key, session) in &self.peers {
            if session.closing { continue; }
            result.inbound_occupied += usize::from(session.inbound);
            result.outbound_occupied += usize::from(!session.inbound);
            if session.reconnecting {
                result.reconnecting += 1;
                continue;
            }
            result.visible_seeds += usize::from(self.configured.contains(key));
            if let Some(group) = address_group(key.ip) {
                if session.inbound { inbound.insert(group); } else { outbound.insert(group); }
            }
        }
        result.inbound_groups = inbound.len();
        result.outbound_groups = outbound.len();
        result
    }

    fn set_finalizers(
        &mut self,
        proved: &[(ConnectionKey, [u8; 64], PeerTier)],
        addresses: HashMap<ConnectionKey, PeerTier>,
    ) {
        // Consumers cannot see a reconnecting session, so its absence from `proved` says nothing.
        for state in self.peers.values_mut().filter(|s| !s.reconnecting) {
            state.tier = PeerTier::Other;
        }
        for (peer, session, tier) in proved {
            if let Some(state) = self.peers.get_mut(peer).filter(|s| s.handshake_hash == *session) {
                state.tier = state.tier.max(*tier);
            }
        }
        self.finalizer_addresses = addresses;
    }

    /// The sessions in one direction that keep their slots whoever else wants them: the operator's
    /// peers, and finalizers up to their share, the current roster before the next and the
    /// longest connected first.
    fn protected(&self, inbound: bool) -> HashSet<ConnectionKey> {
        self.ranked_finalizers(inbound, false).into_iter()
            .chain(self.peers.iter().filter(|(_, s)| s.inbound == inbound && !s.closing)
                .map(|(key, _)| *key).filter(|key| self.configured.contains(key))).collect()
    }

    // Same finalizer ranking for lease recall; include held, unsent closing
    // owners so a role change cannot exclude the victim from its own recheck.
    fn ranked_finalizers(&self, inbound: bool, include_closing: bool) -> HashSet<ConnectionKey> {
        let slots = if inbound { self.limits.max_inbound_connections } else { self.limits.max_outbound_connections };
        let live = || self.peers.iter().filter(|(_, s)| s.inbound == inbound && (include_closing || !s.closing));
        let mut finalizers: Vec<_> = live()
            .filter(|(_, s)| s.tier > PeerTier::Other)
            .map(|(key, s)| (std::cmp::Reverse(s.tier), s.admitted_at, *key))
            .collect();
        finalizers.sort_unstable();
        finalizers.truncate(finalizer_share(slots));
        finalizers
            .into_iter()
            .map(|(_, _, key)| key)
            .collect()
    }

    /// Whether `peer`'s fresh session may stay, closing another session if one has to go for it.
    ///
    /// The one to go is the newest in the address group with the most sessions, `peer` counted, as
    /// in Bitcoin's inbound eviction: an attacker displaces its own connections before those of
    /// peers that were here first, and gets further only with more address groups. If every session
    /// in that group is within the grace, `peer` is refused: taking one from a smaller group instead
    /// would let a fast enough flood displace everyone. The operator's peers and known finalizers
    /// are too few to flood us, so they do take one from the next group, or a flood would keep
    /// them out.
    fn make_room(&mut self, peer: ConnectionKey, inbound: bool, now: Instant) -> bool {
        let slots = if inbound { self.limits.max_inbound_connections } else { self.limits.max_outbound_connections };
        let configured = self.configured.contains(&peer);
        let tier = self.finalizer_addresses.get(&peer).copied().unwrap_or_default();
        let known = configured || tier > PeerTier::Other;
        let protected = self.protected(inbound);

        let mut held = 0;
        let mut group_sizes: HashMap<u128, usize> = address_group(peer.ip).map(|group| (group, 1)).into_iter().collect();
        for (key, _) in self.peers.iter().filter(|(_, s)| s.inbound == inbound && !s.closing) {
            held += 1;
            if let Some(group) = address_group(key.ip).filter(|_| !protected.contains(key)) {
                *group_sizes.entry(group).or_default() += 1;
            }
        }
        // `initiate` keeps our own dials within the group share.
        let full_group = address_group(peer.ip)
            .filter(|group| inbound && !known && group_sizes[group] > group_share(slots));
        if full_group.is_none() && held < slots {
            return true;
        }

        let candidates: Vec<_> = self
            .peers
            .iter()
            .filter(|(key, s)| {
                s.inbound == inbound
                    && !s.closing
                    && !protected.contains(key)
                    && full_group.is_none_or(|group| address_group(key.ip) == Some(group))
                    // An inbound peer has yet to prove what it is. One we dialled is worth what
                    // we know of its address.
                    && (inbound || configured || s.tier < tier)
            })
            .map(|(key, s)| {
                let group_size = address_group(key.ip).map_or(1, |group| group_sizes[&group]);
                ((s.tier, std::cmp::Reverse(group_size)), *key, s)
            })
            .collect();
        // A finalizer's new session starts unproved, so it gets the grace again.
        let may_go = |key: &ConnectionKey, s: &PeerState| {
            let since = if self.finalizer_addresses.contains_key(key) { s.connected_at } else { s.admitted_at };
            s.is_connected() && now.saturating_duration_since(since) >= EVICTION_GRACE
        };
        let first_to_go = candidates.iter().filter(|(_, key, s)| !known || may_go(key, s)).map(|(rank, ..)| *rank).min();
        let victim = candidates
            .iter()
            .filter(|(rank, key, s)| Some(*rank) == first_to_go && may_go(key, s))
            .max_by_key(|(_, key, s)| (s.admitted_at, *key))
            .map(|(_, key, _)| *key);
        let Some(victim) = victim else { return false };
        tracing::debug!(name: "network.evicted", peer = ?victim, for_peer = ?peer, inbound);
        self.close_now(victim);
        self.stats.evicted += 1;
        true
    }

    fn close_unwanted(&mut self, wanted: &[(STPAddress, [u8; 64])], now: Instant) {
        let wanted: HashSet<ConnectionKey> =
            wanted.iter().map(|(a, _)| a.connection_key()).collect();
        let grace = self.limits.unwanted_grace;
        for (peer, state) in self.peers.iter_mut() {
            // STP owns the reconnect's total deadline and reports its terminal outcome.
            // Hidden peers are not unwanted merely because consumers cannot list them.
            if !state.closing && !state.reconnecting
                && !wanted.contains(peer) && now.duration_since(state.connected_at) >= grace
            {
                if self.configured.contains(peer) {
                    self.recovery.lost_at = Some(now);
                }
                // Idempotent intent: flagged once, delivered by flush_controls when the
                // control ring has room. What was still queued for it is abandoned.
                state.closing = true;
                state.outboxes.iter_mut().for_each(Outbox::clear);
            }
        }
        if let Some(trace) = &self.seed_trace {
            trace.session(&self.peers, |s| s.is_connected().then_some(&s.address));
        }
    }

    /// Close `peer` now, whatever the wanted list says. Idempotent, like `close_unwanted`.
    fn close_now(&mut self, peer: ConnectionKey) {
        self.close_at(peer, Instant::now());
    }

    fn close_at(&mut self, peer: ConnectionKey, now: Instant) {
        if let Some(state) = self.peers.get_mut(&peer) {
            if state.is_connected() && self.configured.contains(&peer) {
                self.recovery.lost_at = Some(now);
            }
            state.closing = true;
            state.outboxes.iter_mut().for_each(Outbox::clear);
        }
        if let Some(trace) = &self.seed_trace {
            trace.session(&self.peers, |s| s.is_connected().then_some(&s.address));
        }
    }

    fn initiate(&mut self, address: STPAddress, now: Instant) {
        if self.my_public_keys.iter().any(|k| *k == address.key) || address.key.len() < 2 {
            return;
        }
        let peer = address.connection_key();
        // Coalesce locally while STP owns an automatic reconnect. Queuing a duplicate
        // Connect could cross its timeout event and accidentally start an unrequested retry.
        // Connected and closing peers likewise need no new command.
        if self.peers.contains_key(&peer) || self.connecting.contains_key(&peer) || self.shared_leases.is_retiring(&peer) {
            return;
        }
        if let Some(policy) = self.joint_policy {
            let granted = self.joint_plan(policy).is_ok_and(|plan| self.joint_grant(plan, peer, now));
            if !granted {
                self.stats.connects_skipped += 1;
                return;
            }
        } else {
            let holdback = self.seed_holdback(peer, now);
            if self.connecting.len() >= self.limits.max_pending_connects.saturating_sub(holdback) {
                self.stats.connects_skipped += 1;
                return;
            }
            // Dials to finalizers may go past the total: `make_room` settles it once one connects,
            // so an address that no longer answers costs no other peer its slot.
            let slots = self.limits.max_outbound_connections;
            let to_finalizer = self.finalizer_addresses.contains_key(&peer);
            let live = || self.peers.iter().filter(|(_, s)| !s.inbound && !s.closing);
            let (held, allowed) = if to_finalizer {
                (live().filter(|(_, s)| s.tier > PeerTier::Other).count(), finalizer_share(slots))
            } else {
                (live().count() + self.shared_leases.release_counts().len(), slots.saturating_sub(holdback))
            };
            let pending = self.connecting.keys().filter(|key| self.finalizer_addresses.contains_key(key) == to_finalizer);
            if held.saturating_add(pending.count()) >= allowed {
                self.stats.connects_skipped += 1;
                return;
            }
        }
        let slots = self.limits.max_outbound_connections;
        let to_finalizer = self.finalizer_addresses.contains_key(&peer);
        let live = || self.peers.iter().filter(|(_, s)| !s.inbound && !s.closing);
        if let Some(group) = address_group(peer.ip).filter(|_| !to_finalizer && !self.configured.contains(&peer)) {
            let protected = self.protected(false);
            let in_group = live()
                .map(|(key, _)| key)
                .chain(self.connecting.keys().filter(|key| !self.finalizer_addresses.contains_key(key)))
                .filter(|key| address_group(key.ip) == Some(group) && !protected.contains(key) && !self.configured.contains(key))
                .count();
            if in_group >= group_share(slots) {
                self.stats.connects_skipped += 1;
                self.stats.dials_past_group_share += 1;
                return;
            }
        }
        let shared_excess = self.shared_leases.policy.is_some() && self.joint_policy
            .and_then(|p| self.joint_plan(p).ok()).is_some_and(|plan| self.shared_leases.excess(self, plan, peer));
        self.connecting.insert(peer, now);
        // One turn per reservation, even if the control ring is full.
        // Coalesced or refused requests above never move the cursor.
        self.configured.granted(&peer);
        if self.configured.contains(&peer) {
            self.recovery.granted();
        }
        if self.shared_leases.policy.is_some() { self.shared_leases.admitted(&address, shared_excess); }
        self.pending_connects.push_back(address);
        if let Some(trace) = &self.seed_trace {
            trace.queued(self.pending_connects.back().unwrap());
        }
    }

    fn flush_controls(&mut self) {
        self.capture_shared_closing();
        // Disconnects first, so a teardown always precedes a later connect to the same key.
        let closing: Vec<ConnectionKey> = self
            .peers
            .iter()
            .filter(|(_, s)| s.closing)
            .map(|(k, _)| *k)
            .collect();
        for peer in closing {
            // Native Disconnect of an unfinished reconnect can be silent. Leave
            // accepted work alone until Connected/ConnectFailed establishes its
            // terminal boundary, then issue a close for an established session.
            if self.confirmed_capacity() && self.peers.get(&peer).is_some_and(|p| p.reconnecting) { continue; }
            if self.shared_leases.control_was_sent(&peer) { continue; }
            // Cancel local request state too. STP cancellation before Connected is silent,
            // so no failure event will clear it for us.
            self.connecting.remove(&peer);
            self.pending_connects.retain(|a| a.connection_key() != peer);
            if !self.endpoint.try_disconnect(peer) {
                return; // ring full: the flags stay set, retried next service
            }
            self.shared_leases.control_sent(peer);
            self.peers.remove(&peer);
        }
        while let Some(address) = self.pending_connects.front() {
            // The simulated endpoint controls only the public command boundary.
            #[cfg(feature = "seed-simulation")]
            let accepted = match &mut self.simulated {
                Some(control) => control.try_connect(address),
                None => self.endpoint.try_connect(address.clone()),
            };
            #[cfg(not(feature = "seed-simulation"))]
            let accepted = self.endpoint.try_connect(address.clone());
            if !accepted {
                return; // ring full: retry from here next service, order preserved
            }
            // Bound optional provenance independently of legacy local expiry.
            // Never overwrite an older accepted attempt still lacking a terminal
            // event. Missing bookkeeping fails closed in the public lookup.
            let key = address.connection_key();
            let cap = self.limits.max_pending_connects.saturating_add(self.limits.max_outbound_connections);
            if self.accepted_outbound.len() < cap {
                if let Some(requested_at) = self.connecting.get(&key).copied() {
                    self.accepted_outbound.entry(key).or_insert_with(|| OutboundAdmission {
                        address: address.clone(), requested_at, epoch: None,
                    });
                }
            }
            if let Some(trace) = &self.seed_trace {
                trace.handed_off(address);
            }
            self.pending_connects.pop_front();
        }
    }

    fn enqueue(&mut self, peer: ConnectionKey, channel: Channel, message: Vec<u8>) {
        let len = message.len();
        if len == 0 || len > self.limits.max_message_size {
            self.stats.oversized_dropped += 1;
            return;
        }
        let Some(state) = self.peers.get_mut(&peer).filter(|s| s.is_connected()) else {
            self.stats.send_to_unknown_peer_dropped += 1;
            return;
        };
        let outbox = &mut state.outboxes[channel as usize];
        if outbox.messages.len() >= self.limits.peer_outbox_messages
            || outbox.bytes + len > self.limits.peer_outbox_bytes
        {
            self.stats.outbox_dropped_messages += 1;
            self.stats.outbox_dropped_bytes += len as u64;
            return;
        }
        outbox.bytes += len;
        outbox.messages.push_back(message);
    }

    fn flush_outboxes(&mut self) {
        self.upload.refill(Instant::now());
        let mut keys: Vec<ConnectionKey> = self
            .peers
            .iter()
            .filter(|(_, s)| s.is_connected() && s.outboxes.iter().any(|o| !o.messages.is_empty()))
            .map(|(k, _)| *k)
            .collect();
        if keys.is_empty() {
            return;
        }
        keys.sort_unstable();
        // Rotate the start so no peer always gets first claim on the send ring.
        self.flush_cursor = self.flush_cursor.wrapping_add(1);
        let rotate = self.flush_cursor % keys.len();
        keys.rotate_left(rotate);

        // Control outboxes first, then bulk; within a channel round-robin, one message per
        // peer per round, until nothing more can move.
        for channel in Channel::ALL {
            loop {
                let mut progressed = false;
                for peer in &keys {
                    let Some(state) = self.peers.get_mut(peer) else {
                        continue;
                    };
                    let outbox = &mut state.outboxes[channel as usize];
                    let Some(front) = outbox.messages.front_mut() else {
                        continue;
                    };
                    if channel == Channel::Bulk && !self.upload.may_go() {
                        break;
                    }
                    let len = front.len();
                    // The send ring is one FIFO for every peer and queue: a message STP cannot
                    // take yet would sit at its head and stall all the others. STP's queue
                    // takes a message when it is empty, or when the message fits its capacity,
                    // which never drops below min(send_buffer_params.1, .2); `queued_send_bytes`
                    // counts at least the queue's fill plus what is still in the ring. With the
                    // high water clamped to that floor, this admission never blocks the head.
                    let queued = self.endpoint.queued_send_bytes(*peer, channel.queue());
                    if queued != 0
                        && queued
                            .checked_add(len as u64)
                            .is_none_or(|q| q > self.limits.peer_high_water_bytes)
                    {
                        continue;
                    }
                    if !self
                        .endpoint
                        .try_send(*peer, channel.queue(), Dscp::BestEffort, front)
                    {
                        return; // send ring full; the buffer was left in place
                    }
                    outbox.messages.pop_front();
                    outbox.bytes -= len;
                    if channel == Channel::Bulk {
                        self.upload.charge(len);
                    } else {
                        self.upload.charge_floored(len);
                    }
                    progressed = true;
                }
                if !progressed {
                    break;
                }
            }
        }
    }
}

#[cfg(feature = "seed-simulation")]
pub mod simulation;

#[cfg(test)]
mod trace_contract;

#[cfg(test)]
mod capacity_dispatch_tests;

#[cfg(test)]
mod eclipse_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use shielded_transport_pigeon::stp::{
        CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b, new_keypair_from_connect_magic1,
    };
    use std::net::Ipv6Addr;

    // Most transports here listen on every address of both families, so the port has to be free
    // on all of them. It comes from below the range the system assigns from: a port the system
    // had assigned and taken back goes at once to another test's socket, which binds port 0.
    pub(super) fn free_port() -> u16 {
        static NEXT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
        loop {
            let step = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let port = 20000 + (std::process::id() as u16).wrapping_mul(61).wrapping_add(step) % 12000;
            // Each socket closes before the next opens: Linux's wildcard takes both families.
            let v6 = std::net::UdpSocket::bind((Ipv6Addr::UNSPECIFIED, port)).is_ok();
            if v6 && std::net::UdpSocket::bind((std::net::Ipv4Addr::UNSPECIFIED, port)).is_ok() {
                return port;
            }
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn explicit_loopback_bind_is_not_a_wildcard_listener() {
        let key = new_keypair_from_connect_magic1(
            CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
        ).unwrap();
        let port = free_port();
        let transport = SharedTransport::with_bind_ip(
            vec![key], port, None, (1_000_000, 512 * 1024, 32 << 20),
            TransportLimits::default(), std::net::IpAddr::V6(Ipv6Addr::LOCALHOST),
        );
        // The default dual-stack wildcard listener would claim this port too.
        let ipv4 = std::net::UdpSocket::bind((std::net::Ipv4Addr::LOCALHOST, port)).unwrap();
        let sockets = std::fs::read_to_string("/proc/net/udp6").unwrap();
        let local = format!("00000000000000000000000001000000:{port:04X}");
        assert!(sockets.lines().any(|line| line.split_whitespace().nth(1) == Some(&local)));
        drop(ipv4);
        drop(transport);
    }

    fn node(limits: TransportLimits) -> (NetworkThreadHandle, STPAddress) {
        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
            .unwrap();
        let port = free_port();
        let address = STPAddress::from(Ipv6Addr::LOCALHOST, port, &key);
        let handle = NetworkThreadHandle::new(
            vec![key],
            port,
            None,
            (1_000_000, 512 * 1024, 32 << 20),
            limits,
        );
        (handle, address)
    }

    #[test]
    fn inbound_and_outbound_slots_are_independent() {
        let keypair = || {
            new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
                .unwrap()
        };
        let outbound = STPAddress::from(Ipv6Addr::LOCALHOST, free_port(), &keypair());
        let inbound = STPAddress::from(Ipv6Addr::LOCALHOST, free_port(), &keypair());
        let extra = STPAddress::from(Ipv6Addr::LOCALHOST, free_port(), &keypair());
        let outbound_key = outbound.connection_key();
        let inbound_key = inbound.connection_key();
        let (mut handle, _pump) = NetworkThreadHandle::new_unstarted(
            vec![keypair()],
            free_port(),
            None,
            (1_000_000, 512 * 1024, 32 << 20),
            TransportLimits { max_inbound_connections: 1, max_outbound_connections: 1, ..Default::default() },
        );
        let now = Instant::now();
        let connected = |address: STPAddress| Event::Connected {
            peer: address.connection_key(),
            address,
            handshake_hash: [1; 64],
            magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
        };
        let mut received = VecDeque::new();

        handle.initiate(outbound.clone(), now);
        handle.initiate(extra.clone(), now);
        assert!(handle.connecting.contains_key(&outbound_key));
        assert!(!handle.connecting.contains_key(&extra.connection_key()));
        handle.handle_event(connected(inbound), &mut received, now);
        assert!(handle.is_connected(inbound_key));
        handle.handle_event(connected(outbound), &mut received, now);
        assert!(handle.is_connected(outbound_key));
        assert!(handle.connecting.is_empty());
        handle.initiate(extra.clone(), now);
        assert!(handle.connecting.is_empty());

        handle.handle_event(connected(extra.clone()), &mut received, now);
        assert!(!handle.is_connected(extra.connection_key()));
        handle.close_now(outbound_key);
        handle.flush_controls();
        handle.initiate(extra.clone(), now);
        assert!(handle.connecting.contains_key(&extra.connection_key()));
        assert!(handle.is_connected(inbound_key));
    }

    fn reconnecting_node() -> (NetworkThreadHandle, Pump, STPAddress) {
        use shielded_transport_pigeon::pump::DisconnectReason;

        let local = new_keypair_from_connect_magic1(
            CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
        ).unwrap();
        let remote = new_keypair_from_connect_magic1(
            CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
        ).unwrap();
        let address = STPAddress::from(Ipv6Addr::LOCALHOST, free_port(), &remote);
        let peer = address.connection_key();
        let (mut handle, pump) = NetworkThreadHandle::new_unstarted(
            vec![local], free_port(), None, (1_000_000, 512 * 1024, 32 << 20),
            TransportLimits { max_inbound_connections: 1, ..Default::default() },
        );
        let now = Instant::now();
        let mut received = VecDeque::new();
        handle.handle_event(Event::Connected {
            peer, address: address.clone(), handshake_hash: [1; 64], magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
        }, &mut received, now);
        handle.handle_event(Event::Disconnected {
            peer, reason: DisconnectReason::NetworkChanged,
        }, &mut received, now);
        assert!(!handle.is_connected(peer));
        (handle, pump, address)
    }

    #[test]
    fn send_capacity_snapshot_counts_all_connected_peers_and_local_slots() {
        use shielded_transport_pigeon::pump::DisconnectReason;

        let (mut a, _pump, address) = reconnecting_node();
        let peer = address.connection_key();
        assert_eq!(a.send_capacity(peer, Channel::Bulk), None);
        assert!(a.send_capacity_snapshot(Channel::Bulk).peers.is_empty());
        a.limits.peer_outbox_bytes = 16;
        a.limits.peer_outbox_messages = 2;
        a.limits.max_inbound_connections = 2;
        a.handle_event(Event::Connected {
            peer, address, handshake_hash: [2; 64], magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
        }, &mut VecDeque::new(), Instant::now());
        let other_key = new_keypair_from_connect_magic1(
            CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
        ).unwrap();
        let other_address = STPAddress::from(Ipv6Addr::LOCALHOST, free_port(), &other_key);
        let other = other_address.connection_key();
        a.handle_event(Event::Connected {
            peer: other, address: other_address, handshake_hash: [3; 64], magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
        }, &mut VecDeque::new(), Instant::now());
        // No consumer or BFT authentication filter: a base-only peer counts too.
        a.enqueue(peer, Channel::Bulk, vec![1; 6]);
        a.enqueue(peer, Channel::Bulk, vec![2; 4]);
        a.enqueue(other, Channel::Bulk, vec![3; 3]);
        a.enqueue(peer, Channel::BftLive, vec![4; 2]);
        assert_eq!(a.send_capacity(peer, Channel::Bulk), Some(SendCapacity {
            backlog_bytes: 10, available_bytes: 0, outbox_slots: 0,
        }));
        assert_eq!(a.send_budget(peer, Channel::Bulk), 0);
        assert_eq!(a.send_capacity(other, Channel::Bulk), Some(SendCapacity {
            backlog_bytes: 3, available_bytes: 13, outbox_slots: 1,
        }));
        let snapshot = a.send_capacity_snapshot(Channel::Bulk);
        assert_eq!(snapshot.peers.len(), 2);
        assert_eq!(snapshot.backlog_bytes, 13);
        assert_eq!(a.send_capacity_snapshot(Channel::BftLive).backlog_bytes, 2);
        // Repeated observations do not reserve slots or mutate queues.
        assert_eq!(a.send_capacity_snapshot(Channel::Bulk).backlog_bytes, 13);
        a.handle_event(Event::Disconnected {
            peer, reason: DisconnectReason::NetworkChanged,
        }, &mut VecDeque::new(), Instant::now());
        assert_eq!(a.send_capacity(peer, Channel::Bulk), None);
        let snapshot = a.send_capacity_snapshot(Channel::Bulk);
        assert_eq!(snapshot.peers.len(), 1);
        assert_eq!(snapshot.backlog_bytes, 3);
    }

    #[test]
    fn reconnecting_peer_coalesces_requests_without_losing_inbound_admission() {
        let (mut a, _pump, address) = reconnecting_node();
        let peer = address.connection_key();
        let now = Instant::now();
        for _ in 0..100 {
            let pull = a.service(NetworkThreadPush {
                initiate_connections: vec![address.clone()],
                ..Default::default()
            });
            assert!(pull.current_connections.is_empty());
            assert!(a.connecting.is_empty() && a.pending_connects.is_empty());
        }
        assert!(a.peers[&peer].inbound);
        // All control slots are still available: not even one duplicate native Connect
        // can cross an automatic timeout boundary and resurrect an unrequested attempt.
        for _ in 0..a.limits.rings.control {
            assert!(a.endpoint.try_disconnect(peer));
        }
        assert!(!a.endpoint.try_disconnect(peer));

        a.handle_event(Event::Connected {
            peer, address: address.clone(), handshake_hash: [2; 64], magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
        }, &mut VecDeque::new(), now);
        assert!(a.is_connected(peer));
        assert!(a.peers[&peer].inbound);
        assert!(a.connecting.is_empty() && a.pending_connects.is_empty());
        assert_eq!(a.stats.inbound_refused, 0);
        a.initiate(address, now);
        assert!(a.connecting.is_empty() && a.pending_connects.is_empty());
    }

    #[test]
    fn seed_redial_backoff_and_pending_attempt_are_shared_by_both_consumers() {
        let (handle, _pump, address) = reconnecting_node();
        let peer = address.connection_key();
        let mut hub = Hub {
            handle,
            consumers: Default::default(),
            redial: HashMap::new(),
            lock_times: Default::default(),
            dial_only: None,
        };
        let start = Instant::now();
        let connected = Event::Connected {
            peer, address: address.clone(), handshake_hash: [2; 64],
            magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
        };
        hub.handle.handle_event(connected, &mut SessionMessages::new(), start);
        for consumer in [Consumer::Base, Consumer::Bft] {
            hub.consumers[consumer as usize].attached = true;
            let pull = hub.service_with_clock(consumer, NetworkThreadPush::default(), || start);
            assert_eq!(pull.current_connections.len(), 1);
        }

        // Base drops the session. Both consumers request a dial, even before backoff ends.
        let dial = || NetworkThreadPush {
            initiate_connections: vec![address.clone()],
            ..Default::default()
        };
        let retry_at = start + REDIAL_BACKOFF_MIN;
        hub.service_with_clock(Consumer::Base, dial(), || start);
        hub.service_with_clock(Consumer::Bft, dial(), || retry_at - Duration::from_nanos(1));
        assert_eq!(hub.handle.stats.redials_skipped, 2);
        assert!(hub.handle.connecting.is_empty());

        // A request from either side shares the same local timeout. The pump stays paused
        // so these assertions are about dial admission, not packets sent on the wire.
        hub.service_with_clock(Consumer::Bft, dial(), || retry_at);
        let expires = retry_at + hub.handle.limits.connect_timeout;
        hub.service_with_clock(Consumer::Base, dial(), || expires - Duration::from_nanos(1));
        assert_eq!(hub.handle.connecting[&peer], retry_at);
        hub.service_with_clock(Consumer::Base, dial(), || expires);
        assert_eq!(hub.handle.connecting[&peer], expires);
    }

    #[test]
    fn failed_reconnect_clears_hold_and_retries_only_when_requested() {
        use shielded_transport_pigeon::pump::ConnectFailure;

        for requested in [false, true] {
            let (mut a, _pump, address) = reconnecting_node();
            let peer = address.connection_key();
            let now = Instant::now();
            if requested {
                a.service(NetworkThreadPush {
                    initiate_connections: vec![address.clone()],
                    ..Default::default()
                });
            }
            a.handle_event(Event::ConnectFailed {
                address: address.clone(), reason: ConnectFailure::TimedOut,
            }, &mut VecDeque::new(), now);
            assert!(!a.peers.contains_key(&peer));
            assert!(a.connecting.is_empty() && a.pending_connects.is_empty());
            for _ in 0..3 {
                assert!(a.service(NetworkThreadPush::default()).current_connections.is_empty());
                assert!(a.connecting.is_empty() && a.pending_connects.is_empty());
            }
            // Neither the earlier request nor the failure handler queued a native dial.
            for _ in 0..a.limits.rings.control {
                assert!(a.endpoint.try_disconnect(peer));
            }
            assert!(!a.endpoint.try_disconnect(peer));

            // Only a NEW normal selection request starts a fresh dial, immediately.
            a.service(NetworkThreadPush {
                initiate_connections: vec![address.clone(), address.clone()],
                ..Default::default()
            });
            assert!(a.connecting.contains_key(&peer));
            assert_eq!(a.pending_connects.len(), 1);
            a.handle_event(Event::ConnectFailed {
                address, reason: ConnectFailure::TimedOut,
            }, &mut VecDeque::new(), now);
            assert!(a.connecting.is_empty() && a.pending_connects.is_empty());
            assert_eq!(a.stats.connects_failed, 2);
        }
    }

    #[test]
    fn late_connect_failure_does_not_remove_a_live_replacement_session() {
        use shielded_transport_pigeon::pump::ConnectFailure;

        let (mut a, _pump, address) = reconnecting_node();
        let peer = address.connection_key();
        let now = Instant::now();
        a.initiate(address.clone(), now);
        a.handle_event(Event::Connected {
            peer, address: address.clone(), handshake_hash: [2; 64], magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
        }, &mut VecDeque::new(), now);
        a.enqueue(peer, Channel::BftLive, vec![1, 2, 3]);
        a.handle_event(Event::ConnectFailed {
            address, reason: ConnectFailure::TimedOut,
        }, &mut VecDeque::new(), now);
        assert!(a.is_connected(peer));
        assert_eq!(a.peers[&peer].handshake_hash, [2; 64]);
        assert_eq!(a.peers[&peer].outboxes[Channel::BftLive as usize].bytes, 3);
        assert!(a.connecting.is_empty() && a.pending_connects.is_empty());
    }

    #[test]
    fn silent_close_cleans_reconnect_even_with_full_control_ring() {
        for completed in [false, true] {
            let (mut a, mut pump, address) = reconnecting_node();
            let peer = address.connection_key();
            let now = Instant::now();
            while a.endpoint.try_disconnect(peer) {}
            a.initiate(address.clone(), now);
            assert!(a.connecting.is_empty() && a.pending_connects.is_empty());
            a.close_now(peer);
            a.flush_controls();
            assert!(a.peers[&peer].closing, "disconnect must wait for ring space");

            if completed {
                // A real Connected already queued before cancellation remains valid,
                // but cannot erase the still-backpressured local close intent.
                a.handle_event(Event::Connected {
                    peer, address: address.clone(), handshake_hash: [2; 64], magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
                }, &mut VecDeque::new(), now);
                assert!(a.peers[&peer].closing);
            }
            a.initiate(address, now);
            assert!(a.connecting.is_empty() && a.pending_connects.is_empty());
            pump.run_for(Duration::from_millis(1));
            a.flush_controls();
            // Accepted local cancellation is enough; no Cancelled event exists.
            assert!(!a.peers.contains_key(&peer));
            assert!(a.connecting.is_empty() && a.pending_connects.is_empty());
            pump.run_for(Duration::from_millis(1));
            for _ in 0..3 {
                assert!(a.service(NetworkThreadPush::default()).current_connections.is_empty());
                assert!(a.peers.is_empty());
                assert!(a.connecting.is_empty() && a.pending_connects.is_empty());
            }
            assert_eq!(a.stats.connects_failed, 0);
        }
    }

    #[test]
    fn completed_connected_event_remains_valid_after_accepted_local_cancellation() {
        use shielded_transport_pigeon::pump::DisconnectReason;

        let (mut a, _pump, address) = reconnecting_node();
        let peer = address.connection_key();
        let now = Instant::now();
        a.close_now(peer);
        a.flush_controls();
        assert!(a.peers.is_empty());
        // STP may have committed Connected just before consuming the Disconnect. Local
        // enqueue success must not turn that real event into a cancelled-attempt failure.
        a.handle_event(Event::Connected {
            peer, address, handshake_hash: [2; 64], magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
        }, &mut VecDeque::new(), now);
        assert!(a.is_connected(peer));
        a.handle_event(Event::Disconnected {
            peer, reason: DisconnectReason::Local,
        }, &mut VecDeque::new(), now);
        assert!(a.peers.is_empty());
        assert!(a.connecting.is_empty() && a.pending_connects.is_empty());
        assert_eq!(a.stats.connects_failed, 0);
    }

    #[test]
    fn terminal_events_clear_an_ordinary_queued_request() {
        use shielded_transport_pigeon::pump::ConnectFailure;

        for connected in [false, true] {
            let (mut a, _pump, address) = reconnecting_node();
            let peer = address.connection_key();
            let now = Instant::now();
            a.peers.clear();
            a.initiate(address.clone(), now);
            assert_eq!(a.pending_connects.len(), 1);
            let event = if connected {
                Event::Connected { peer, address, handshake_hash: [2; 64], magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK }
            } else {
                Event::ConnectFailed { address, reason: ConnectFailure::TimedOut }
            };
            a.handle_event(event, &mut VecDeque::new(), now);
            assert!(a.connecting.is_empty() && a.pending_connects.is_empty());
            assert_eq!(a.is_connected(peer), connected);
            if connected {
                assert!(!a.peers[&peer].inbound);
            }
            a.flush_controls();
            for _ in 0..a.limits.rings.control {
                assert!(a.endpoint.try_disconnect(peer));
            }
            assert!(!a.endpoint.try_disconnect(peer));
        }
    }

    #[test]
    fn automatic_reconnect_preserves_outbound_intent_and_drops_old_outbox() {
        use shielded_transport_pigeon::pump::DisconnectReason;

        for reason in [DisconnectReason::NetworkChanged, DisconnectReason::Replaced] {
            let key = new_keypair_from_connect_magic1(
                CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
            ).unwrap();
            let address = STPAddress::from(Ipv6Addr::LOCALHOST, free_port(), &key);
            let peer = address.connection_key();
            let (mut a, _pump) = NetworkThreadHandle::new_unstarted(
                vec![key], free_port(), None, (1_000_000, 512 * 1024, 32 << 20),
                TransportLimits { max_inbound_connections: 0, ..Default::default() },
            );
            let now = Instant::now();
            let mut received = VecDeque::new();
            a.connecting.insert(peer, now);
            a.handle_event(Event::Connected {
                peer, address: address.clone(), handshake_hash: [1; 64], magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
            }, &mut received, now);
            assert!(a.is_connected(peer));
            a.enqueue(peer, Channel::Bulk, vec![1, 2, 3]);
            a.handle_event(Event::Disconnected { peer, reason }, &mut received, now);
            assert!(!a.is_connected(peer), "{reason:?}");
            assert_eq!(a.send_budget(peer, Channel::Bulk), 0);
            a.handle_event(Event::Message { peer, data: vec![4] }, &mut received, now);
            assert!(received.is_empty());
            // STP initiates the new handshake without an application connect command.
            a.handle_event(Event::Connected {
                peer, address, handshake_hash: [2; 64], magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
            }, &mut received, now + Duration::from_millis(1));
            assert!(a.is_connected(peer), "outbound reconnect hit inbound cap: {reason:?}");
            assert!(!a.peers[&peer].inbound);
            assert_eq!(a.peers[&peer].handshake_hash, [2; 64]);
            assert!(a.peers[&peer].outboxes.iter().all(|q| q.messages.is_empty() && q.bytes == 0));
            assert_eq!(a.stats.inbound_refused, 0);

            // A reconnect is hidden, not unwanted. Only STP's terminal outcome or an
            // explicit close releases its reservation, even past the old 60 s guard.
            let later = now + Duration::from_secs(1);
            a.handle_event(Event::Disconnected { peer, reason }, &mut received, later);
            let past_old_guard = later + a.limits.connect_timeout + Duration::from_secs(1);
            a.close_unwanted(&[], past_old_guard);
            a.close_unwanted(&[(a.peers[&peer].address.clone(), [2; 64])], past_old_guard);
            assert!(!a.peers[&peer].closing);
            assert!(a.peers[&peer].reconnecting);
            assert!(a.service(NetworkThreadPush::default()).current_connections.is_empty());
            for _ in 0..a.limits.rings.control {
                assert!(a.endpoint.try_disconnect(peer));
            }
            a.close_now(peer);
            assert!(a.peers[&peer].closing);
            a.handle_event(Event::Connected {
                peer, address: a.peers[&peer].address.clone(), handshake_hash: [3; 64], magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK,
            }, &mut received, past_old_guard);
            for _ in 0..10 {
                let pull = a.service(NetworkThreadPush {
                    initiate_connections: vec![a.peers[&peer].address.clone()],
                    ..Default::default()
                });
                assert!(pull.current_connections.is_empty());
                assert!(a.peers[&peer].closing);
                assert_eq!(a.peers.len(), 1);
                assert!(a.connecting.is_empty() && a.pending_connects.is_empty());
            }
        }
    }

    fn connect_pair(
        limits: TransportLimits,
    ) -> (
        NetworkThreadHandle,
        NetworkThreadHandle,
        ConnectionKey,
        ConnectionKey,
    ) {
        let (mut a, a_addr) = node(limits.clone());
        let (mut b, b_addr) = node(limits);
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut push = NetworkThreadPush {
            initiate_connections: vec![b_addr.clone()],
            ..Default::default()
        };
        loop {
            let pa = a.service(std::mem::take(&mut push));
            let pb = b.service(NetworkThreadPush::default());
            if !pa.current_connections.is_empty() && !pb.current_connections.is_empty() {
                break;
            }
            assert!(Instant::now() < deadline, "connect timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
        (a, b, b_addr.connection_key(), a_addr.connection_key())
    }

    #[test]
    fn connect_send_receive_and_keep_wanted() {
        let (mut a, mut b, to_b, _) = connect_pair(TransportLimits::default());
        let big = vec![7u8; 2 << 20]; // a whole max-size block in one message
        let mut push = NetworkThreadPush {
            send_unreliable: vec![(to_b, b"hello".to_vec()), (to_b, big.clone())],
            ..Default::default()
        };
        let mut got = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        while got.len() < 2 {
            let pa = a.service(std::mem::take(&mut push));
            push.wanted_connections = pa.current_connections;
            let pb = b.service(NetworkThreadPush::default());
            got.extend(pb.received_unreliable_messages.into_iter().map(|(_, m)| m));
            assert!(
                Instant::now() < deadline,
                "receive timed out, got {}",
                got.len()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(got.contains(&b"hello".to_vec()));
        assert!(got.contains(&big));
        assert!(a.is_connected(to_b));
    }

    #[test]
    fn outbox_is_bounded_and_budget_reports_backpressure() {
        let limits = TransportLimits {
            peer_outbox_bytes: 64 * 1024,
            peer_outbox_messages: 8,
            peer_high_water_bytes: 1, // nothing leaves the outbox while STP holds any bytes
            ..Default::default()
        };
        let (mut a, _b, to_b, _) = connect_pair(limits);
        assert_eq!(a.send_budget(to_b, Channel::Control), 64 * 1024);
        let msgs: Vec<_> = (0..32).map(|_| (to_b, vec![1u8; 16 * 1024])).collect();
        a.service(NetworkThreadPush {
            send_unreliable: msgs,
            ..Default::default()
        });
        let stats = a.stats();
        // At most a few were accepted (outbox bound + whatever reached STP), the rest dropped
        // and counted rather than buffered without limit.
        assert!(stats.outbox_dropped_messages >= 32 - 8 - 4, "{stats:?}");
        assert!(a.send_backlog_bytes(to_b, Channel::Control).unwrap() <= 64 * 1024 + 16 * 1024 * 4);
        assert!(a.send_budget(to_b, Channel::Control) < 64 * 1024);
        assert_eq!(
            a.send_budget(to_b, Channel::Bulk),
            64 * 1024,
            "channels are budgeted apart"
        );
        // Unknown peers and oversized messages are refused up front.
        let stranger = ConnectionKey {
            ip: Ipv6Addr::LOCALHOST,
            port: 1,
            key_15_bits: 0,
        };
        a.service(NetworkThreadPush {
            send_unreliable: vec![(stranger, vec![1]), (to_b, vec![0u8; MAX_MESSAGE_SIZE + 1])],
            ..Default::default()
        });
        let stats = a.stats();
        assert_eq!(stats.send_to_unknown_peer_dropped, 1);
        assert_eq!(stats.oversized_dropped, 1);
        assert_eq!(a.send_budget(stranger, Channel::Bulk), 0);
    }

    #[test]
    fn unwanted_connection_is_closed_after_grace() {
        let (mut a, mut b, to_b, to_a) = connect_pair(TransportLimits::default());
        a.limits.unwanted_grace = Duration::from_millis(0);
        let pa = a.service(NetworkThreadPush::default()); // nothing wanted any more
        assert!(pa.current_connections.is_empty());
        assert!(!a.is_connected(to_b));
        // Late sends from b must neither reopen a's session nor reach a's caller.
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            b.service(NetworkThreadPush {
                send_unreliable: vec![(to_a, b"late".to_vec())],
                ..Default::default()
            });
            let pa = a.service(NetworkThreadPush::default());
            assert!(pa.current_connections.is_empty());
            assert!(pa.received_unreliable_messages.is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        // Sending to the closed peer is refused and counted, not queued.
        a.service(NetworkThreadPush {
            send_unreliable: vec![(to_b, vec![1])],
            ..Default::default()
        });
        assert_eq!(a.stats().send_to_unknown_peer_dropped, 1);
    }

    #[test]
    fn disconnect_intents_stay_bounded_while_the_control_ring_is_full() {
        // Pump not running, so nothing drains the 1-slot control ring until we say so.
        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
            .unwrap();
        let limits = TransportLimits {
            rings: RingConfig {
                send: 8,
                control: 1,
                receive: 8,
            },
            unwanted_grace: Duration::ZERO,
            max_pending_connects: 2,
            ..Default::default()
        };
        let (mut a, mut pump) = NetworkThreadHandle::new_unstarted(
            vec![key],
            free_port(),
            None,
            (1_000_000, 512 * 1024, 32 << 20),
            limits,
        );
        let peers: Vec<STPAddress> = (0..4)
            .map(|i| {
                let k = new_keypair_from_connect_magic1(
                    CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
                )
                .unwrap();
                STPAddress::from(Ipv6Addr::LOCALHOST, 40_000 + i, &k)
            })
            .collect();
        for (i, address) in peers.iter().enumerate() {
            a.peers.insert(
                address.connection_key(),
                PeerState {
                    address: address.clone(),
                    handshake_hash: [i as u8; 64],
                    connected_at: Instant::now(),
                    admitted_at: Instant::now(),
                    outboxes: Default::default(),
                    closing: false,
                    inbound: false,
                    tier: PeerTier::Other,
                    reconnecting: false,
                },
            );
        }
        let extra: Vec<STPAddress> = (0..5)
            .map(|i| {
                let k = new_keypair_from_connect_magic1(
                    CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
                )
                .unwrap();
                STPAddress::from(Ipv6Addr::LOCALHOST, 41_000 + i, &k)
            })
            .collect();
        // Many services, nothing wanted, connects requested every time, ring never drained.
        for _ in 0..50 {
            let pull = a.service(NetworkThreadPush {
                initiate_connections: extra.clone(),
                ..Default::default()
            });
            assert!(
                pull.current_connections.is_empty(),
                "closing peers are hidden"
            );
            assert!(
                a.peers.len() <= 4 && a.peers.len() >= 3,
                "only one disconnect fits the ring"
            );
            assert!(a.peers.values().all(|s| s.closing));
            assert!(a.pending_connects.len() <= 2 && a.connecting.len() <= 2);
            // a closing peer is not reconnected before its disconnect went out
            a.service(NetworkThreadPush {
                initiate_connections: peers.clone(),
                ..Default::default()
            });
            assert!(
                a.connecting
                    .keys()
                    .all(|k| peers.iter().all(|p| p.connection_key() != *k))
            );
        }
        // Space returns: each pump pass takes the queued control, every teardown is delivered
        // in turn, and only then do the queued connects go out.
        for _ in 0..20 {
            pump.run_for(Duration::from_millis(1));
            a.service(NetworkThreadPush::default());
            if a.peers.is_empty() && a.pending_connects.is_empty() {
                break;
            }
        }
        assert!(a.peers.is_empty(), "{} peers still closing", a.peers.len());
        assert!(a.pending_connects.is_empty());
    }

    #[test]
    fn connect_intents_stay_bounded_across_timeouts_with_the_control_ring_full() {
        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
            .unwrap();
        let limits = TransportLimits {
            rings: RingConfig {
                send: 8,
                control: 1,
                receive: 8,
            },
            max_pending_connects: 1,
            connect_timeout: Duration::from_millis(1),
            ..Default::default()
        };
        let (mut a, mut pump) = NetworkThreadHandle::new_unstarted(
            vec![key],
            free_port(),
            None,
            (1_000_000, 512 * 1024, 32 << 20),
            limits,
        );
        let mk = |port| {
            let k =
                new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
                    .unwrap();
            STPAddress::from(Ipv6Addr::LOCALHOST, port, &k)
        };
        let (fill, target) = (mk(42_000), mk(42_001));
        // The first connect takes the only ring slot; nothing drains it.
        a.service(NetworkThreadPush {
            initiate_connections: vec![fill],
            ..Default::default()
        });
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(2)); // past connect_timeout every time
            a.service(NetworkThreadPush {
                initiate_connections: vec![target.clone()],
                ..Default::default()
            });
            assert!(a.connecting.len() <= 1);
            assert!(
                a.pending_connects.len() <= 1,
                "{} queued connects",
                a.pending_connects.len()
            );
        }
        // Once the ring drains, the live attempt (and only it) goes out.
        a.limits.connect_timeout = Duration::from_secs(60);
        a.service(NetworkThreadPush {
            initiate_connections: vec![target.clone()],
            ..Default::default()
        });
        pump.run_for(Duration::from_millis(1));
        a.service(NetworkThreadPush::default());
        assert!(a.pending_connects.is_empty());
        assert!(a.connecting.contains_key(&target.connection_key()));
    }

    /// The send ring is one FIFO shared by every peer. Two max-size blocks queued for a peer
    /// whose STP queue drains slowly must not let the second block wait at the ring head,
    /// where it would hold back a small message to a healthy peer. Real pumps, real rings.
    #[test]
    fn slow_peer_bulk_does_not_block_healthy_peer() {
        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
            .unwrap();
        let port = free_port();
        // 400 packets/s: one ~2 MB block alone needs several seconds on the wire.
        let mut s = NetworkThreadHandle::new(
            vec![key],
            port,
            Some(400),
            (1_000_000, 512 * 1024, 32 << 20),
            TransportLimits::default(),
        );
        let (slow_key, slow_port) = (
            new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
                .unwrap(),
            free_port(),
        );
        let slow_addr = STPAddress::from(Ipv6Addr::LOCALHOST, slow_port, &slow_key);
        let (mut slow, mut slow_pump) = NetworkThreadHandle::new_unstarted(
            vec![slow_key],
            slow_port,
            None,
            (1_000_000, 512 * 1024, 32 << 20),
            TransportLimits::default(),
        );
        let (mut healthy, healthy_addr) = node(TransportLimits::default());
        let (to_slow, to_healthy) = (slow_addr.connection_key(), healthy_addr.connection_key());

        let mut push = NetworkThreadPush {
            initiate_connections: vec![slow_addr, healthy_addr],
            ..Default::default()
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while !(s.is_connected(to_slow) && s.is_connected(to_healthy)) {
            let pull = s.service(std::mem::take(&mut push));
            push.wanted_connections = pull.current_connections;
            slow_pump.run_for(Duration::from_millis(2));
            slow.service(NetworkThreadPush::default());
            healthy.service(NetworkThreadPush::default());
            assert!(Instant::now() < deadline, "connect timed out");
        }
        // From here the slow peer's pump is never run again.

        let block = vec![0xb1u8; 2_000_045];
        let started = Instant::now();
        push.send_bulk = vec![(to_slow, block.clone()), (to_slow, block)];
        push.send_unreliable = vec![(to_healthy, b"vote".to_vec())];
        // small messages behind a large one still flow to the healthy peer: several fit the floor
        push.send_unreliable
            .extend((0..8).map(|_| (to_healthy, vec![5u8; 32 * 1024])));
        let deadline = started + Duration::from_secs(3);
        let (mut vote_seen, mut small_received) = (false, 0);
        loop {
            let pull = s.service(std::mem::take(&mut push));
            push.wanted_connections = pull.current_connections;
            // the second block is held in our outbox, not at the shared ring head
            assert_eq!(
                s.peers[&to_slow].outboxes[Channel::Bulk as usize]
                    .messages
                    .len(),
                1
            );
            let got = healthy
                .service(NetworkThreadPush::default())
                .received_unreliable_messages;
            small_received += got.iter().filter(|(_, m)| m.len() == 32 * 1024).count();
            vote_seen |= got.iter().any(|(_, m)| m == b"vote");
            if vote_seen && small_received == 8 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "healthy peer starved behind slow peer's bulk"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        // ...and it was delivered while the first block was still untransmitted.
        assert!(s.endpoint.queued_send_bytes(to_slow, Channel::Bulk.queue()) > 0);
        assert!(s.send_budget(to_slow, Channel::Bulk) < (8 << 20) - 2_000_045);
    }

    #[test]
    fn high_water_never_exceeds_the_core_queue_floor() {
        let mk = |bounds: (u32, u32, u32), hw: u64| {
            let key =
                new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
                    .unwrap();
            let limits = TransportLimits {
                peer_high_water_bytes: hw,
                ..Default::default()
            };
            NetworkThreadHandle::new_unstarted(vec![key], free_port(), None, bounds, limits)
                .0
                .limits
                .peer_high_water_bytes
        };
        assert_eq!(mk((1_000_000, 512 * 1024, 32 << 20), 8 << 20), 512 * 1024);
        assert_eq!(
            mk((1_000_000, 512 * 1024, 32 << 20), 1000),
            1000,
            "lowering is allowed"
        );
        assert_eq!(
            mk((1_000_000, 512 * 1024, 64 * 1024), 8 << 20),
            64 * 1024,
            "min > max clamps to max"
        );
    }

    /// A control message to a peer is not queued behind a whole block to the same peer.
    #[test]
    fn control_overtakes_unfinished_bulk_to_the_same_peer() {
        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
            .unwrap();
        let port = free_port();
        // 400 packets/s: the block needs several seconds on the wire.
        let mut s = NetworkThreadHandle::new(
            vec![key],
            port,
            Some(400),
            (1_000_000, 512 * 1024, 32 << 20),
            TransportLimits::default(),
        );
        let (mut r, r_addr) = node(TransportLimits::default());
        let to_r = r_addr.connection_key();
        let mut push = NetworkThreadPush {
            initiate_connections: vec![r_addr],
            ..Default::default()
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while !s.is_connected(to_r) {
            let pull = s.service(std::mem::take(&mut push));
            push.wanted_connections = pull.current_connections;
            r.service(NetworkThreadPush::default());
            assert!(Instant::now() < deadline, "connect timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
        let block = vec![0xb2u8; 2_000_045];
        push.send_bulk = vec![(to_r, block.clone())];
        let pull = s.service(std::mem::take(&mut push));
        push.wanted_connections = pull.current_connections;
        std::thread::sleep(Duration::from_millis(100)); // the block is on the wire first
        push.send_unreliable = vec![
            (to_r, b"status".to_vec()),
            (to_r, b"block-request".to_vec()),
        ];
        let started = Instant::now();
        let mut got: Vec<Vec<u8>> = Vec::new();
        while got.len() < 2 {
            let pull = s.service(std::mem::take(&mut push));
            push.wanted_connections = pull.current_connections;
            got.extend(
                r.service(NetworkThreadPush::default())
                    .received_unreliable_messages
                    .into_iter()
                    .map(|(_, m)| m),
            );
            assert!(
                !got.contains(&block),
                "block finished first; test rate too high"
            );
            assert!(
                started.elapsed() < Duration::from_secs(3),
                "control waited behind bulk: {got:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(got, vec![b"status".to_vec(), b"block-request".to_vec()]);
        assert!(
            s.endpoint.queued_send_bytes(to_r, Channel::Bulk.queue()) > 0,
            "block still untransmitted"
        );
    }

    #[test]
    fn fresh_addresses_round_trip_and_the_0x_selector_fails_closed() {
        use shielded_transport_pigeon::stp::{
            CONNECT_MAGIC1_PLAIN_TEXT, MAGIC2_APP_CROSSLINK, build_magic2_client_block,
            crypto_string_from_connect_magic1, negotiate_magic2, validate_magic2,
        };
        // STP 2.0 selectors; every peer upgrades together.
        assert_eq!(
            CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
            0xa91a_aca6_f0f9
        );
        assert_eq!(CONNECT_MAGIC1_PLAIN_TEXT, 0x1f34_a6ae_39ab);
        assert_eq!(MAGIC2_APP_CROSSLINK, 0x8944_4182_b302_528e);

        // Crosslink's application magic2 is what the transitive negotiator offers and accepts.
        let block = build_magic2_client_block();
        assert_eq!(block[0], 1);
        assert_eq!(
            block[1..9],
            [0x8e, 0x52, 0x02, 0xb3, 0x82, 0x41, 0x44, 0x89]
        );
        assert_eq!(negotiate_magic2(&block), Some(MAGIC2_APP_CROSSLINK));
        assert!(validate_magic2(MAGIC2_APP_CROSSLINK));
        // The STP 1.0 Crosslink magic2 is neither offered nor accepted.
        assert!(!validate_magic2(0x5d74_7212_5631_44d9));
        let mut old_block = block;
        old_block[1..9].copy_from_slice(&0x5d74_7212_5631_44d9_u64.to_le_bytes());
        assert_eq!(negotiate_magic2(&old_block), None);

        for (magic1, selector) in [
            (CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b, "-fCmrBqp"),
            (CONNECT_MAGIC1_PLAIN_TEXT, "qzmupjQf"),
        ] {
            let key = new_keypair_from_connect_magic1(magic1).unwrap();
            let address = STPAddress::from(Ipv6Addr::LOCALHOST, 39_210, &key);
            assert_eq!(address.magic1, magic1);
            let text = format!("{address:?}");
            assert!(text.contains(&format!(":{selector}:")), "{text}");
            let back = STPAddress::parse(&text).expect("printed address parses");
            assert_eq!(
                (back.ip, back.port, back.magic1, &back.key),
                (address.ip, address.port, address.magic1, &address.key)
            );
            // The same peer written with the 1.0 or 0.x selector is not a usable 2.0 address.
            for old_selector in ["11Q8bpGo", "1fgEw5Nx", "Gwn4skNt"] {
                let old = text.replace(selector, old_selector);
                assert!(STPAddress::parse(&old).is_none_or(|a| a.magic1 != magic1));
            }
        }
        // Old selectors: 1.0 encrypted, 1.0 plaintext, 0.x encrypted.
        for old in [0xa891_6e3c_54d7, 0x6d43_b2f8_091b, 0x7193_c304_f8d5] {
            assert!(crypto_string_from_connect_magic1(old).is_none(), "{old:#x}");
            assert!(new_keypair_from_connect_magic1(old).is_none(), "{old:#x}");
        }
    }

    #[test]
    fn built_in_peer_configs_use_current_stp_selector() {
        for (source, count) in [
            (
                include_str!("../../zebra-crosslink/zebrad/src/config.rs"),
                3, // The other network's peers are commented out, so the filter below skips them.
            ),
            (
                include_str!("../../zebra-crosslink/dilated_regtest/node0.toml.in"),
                1,
            ),
            (
                include_str!("../../zebra-crosslink/dilated_regtest/node1.toml.in"),
                1,
            ),
        ] {
            let peers: Vec<_> = source
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"))
                .filter(|line| line.contains("]:12001:") || line.contains("]:12002:"))
                .map(|line| line.split('"').nth(1).expect("quoted peer address"))
                .collect();
            assert_eq!(peers.len(), count);
            for peer in peers {
                let address = STPAddress::parse(peer).expect("built-in peer must parse");
                assert_eq!(
                    address.magic1, CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
                    "{peer}"
                );
                assert_eq!(format!("{address:?}"), peer);
            }
        }
    }

    #[test]
    fn self_connect_is_skipped_and_drop_joins_promptly() {
        let (mut a, a_addr) = node(TransportLimits::default());
        a.service(NetworkThreadPush {
            initiate_connections: vec![a_addr],
            ..Default::default()
        });
        assert!(a.connecting.is_empty());
        let started = Instant::now();
        drop(a);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "drop took {:?}",
            started.elapsed()
        );
    }

    fn shared_node() -> (SharedTransport, STPAddress) {
        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b)
            .unwrap();
        let port = free_port();
        let address = STPAddress::from(Ipv6Addr::LOCALHOST, port, &key);
        let transport = SharedTransport::new(vec![key], port, None, (1_000_000, 512 * 1024, 32 << 20));
        (transport, address)
    }

    fn provenance_fixture() -> (SharedTransport, Pump, STPAddress, Instant) {
        let keypair = || new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b).unwrap();
        let address = STPAddress::from(Ipv6Addr::LOCALHOST, 45000, &keypair());
        let (handle, pump) = NetworkThreadHandle::new_unstarted(vec![keypair()], 0, None,
            (1_000_000, 512 * 1024, 8 << 20), TransportLimits::default());
        let shared = SharedTransport(Arc::new(Mutex::new(Hub { handle, consumers: Default::default(),
            redial: HashMap::new(), lock_times: Default::default(), dial_only: None })));
        (shared, pump, address, Instant::now())
    }

    fn provenance_connected(shared: &SharedTransport, address: &STPAddress, epoch: u8, at: Instant) {
        lock(&shared.0).handle.handle_event(Event::Connected { peer: address.connection_key(), address: address.clone(),
            handshake_hash: [epoch;64], magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK }, &mut SessionMessages::new(), at);
    }

    #[test]
    fn outbound_provenance_unsent_ring_full_cannot_credit_inbound_connected() {
        let (shared, _paused_pump, address, at) = provenance_fixture();
        {
            let mut hub = lock(&shared.0);
            while hub.handle.endpoint.try_disconnect(address.connection_key()) {}
            hub.handle.initiate(address.clone(), at);
            hub.handle.flush_controls();
            assert_eq!(hub.handle.pending_connects.len(), 1);
            assert!(hub.handle.accepted_outbound.is_empty());
        }
        provenance_connected(&shared, &address, 1, at + Duration::from_secs(2));
        assert_eq!(shared.outbound_admitted_at(&address,[1;64]),None);
        let hub = lock(&shared.0);
        let peer = &hub.handle.peers[&address.connection_key()];
        assert!(!peer.inbound && peer.is_connected(), "negative control: queued-intent direction alone would grant credit");
        assert!(peer.admitted_at > at, "Connected time cannot substitute for original command admission");
        let old_predicate = (peer.is_connected() && !peer.inbound && peer.address == address && peer.handshake_hash == [1;64]).then_some(peer.admitted_at);
        assert!(old_predicate.is_some(), "negative control: the former PeerState-only lookup grants false credit");
    }

    #[test]
    fn outbound_provenance_preserves_original_started_time_before_later_offer() {
        let (shared, _paused_pump, address, at) = provenance_fixture();
        {
            let mut hub=lock(&shared.0);hub.handle.initiate(address.clone(),at);hub.handle.flush_controls();
            assert!(hub.handle.pending_connects.is_empty());
            assert_eq!(hub.handle.accepted_outbound[&address.connection_key()].requested_at,at);
        }
        assert_eq!(shared.outbound_admitted_at(&address,[1;64]),None);
        let later_offer=at+Duration::from_secs(1);
        provenance_connected(&shared,&address,1,at+Duration::from_secs(2));
        let original=shared.outbound_admitted_at(&address,[1;64]).unwrap();
        assert_eq!(original,at);
        assert!(original<later_offer,"a later selected offer cannot own already started work");
        assert!(lock(&shared.0).handle.peers[&address.connection_key()].admitted_at>later_offer,
            "negative control: PeerState grace time would wrongly credit that later offer");
    }

    #[test]
    fn outbound_provenance_requires_exact_identity_epoch_and_live_owner() {
        use shielded_transport_pigeon::pump::{DisconnectReason,ConnectFailure};
        let (shared,_paused_pump,address,at)=provenance_fixture();let key=address.connection_key();
        {let mut hub=lock(&shared.0);hub.handle.initiate(address.clone(),at);hub.handle.flush_controls();}
        provenance_connected(&shared,&address,1,at);
        assert_eq!(shared.outbound_admitted_at(&address,[1;64]),Some(at));
        let mut alias=address.clone();alias.key[31]^=1;assert_eq!(alias.connection_key(),key);
        assert_eq!(shared.outbound_admitted_at(&alias,[1;64]),None);
        let mut selector=address.clone();selector.magic1^=1;
        assert_eq!(shared.outbound_admitted_at(&selector,[1;64]),None);
        assert_eq!(shared.outbound_admitted_at(&address,[2;64]),None);
        {lock(&shared.0).handle.handle_event(Event::ConnectFailed{address:address.clone(),reason:ConnectFailure::TimedOut},&mut SessionMessages::new(),at);}
        assert_eq!(shared.outbound_admitted_at(&address,[1;64]),Some(at),"late failure cannot erase established provenance");
        provenance_connected(&shared,&address,1,at);
        assert_eq!(shared.outbound_admitted_at(&address,[1;64]),Some(at),"duplicate event preserves epoch");
        provenance_connected(&shared,&address,2,at+Duration::from_secs(1));
        assert_eq!(shared.outbound_admitted_at(&address,[1;64]),None);
        assert_eq!(shared.outbound_admitted_at(&address,[2;64]),None,"replacement cannot inherit accepted-command proof");
        {
            let mut hub=lock(&shared.0);
            hub.handle.handle_event(Event::Disconnected{peer:key,reason:DisconnectReason::TimedOut},&mut SessionMessages::new(),at);
            assert!(!hub.handle.accepted_outbound.contains_key(&key));
            hub.handle.initiate(address.clone(),at+Duration::from_secs(2));hub.handle.flush_controls();
        }
        provenance_connected(&shared,&address,3,at+Duration::from_secs(3));
        assert_eq!(shared.outbound_admitted_at(&address,[3;64]),Some(at+Duration::from_secs(2)));
        {lock(&shared.0).handle.peers.get_mut(&key).unwrap().inbound=true;}
        assert_eq!(shared.outbound_admitted_at(&address,[3;64]),None);
        {let mut hub=lock(&shared.0);hub.handle.peers.get_mut(&key).unwrap().inbound=false;hub.handle.close_at(key,at);}
        assert_eq!(shared.outbound_admitted_at(&address,[3;64]),None,"closing is not current proof");
        {
            let mut hub=lock(&shared.0);
            hub.handle.handle_event(Event::Disconnected{peer:key,reason:DisconnectReason::NetworkChanged},&mut SessionMessages::new(),at);
            assert!(!hub.handle.accepted_outbound.contains_key(&key));
        }
        provenance_connected(&shared,&address,4,at);
        assert_eq!(shared.outbound_admitted_at(&address,[4;64]),None,"automatic reconnect has no fresh accepted-command attribution");
        {
            let mut hub=lock(&shared.0);
            hub.handle.handle_event(Event::Disconnected{peer:key,reason:DisconnectReason::TimedOut},&mut SessionMessages::new(),at);
            hub.handle.initiate(address.clone(),at+Duration::from_secs(4));hub.handle.flush_controls();
            hub.handle.handle_event(Event::ConnectFailed{address:address.clone(),reason:ConnectFailure::TimedOut},&mut SessionMessages::new(),at);
            assert!(!hub.handle.accepted_outbound.contains_key(&key), "failed pending command releases provenance");
            hub.handle.initiate(address.clone(),at+Duration::from_secs(5));hub.handle.flush_controls();
        }
        provenance_connected(&shared,&alias,5,at+Duration::from_secs(6));
        assert_eq!(shared.outbound_admitted_at(&alias,[5;64]),None,"changed full identity cannot bind the old command");
        assert!(!lock(&shared.0).handle.accepted_outbound.contains_key(&key));
    }

    #[test]
    fn outbound_provenance_bookkeeping_is_bounded_and_exhaustion_fails_closed() {
        let (shared,_paused_pump,address,at)=provenance_fixture();
        let mut hub=lock(&shared.0);
        hub.handle.limits.max_pending_connects=1;hub.handle.limits.max_outbound_connections=1;
        // Explicit legacy mode permits local timeout without a terminal event.
        // Keep the original accepted record; never replace old work's timestamp.
        for index in 0..3 {
            let now=at+Duration::from_secs(60*index);
            hub.handle.service_sessions(NetworkThreadPush::default(),&HashMap::new(),now);
            let mut next=address.clone();next.port+=u16::try_from(index).unwrap();
            hub.handle.initiate(next.clone(),now);hub.handle.flush_controls();
            assert!(hub.handle.accepted_outbound.len()<=2);
            if index==2 {
                assert!(!hub.handle.accepted_outbound.contains_key(&next.connection_key()),"metadata cap cannot invent provenance");
                drop(hub);
                provenance_connected(&shared,&next,1,now);
                assert_eq!(shared.outbound_admitted_at(&next,[1;64]),None);
                return;
            }
        }
    }

    #[test]
    fn outbound_provenance_matches_real_stp_loopback_outbound_only() {
        let (outbound,_) = shared_node();let (inbound,address)=shared_node();
        let mut caller=Loop::new(&outbound,Consumer::Base);let mut listener=Loop::new(&inbound,Consumer::Base);
        let before=Instant::now();
        until("real accepted-command current sessions",||{
            caller.tick(NetworkThreadPush{initiate_connections:vec![address.clone()],..Default::default()});
            listener.tick(NetworkThreadPush::default());
            !caller.connections.is_empty() && !listener.connections.is_empty()
        });
        let (peer,hash)=&caller.connections[0];let admitted=outbound.outbound_admitted_at(peer,*hash).unwrap();
        assert!(admitted>=before && admitted<=Instant::now());
        let (peer,hash)=&listener.connections[0];assert_eq!(inbound.outbound_admitted_at(peer,*hash),None);
    }

    /// A consumer as the sync loops are: it keeps every connection it was handed, unless it
    /// kills one, so its `wanted_connections` is what the last service returned.
    struct Loop {
        handle: ConsumerHandle,
        connections: Vec<(STPAddress, [u8; 64])>,
        received: Vec<Vec<u8>>,
    }

    impl Loop {
        fn new(transport: &SharedTransport, consumer: Consumer) -> Self {
            Self { handle: transport.attach(consumer), connections: Vec::new(), received: Vec::new() }
        }

        fn tick(&mut self, push: NetworkThreadPush) {
            let pull = self.handle.service(NetworkThreadPush { wanted_connections: self.connections.clone(), ..push }).unwrap();
            self.connections = pull.current_connections;
            self.received.extend(pull.received_unreliable_messages.into_iter().map(|(_, m)| m));
        }

        fn kill(&mut self, peer: ConnectionKey) {
            self.connections.retain(|(a, _)| a.connection_key() != peer);
        }
    }

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Nodes of random networks all dial each other: every two with the same magic connect, and
    /// no two with different magics do.
    #[test]
    fn nodes_connect_exactly_when_their_network_magics_match() {
        use rand::Rng;
        let (seed, mut rng) = fuzz_rng();
        for round in 0..4 {
            let first: [u8; 4] = rng.random();
            // One bit apart, the closest that two magics can be.
            let mut second = first;
            second[rng.random_range(0..4)] ^= 1 << rng.random_range(0..8);
            let networks = [first, second, rng.random()];
            let magics: Vec<[u8; 4]> = (0..6)
                .map(|i| if i < 3 { networks[i] } else { networks[rng.random_range(0..3)] })
                .collect();
            let nodes: Vec<_> = magics
                .iter()
                .map(|&magic| shared_node_with(TransportLimits { application_id: application_id(magic), ..Default::default() }))
                .collect();
            let addresses: Vec<STPAddress> = nodes.iter().map(|(_, address)| address.clone()).collect();
            let mut loops: Vec<Loop> = nodes.iter().map(|(node, _)| Loop::new(node, Consumer::Base)).collect();

            let deadline = Instant::now() + Duration::from_secs(20);
            let mut all_connected_at: Option<Instant> = None;
            // After the last wanted connection, the unwanted ones get two more seconds of handshakes.
            while all_connected_at.is_none_or(|at| at.elapsed() < Duration::from_secs(2)) {
                let mut all_connected = true;
                for (i, node) in loops.iter_mut().enumerate() {
                    node.tick(NetworkThreadPush { initiate_connections: addresses.clone(), ..Default::default() });
                    for (j, address) in addresses.iter().enumerate().filter(|&(j, _)| j != i) {
                        let connected = node.connections.iter().any(|(a, _)| a.connection_key() == address.connection_key());
                        let same = magics[i] == magics[j];
                        assert!(same || !connected, "seed {seed}, round {round}: {:?} connected to {:?}", magics[i], magics[j]);
                        all_connected &= connected || !same;
                    }
                }
                if all_connected && all_connected_at.is_none() {
                    all_connected_at = Some(Instant::now());
                }
                assert!(all_connected_at.is_some() || Instant::now() < deadline,
                        "seed {seed}, round {round}: nodes of one network did not connect, magics {magics:?}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }

    #[test]
    fn each_consumer_gets_only_its_family_over_one_connection() {
        let (a, _) = shared_node();
        let (b, b_addr) = shared_node();
        let (mut a_base, mut a_bft) = (Loop::new(&a, Consumer::Base), Loop::new(&a, Consumer::Bft));
        let (mut b_base, mut b_bft) = (Loop::new(&b, Consumer::Base), Loop::new(&b, Consumer::Bft));
        let to_b = b_addr.connection_key();

        a_base.tick(NetworkThreadPush { initiate_connections: vec![b_addr.clone()], ..Default::default() });
        until("the connection", || {
            a_base.tick(NetworkThreadPush::default());
            b_base.tick(NetworkThreadPush::default());
            !a_base.connections.is_empty() && !b_base.connections.is_empty()
        });
        // The BFT consumer sees the connection the base consumer made.
        a_bft.tick(NetworkThreadPush::default());
        assert_eq!(a_bft.connections.len(), 1);

        a_base.tick(NetworkThreadPush { send_unreliable: vec![(to_b, vec![0x01, 1])], ..Default::default() });
        a_bft.tick(NetworkThreadPush { send_unreliable: vec![(to_b, vec![0x81, 2])], ..Default::default() });
        until("both messages", || {
            b_base.tick(NetworkThreadPush::default());
            b_bft.tick(NetworkThreadPush::default());
            !b_base.received.is_empty() && !b_bft.received.is_empty()
        });
        assert_eq!(b_base.received, vec![vec![0x01, 1]]);
        assert_eq!(b_bft.received, vec![vec![0x81, 2]]);
    }

    #[test]
    fn a_kill_by_either_consumer_closes_the_connection_and_backs_off_redials() {
        let (a, _) = shared_node();
        let (b, b_addr) = shared_node();
        let (mut a_base, mut a_bft) = (Loop::new(&a, Consumer::Base), Loop::new(&a, Consumer::Bft));
        let mut b_base = Loop::new(&b, Consumer::Base);
        let to_b = b_addr.connection_key();

        a_base.tick(NetworkThreadPush { initiate_connections: vec![b_addr.clone()], ..Default::default() });
        until("the connection", || {
            a_base.tick(NetworkThreadPush::default());
            a_bft.tick(NetworkThreadPush::default());
            b_base.tick(NetworkThreadPush::default());
            !a_bft.connections.is_empty() && !b_base.connections.is_empty()
        });

        // Tenderlink drops the peer; the base protocol still lists it, but it is closed for both.
        a_bft.kill(to_b);
        a_bft.tick(NetworkThreadPush::default());
        a_base.tick(NetworkThreadPush::default());
        assert!(a_base.connections.is_empty());
        assert_eq!(a_base.handle.stats().kills, 1);

        // Neither consumer re-dials it at once.
        a_base.tick(NetworkThreadPush { initiate_connections: vec![b_addr.clone()], ..Default::default() });
        assert_eq!(a_base.handle.stats().redials_skipped, 1);
        assert!(a_base.connections.is_empty());
    }

    #[test]
    fn with_dial_only_set_no_consumer_dials_another_key() {
        let (a, _) = shared_node();
        let (b, b_addr) = shared_node();
        let (c, c_addr) = shared_node();
        a.dial_only([b_addr.connection_key()].into_iter().collect());
        let (mut a_base, mut a_bft) = (Loop::new(&a, Consumer::Base), Loop::new(&a, Consumer::Bft));
        let (mut b_base, mut c_base) = (Loop::new(&b, Consumer::Base), Loop::new(&c, Consumer::Base));

        a_base.tick(NetworkThreadPush { initiate_connections: vec![b_addr.clone(), c_addr.clone()], ..Default::default() });
        a_bft.tick(NetworkThreadPush { initiate_connections: vec![c_addr.clone()], ..Default::default() });
        assert_eq!(a_base.handle.stats().dials_not_allowed, 2);
        until("the allowed connection", || {
            a_base.tick(NetworkThreadPush::default());
            b_base.tick(NetworkThreadPush::default());
            !a_base.connections.is_empty() && !b_base.connections.is_empty()
        });
        c_base.tick(NetworkThreadPush::default());
        assert!(c_base.connections.is_empty());
        assert_eq!(a_base.connections.len(), 1);
        assert_eq!(a_base.connections[0].0.connection_key(), b_addr.connection_key());
    }

    #[test]
    fn messages_for_an_unattached_consumer_are_dropped_and_counted() {
        let (a, _) = shared_node();
        let (b, b_addr) = shared_node();
        let (mut a_base, mut a_bft) = (Loop::new(&a, Consumer::Base), Loop::new(&a, Consumer::Bft));
        let mut b_base = Loop::new(&b, Consumer::Base); // b's tenderlink is not running
        let to_b = b_addr.connection_key();

        a_base.tick(NetworkThreadPush { initiate_connections: vec![b_addr.clone()], ..Default::default() });
        until("the connection", || {
            a_base.tick(NetworkThreadPush::default());
            a_bft.tick(NetworkThreadPush::default());
            b_base.tick(NetworkThreadPush::default());
            !a_bft.connections.is_empty() && !b_base.connections.is_empty()
        });
        a_bft.tick(NetworkThreadPush { send_unreliable: vec![(to_b, vec![0x81, 2])], ..Default::default() });
        a_base.tick(NetworkThreadPush { send_unreliable: vec![(to_b, vec![0x01, 1])], ..Default::default() });
        until("the base message", || {
            b_base.tick(NetworkThreadPush::default());
            !b_base.received.is_empty()
        });
        until("the BFT message to be dropped", || {
            b_base.tick(NetworkThreadPush::default());
            b_base.handle.stats().inbox_dropped_messages == 1
        });
        assert_eq!(b_base.received, vec![vec![0x01, 1]]);
    }

    #[test]
    fn a_stalled_consumers_inbox_stays_bounded_while_the_other_services() {
        let limits = TransportLimits { consumer_inbox_messages: 2, ..Default::default() };
        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b).unwrap();
        let port = free_port();
        let b_addr = STPAddress::from(Ipv6Addr::LOCALHOST, port, &key);
        let b = SharedTransport::with_limits(vec![key], port, None, (1_000_000, 512 * 1024, 32 << 20), limits);
        let (a, _) = shared_node();
        let (mut a_base, mut a_bft) = (Loop::new(&a, Consumer::Base), Loop::new(&a, Consumer::Bft));
        let (mut b_base, mut b_bft) = (Loop::new(&b, Consumer::Base), Loop::new(&b, Consumer::Bft));
        let to_b = b_addr.connection_key();

        a_base.tick(NetworkThreadPush { initiate_connections: vec![b_addr.clone()], ..Default::default() });
        until("the connection", || {
            a_base.tick(NetworkThreadPush::default());
            a_bft.tick(NetworkThreadPush::default());
            b_base.tick(NetworkThreadPush::default());
            !a_bft.connections.is_empty() && !b_base.connections.is_empty()
        });
        b_bft.tick(NetworkThreadPush::default());

        // b's tenderlink stalls; its base loop keeps servicing, and so drains STP for both.
        a_bft.tick(NetworkThreadPush { send_unreliable: (0..5).map(|i| (to_b, vec![0x81, i])).collect(), ..Default::default() });
        until("the BFT messages beyond the inbox to be dropped", || {
            b_base.tick(NetworkThreadPush::default());
            b_base.handle.stats().inbox_dropped_messages == 3
        });
        b_bft.tick(NetworkThreadPush::default());
        assert_eq!(b_bft.received.len(), 2);
        assert!(b_base.received.is_empty());
    }

    fn shared_node_with(limits: TransportLimits) -> (SharedTransport, STPAddress) {
        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b).unwrap();
        let port = free_port();
        let address = STPAddress::from(Ipv6Addr::LOCALHOST, port, &key);
        (SharedTransport::with_limits(vec![key], port, None, (1_000_000, 512 * 1024, 32 << 20), limits), address)
    }

    #[test]
    fn a_flooding_peer_fills_only_its_own_share_of_an_inbox() {
        let limits = TransportLimits { consumer_inbox_peer_messages: 3, ..Default::default() };
        let (b, b_addr) = shared_node_with(limits);
        let (flooder, _) = shared_node();
        let (honest, _) = shared_node();
        let (mut f_base, mut f_bft) = (Loop::new(&flooder, Consumer::Base), Loop::new(&flooder, Consumer::Bft));
        let (mut h_base, mut h_bft) = (Loop::new(&honest, Consumer::Base), Loop::new(&honest, Consumer::Bft));
        let (mut b_base, mut b_bft) = (Loop::new(&b, Consumer::Base), Loop::new(&b, Consumer::Bft));
        let to_b = b_addr.connection_key();

        f_base.tick(NetworkThreadPush { initiate_connections: vec![b_addr.clone()], ..Default::default() });
        h_base.tick(NetworkThreadPush { initiate_connections: vec![b_addr.clone()], ..Default::default() });
        until("both connections", || {
            for l in [&mut f_base, &mut f_bft, &mut h_base, &mut h_bft] {
                l.tick(NetworkThreadPush::default());
            }
            b_base.tick(NetworkThreadPush::default());
            !f_bft.connections.is_empty() && !h_bft.connections.is_empty() && b_base.connections.len() == 2
        });
        b_bft.tick(NetworkThreadPush::default());

        // b's tenderlink stalls while its base loop drains STP for both.
        f_bft.tick(NetworkThreadPush { send_unreliable: (0..10).map(|i| (to_b, vec![0x81, i])).collect(), ..Default::default() });
        h_bft.tick(NetworkThreadPush { send_unreliable: vec![(to_b, vec![0x81, 100])], ..Default::default() });
        until("the flood past the flooder's share to be dropped", || {
            b_base.tick(NetworkThreadPush::default());
            b_base.handle.stats().inbox_dropped_messages == 7
        });
        until("the honest message", || {
            b_base.tick(NetworkThreadPush::default());
            b_bft.tick(NetworkThreadPush::default());
            b_bft.received.contains(&vec![0x81, 100])
        });
        assert_eq!(b_bft.received.len(), 4);
    }

    #[test]
    fn one_finalizer_status_reclaims_untrusted_bft_inbox_capacity_only_on_its_session() {
        let limits = TransportLimits {
            consumer_inbox_messages: 1,
            consumer_inbox_peer_messages: 1,
            ..Default::default()
        };
        let busy_key = new_keypair_from_connect_magic1(
            CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
        )
        .unwrap();
        let honest_key = new_keypair_from_connect_magic1(
            CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
        )
        .unwrap();
        let busy_address = STPAddress::from(Ipv6Addr::LOCALHOST, 40_101, &busy_key);
        let honest_address = STPAddress::from(Ipv6Addr::LOCALHOST, 40_102, &honest_key);
        assert_ne!(busy_address.connection_key(), honest_address.connection_key());
        let busy = busy_address.connection_key();
        let honest = honest_address.connection_key();
        let now = Instant::now();
        for (busy_tier, incoming_tier, incoming_session, valid_status, admitted) in [
            (PeerTier::Other, PeerTier::CurrentRoster, [2; 64], true, true),
            (PeerTier::CurrentRoster, PeerTier::CurrentRoster, [2; 64], true, false),
            (PeerTier::Other, PeerTier::CurrentRoster, [3; 64], true, false),
            (PeerTier::Other, PeerTier::CurrentRoster, [2; 64], false, false),
            (PeerTier::Other, PeerTier::NextRoster, [2; 64], true, false),
        ] {
            let (mut handle, _) = NetworkThreadHandle::new_unstarted(
                vec![new_keypair_from_connect_magic1(
                    CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
                ).unwrap()],
                0,
                None,
                (1_000_000, 512 * 1024, 32 << 20),
                limits.clone(),
            );
            for (peer, address, tier) in [
                (busy, busy_address.clone(), busy_tier),
                (honest, honest_address.clone(), incoming_tier),
            ] {
                handle.peers.insert(peer, PeerState {
                    address,
                    handshake_hash: [2; 64],
                    connected_at: now,
                    admitted_at: now,
                    outboxes: Default::default(),
                    closing: false,
                    inbound: true,
                    tier,
                    reconnecting: false,
                });
            }
            let mut hub = Hub {
                handle,
                consumers: Default::default(),
                redial: HashMap::new(),
                lock_times: Default::default(),
                dial_only: None,
            };
            hub.consumers[Consumer::Bft as usize].attached = true;
            let mut status = vec![0; crate::engine::wire::STATUS_BYTES];
            status[0] = crate::engine::wire::STATUS_TAG;
            status[1] = crate::engine::wire::VERSION;
            if !valid_status {
                status.pop();
            }
            let received = VecDeque::from([
                (busy, [2; 64], vec![crate::engine::wire::HELLO_TAG, crate::engine::wire::VERSION]),
                (honest, incoming_session, status.clone()),
            ]);
            hub.route(received);
            let inbox = &hub.consumers[Consumer::Bft as usize];
            assert_eq!(inbox.inbox.len(), 1);
            assert_eq!(inbox.inbox.front().unwrap().0, if admitted { honest } else { busy });
            assert_eq!(inbox.inbox_bytes, if admitted { status.len() } else { 2 });
            assert_eq!(hub.handle.stats.inbox_dropped_messages, 1);
        }
    }

    #[test]
    fn inbound_connections_past_the_cap_are_closed() {
        let limits = TransportLimits { max_inbound_connections: 1, ..Default::default() };
        let (b, b_addr) = shared_node_with(limits);
        let mut b_base = Loop::new(&b, Consumer::Base);
        let (first, _) = shared_node();
        let (second, _) = shared_node();
        let mut first_base = Loop::new(&first, Consumer::Base);
        let mut second_base = Loop::new(&second, Consumer::Base);

        first_base.tick(NetworkThreadPush { initiate_connections: vec![b_addr.clone()], ..Default::default() });
        until("the first connection", || {
            first_base.tick(NetworkThreadPush::default());
            b_base.tick(NetworkThreadPush::default());
            b_base.connections.len() == 1
        });
        second_base.tick(NetworkThreadPush { initiate_connections: vec![b_addr.clone()], ..Default::default() });
        until("the second to be refused", || {
            second_base.tick(NetworkThreadPush::default());
            b_base.tick(NetworkThreadPush::default());
            b_base.handle.stats().inbound_refused == 1
        });
        assert_eq!(b_base.connections.len(), 1);
    }

    #[test]
    fn a_consumer_attached_late_does_not_kill_what_it_was_never_handed() {
        let (a, _) = shared_node();
        let (b, b_addr) = shared_node();
        let mut a_base = Loop::new(&a, Consumer::Base);
        let mut b_base = Loop::new(&b, Consumer::Base);
        a_base.tick(NetworkThreadPush { initiate_connections: vec![b_addr.clone()], ..Default::default() });
        until("the connection", || {
            a_base.tick(NetworkThreadPush::default());
            b_base.tick(NetworkThreadPush::default());
            !a_base.connections.is_empty() && !b_base.connections.is_empty()
        });

        // Tenderlink starts later: its first service lists nothing, which is no kill.
        let mut a_bft = Loop::new(&a, Consumer::Bft);
        a_bft.tick(NetworkThreadPush::default());
        a_base.tick(NetworkThreadPush::default());
        assert_eq!(a_bft.connections.len(), 1);
        assert_eq!(a_base.connections.len(), 1);
        assert_eq!(a_base.handle.stats().kills, 0);
    }

    /// A message that arrived on a session since replaced never reaches a consumer, whether it
    /// came in the same drain as the replacement or sat in another consumer's inbox meanwhile.
    /// Regression: STP replaces every session at once when the host network changes, and
    /// tenderlink checked an old session's ID hello against the new hash and killed the peer.
    #[test]
    fn messages_from_a_replaced_session_never_reach_a_consumer() {
        use shielded_transport_pigeon::pump::DisconnectReason;

        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b).unwrap();
        let address = STPAddress::from(Ipv6Addr::LOCALHOST, free_port(), &key);
        let peer = address.connection_key();
        let (mut a, _pump) = NetworkThreadHandle::new_unstarted(
            vec![key], free_port(), None, (1_000_000, 512 * 1024, 32 << 20), TransportLimits::default(),
        );
        let now = Instant::now();
        let connected = |hash| Event::Connected { peer, address: address.clone(), handshake_hash: hash, magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK };
        let replaced = || Event::Disconnected { peer, reason: DisconnectReason::Replaced };

        // One drain: a message on the old session, the replacement, a message on the new one.
        let mut received = SessionMessages::new();
        a.connecting.insert(peer, now);
        a.handle_event(connected([1; 64]), &mut received, now);
        a.handle_event(Event::Message { peer, data: vec![0x81, 1] }, &mut received, now);
        a.handle_event(replaced(), &mut received, now);
        a.handle_event(connected([2; 64]), &mut received, now);
        a.handle_event(Event::Message { peer, data: vec![0x81, 2] }, &mut received, now);
        let current = vec![(address.clone(), [2; 64])];
        assert_eq!(a.current_session_messages(&current, received), VecDeque::from([(peer, vec![0x81, 2])]));
        assert_eq!(a.stats.stale_session_messages, 1);

        // Across consumers: a BFT message queued on session 2 while the base consumer serviced,
        // then session 2 is replaced before tenderlink services.
        let mut hub = Hub {
            handle: a,
            consumers: Default::default(),
            redial: HashMap::new(),
            lock_times: Default::default(),
            dial_only: None,
        };
        hub.consumers[Consumer::Bft as usize].attached = true;
        hub.consumers[Consumer::Bft as usize].inbox.push_back((peer, [2; 64], vec![0x81, 3]));
        let mut ignored = SessionMessages::new();
        hub.handle.handle_event(replaced(), &mut ignored, now);
        hub.handle.handle_event(connected([3; 64]), &mut ignored, now);
        let pull = hub.service(Consumer::Bft, NetworkThreadPush::default());
        assert_eq!(pull.current_connections, vec![(address, [3; 64])]);
        assert!(pull.received_unreliable_messages.is_empty());
        assert_eq!(hub.handle.stats.stale_session_messages, 2);
    }

    /// A consumer's sends are for the sessions it was last handed: one made before it saw a
    /// replacement is not queued on the new session. Regression: tenderlink's ID hello, signed
    /// over the old hash, went out on the new session and failed there, and the peer killed us.
    #[test]
    fn sends_made_for_a_replaced_session_are_not_queued_on_its_successor() {
        use shielded_transport_pigeon::pump::DisconnectReason;

        let key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b).unwrap();
        let address = STPAddress::from(Ipv6Addr::LOCALHOST, free_port(), &key);
        let peer = address.connection_key();
        let (mut a, _pump) = NetworkThreadHandle::new_unstarted(
            vec![key], free_port(), None, (1_000_000, 512 * 1024, 32 << 20), TransportLimits::default(),
        );
        let now = Instant::now();
        let connected = |hash| Event::Connected { peer, address: address.clone(), handshake_hash: hash, magic2: shielded_transport_pigeon::stp::MAGIC2_APP_CROSSLINK };
        let mut ignored = SessionMessages::new();
        a.connecting.insert(peer, now);
        a.handle_event(connected([1; 64]), &mut ignored, now);
        let mut hub = Hub {
            handle: a,
            consumers: Default::default(),
            redial: HashMap::new(),
            lock_times: Default::default(),
            dial_only: None,
        };
        hub.consumers[Consumer::Base as usize].attached = true;
        hub.consumers[Consumer::Base as usize].offered.insert(peer, [1; 64]);

        // Replaced while the consumer still knows only session 1; its send is for session 1.
        hub.handle.handle_event(Event::Disconnected { peer, reason: DisconnectReason::Replaced }, &mut ignored, now);
        hub.handle.handle_event(connected([2; 64]), &mut ignored, now);
        let pull = hub.service(Consumer::Base, NetworkThreadPush {
            wanted_connections: vec![(address.clone(), [1; 64])],
            send_unreliable: vec![(peer, vec![0x01, 1])],
            ..Default::default()
        });
        assert_eq!(pull.current_connections, vec![(address.clone(), [2; 64])]);
        assert_eq!(hub.handle.stats.stale_session_sends, 1);
        assert_eq!(hub.handle.peers[&peer].outboxes[Channel::Control as usize].messages.len(), 0);

        // Having been handed session 2, its sends go out.
        hub.service(Consumer::Base, NetworkThreadPush {
            wanted_connections: vec![(address, [2; 64])],
            send_unreliable: vec![(peer, vec![0x01, 2])],
            ..Default::default()
        });
        assert_eq!(hub.handle.stats.stale_session_sends, 1);
        assert_eq!(hub.handle.stats.send_to_unknown_peer_dropped, 0);
        assert_eq!(hub.handle.stats.kills, 0);
    }

    /// A message that arrives while its consumer is not servicing wakes that consumer, and only
    /// it; the message is then in what its next service returns.
    #[test]
    fn a_message_arriving_between_services_wakes_its_consumer() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let (a, a_addr) = shared_node();
        let (b, _) = shared_node();
        let base_wakes = Arc::new(AtomicUsize::new(0));
        let bft_wakes = Arc::new(AtomicUsize::new(0));
        let counter = |n: &Arc<AtomicUsize>| -> Waker {
            let n = Arc::clone(n);
            Arc::new(move || {
                n.fetch_add(1, Ordering::SeqCst);
            })
        };
        let mut a_base = Loop {
            handle: a.attach_with_waker(Consumer::Base, counter(&base_wakes)),
            connections: Vec::new(),
            received: Vec::new(),
        };
        let _a_bft = a.attach_with_waker(Consumer::Bft, counter(&bft_wakes));
        let mut b_base = Loop::new(&b, Consumer::Base);
        b_base.tick(NetworkThreadPush { initiate_connections: vec![a_addr.clone()], ..Default::default() });
        until("the connection", || {
            a_base.tick(NetworkThreadPush::default());
            b_base.tick(NetworkThreadPush::default());
            !a_base.connections.is_empty() && !b_base.connections.is_empty()
        });

        let before = base_wakes.load(Ordering::SeqCst);
        b_base.tick(NetworkThreadPush { send_unreliable: vec![(a_addr.connection_key(), vec![0x01, 7])], ..Default::default() });
        until("A's base consumer to be woken, without servicing", || {
            b_base.tick(NetworkThreadPush::default());
            base_wakes.load(Ordering::SeqCst) > before
        });
        assert_eq!(bft_wakes.load(Ordering::SeqCst), 0, "the message was not the BFT consumer's");
        a_base.tick(NetworkThreadPush::default());
        assert_eq!(a_base.received, vec![vec![0x01, 7]], "the woken service has the message");
    }

    /// The dispatch thread holds the hub only weakly: dropping the transport and its handles frees
    /// it (and the consumers' wakers with it) at once.
    #[test]
    fn dropping_a_shared_transport_frees_it_despite_its_dispatch_thread() {
        let (a, _) = shared_node();
        let waker: Waker = Arc::new(|| {});
        let handle = a.attach_with_waker(Consumer::Base, Arc::clone(&waker));
        assert_eq!(Arc::strong_count(&waker), 2);
        drop(handle);
        drop(a);
        assert_eq!(Arc::strong_count(&waker), 1, "the hub was freed");
    }

    /// A peer that dies without closing (STP has no close frame) and comes back on the same key
    /// and port is a new session under the same key: the survivor's consumers see a new hash
    /// (the restarted side's), nobody is killed, and messages flow both ways at once. Regression
    /// cover for restarts: before STP's session replacement a restarted peer was ignored for
    /// 120 s, and tenderlink, keeping the old hash, then killed the new session.
    #[test]
    fn a_peer_restarted_on_the_same_key_and_port_is_a_new_session_not_a_kill() {
        let (a, a_addr) = shared_node();
        let b_key = new_keypair_from_connect_magic1(CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b).unwrap();
        let b_port = free_port();
        let to_b = STPAddress::from(Ipv6Addr::LOCALHOST, b_port, &b_key).connection_key();
        // The expected connection key includes ::1. A wildcard socket can select
        // a different source address on a host with multiple IPv6 interfaces.
        let new_b = || SharedTransport::with_bind_ip(
            vec![b_key.clone()], b_port, None, (1_000_000, 512 * 1024, 32 << 20),
            TransportLimits::default(), Ipv6Addr::LOCALHOST.into(),
        );
        let mut a_base = Loop::new(&a, Consumer::Base);
        let hash_at_a = |a_base: &Loop| a_base.connections.iter().find(|(addr, _)| addr.connection_key() == to_b).map(|(_, hash)| *hash);

        let b = new_b();
        let mut b_base = Loop::new(&b, Consumer::Base);
        b_base.tick(NetworkThreadPush { initiate_connections: vec![a_addr.clone()], ..Default::default() });
        until("the first session", || {
            a_base.tick(NetworkThreadPush::default());
            b_base.tick(NetworkThreadPush::default());
            hash_at_a(&a_base).is_some() && !b_base.connections.is_empty()
        });
        let first = hash_at_a(&a_base).unwrap();

        // B dies without a word, and restarts on the same key and port.
        drop(b_base);
        drop(b);
        let b = new_b();
        let mut b_base = Loop::new(&b, Consumer::Base);
        b_base.tick(NetworkThreadPush { initiate_connections: vec![a_addr.clone()], ..Default::default() });
        until("A to see B's new session", || {
            a_base.tick(NetworkThreadPush::default());
            b_base.tick(NetworkThreadPush::default());
            let b_hash = b_base.connections.first().map(|(_, hash)| *hash);
            hash_at_a(&a_base).is_some_and(|hash| hash != first && Some(hash) == b_hash)
        });
        assert_eq!(a_base.handle.stats().kills, 0);
        assert_eq!(b_base.handle.stats().kills, 0);

        a_base.tick(NetworkThreadPush { send_unreliable: vec![(to_b, vec![0x01, 1])], ..Default::default() });
        b_base.tick(NetworkThreadPush { send_unreliable: vec![(a_addr.connection_key(), vec![0x01, 2])], ..Default::default() });
        until("a message each way over the new session", || {
            a_base.tick(NetworkThreadPush::default());
            b_base.tick(NetworkThreadPush::default());
            a_base.received.contains(&vec![0x01, 2]) && b_base.received.contains(&vec![0x01, 1])
        });
    }

    #[test]
    fn a_replaced_handle_services_nothing_and_does_not_detach_its_successor() {
        let (a, _) = shared_node();
        let mut first = a.attach(Consumer::Bft);
        let mut second = a.attach(Consumer::Bft);
        assert!(first.service(NetworkThreadPush::default()).is_none());
        drop(first);
        assert!(second.service(NetworkThreadPush::default()).is_some());
        assert!(lock(&a.0).consumers[Consumer::Bft as usize].attached);
    }

    fn fuzz_rng() -> (u64, rand_chacha::ChaCha20Rng) {
        use rand::{RngCore, SeedableRng};
        // Every run draws a fresh seed (set CROSSLINK_FUZZ_SEED to replay one).
        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        (seed, rand_chacha::ChaCha20Rng::seed_from_u64(seed))
    }

    fn log_uniform(rng: &mut impl rand::Rng, lo: u64, hi: u64) -> u64 {
        let x = rng.random_range((lo as f64).ln()..=(hi as f64).ln()).exp() as u64;
        x.clamp(lo, hi)
    }

    /// Drives the bucket with random rates, message sizes, clock steps and unlimited traffic, and
    /// checks: bulk never waits while there is credit; bulk sent over any span of steps is at most
    /// a full bucket, the rate times the span, and one message; a bulk backlog that never runs dry
    /// gets at least the rate less what unlimited traffic took; debt stays bounded.
    #[test]
    fn fuzz_upload_limiter() {
        use rand::Rng;
        let (seed, mut rng) = fuzz_rng();
        let (mut capped_cases, mut saturated_cases, mut debt_floor_hits) = (0, 0, 0);
        for case in 0..200 {
            let rate = if rng.random_bool(0.05) { 0 } else { log_uniform(&mut rng, 1, 100_000_000) };
            // A saturated step sends a quarter second of the rate; messages at least 1/1000 of
            // the rate keep that to about a thousand.
            let max_msg = log_uniform(&mut rng, (rate / 1000).clamp(1, MAX_MESSAGE_SIZE as u64), MAX_MESSAGE_SIZE as u64) as usize;
            // With no cap a backlog never runs dry, so it is not fed without end.
            let saturated = rate > 0 && rng.random_bool(0.5);
            let max_step_ns: u64 = if saturated || rng.random_bool(0.5) { 250_000_000 } else { 3_000_000_000 };
            let exempt_p = [0.0, 0.05, 0.3, 0.9][rng.random_range(0..4)];
            let exempt_max = log_uniform(&mut rng, 1, MAX_MESSAGE_SIZE as u64) as usize;
            let steps = rng.random_range(1..400);
            let ctx = format!("seed {seed} case {case} rate {rate} max_msg {max_msg} saturated {saturated} exempt_p {exempt_p}");

            let base = Instant::now();
            // Upload floors the debt unheld traffic runs up; download charges it in full.
            let floored = rng.random_bool(0.5);
            let ctx = format!("{ctx} floored {floored}");
            let mut lim = ByteLimiter::new(rate);
            let (mut t_ns, mut backlog) = (0u64, VecDeque::<usize>::new());
            let (mut times, mut bulk_prefix) = (Vec::new(), vec![0i128]);
            let mut exempt_total = 0i128;
            for _ in 0..steps {
                t_ns += if rng.random_bool(0.1) { 0 } else { rng.random_range(0..=max_step_ns) };
                lim.refill(base + Duration::from_nanos(t_ns));
                assert!(lim.credit <= lim.burst(), "{ctx}");
                while rng.random_bool(exempt_p) {
                    let len = rng.random_range(1..=exempt_max);
                    let before = lim.credit;
                    if floored {
                        lim.charge_floored(len);
                        debt_floor_hits += (rate > 0 && lim.credit > before - len as i128 * NANOS_PER_SECOND) as u32;
                    } else {
                        lim.charge(len);
                        assert!(rate == 0 || lim.credit == before - len as i128 * NANOS_PER_SECOND, "{ctx}");
                    }
                    exempt_total += len as i128;
                }
                if !saturated {
                    for _ in 0..rng.random_range(0..3) {
                        backlog.push_back(rng.random_range(1..=max_msg));
                    }
                }
                let mut sent = 0i128;
                loop {
                    while let Some(&len) = backlog.front() {
                        if !lim.may_go() {
                            break;
                        }
                        backlog.pop_front();
                        lim.charge(len);
                        sent += len as i128;
                    }
                    if saturated && backlog.is_empty() {
                        backlog.push_back(rng.random_range(1..=max_msg));
                        continue;
                    }
                    break;
                }
                assert!(backlog.is_empty() || !lim.may_go(), "bulk waited with credit: {ctx}");
                let floor = (rate as i128).max(max_msg as i128) * NANOS_PER_SECOND;
                assert!(!floored || lim.credit >= -floor, "unbounded debt {}: {ctx}", lim.credit);
                times.push(t_ns as i128);
                bulk_prefix.push(bulk_prefix.last().unwrap() + sent);
            }
            if rate == 0 {
                continue;
            }
            capped_cases += 1;
            let r = rate as i128;
            let slack = lim.burst() + max_msg as i128 * NANOS_PER_SECOND;
            for i in 0..times.len() {
                for j in i..times.len() {
                    let sent = (bulk_prefix[j + 1] - bulk_prefix[i]) * NANOS_PER_SECOND;
                    assert!(sent <= slack + r * (times[j] - times[i]), "over the cap in steps {i}..={j}: {ctx}");
                }
            }
            if saturated {
                saturated_cases += 1;
                let span = times.last().unwrap() - times[0];
                let sent = *bulk_prefix.last().unwrap() * NANOS_PER_SECOND;
                assert!(sent >= lim.burst() + r * span - exempt_total * NANOS_PER_SECOND, "under the cap while saturated: {ctx}");
            }
        }
        assert!(capped_cases > 100 && saturated_cases > 40 && debt_floor_hits > 0,
            "campaign missed paths: capped {capped_cases} saturated {saturated_cases} floor {debt_floor_hits}");
    }

    /// Over loopback, a random cap holds a bulk sender to it within the bucket's slack, and a
    /// BFT message sent while bulk is held back still arrives at once.
    #[test]
    fn upload_cap_holds_bulk_over_loopback_and_lets_bft_through() {
        use rand::Rng;
        let (seed, mut rng) = fuzz_rng();
        let rate = rng.random_range(200_000..=1_000_000u64);
        let msg = rng.random_range(1_000..=128_000usize);
        let ctx = format!("seed {seed} rate {rate} msg {msg}");
        let limits = TransportLimits { max_upload_bytes_per_second: rate, ..Default::default() };
        let (mut a, mut b, to_b, _) = connect_pair(limits);

        let started = Instant::now();
        let run = Duration::from_millis(2000);
        let (mut received, mut vote_sent_at, mut vote_latency) = (0u64, None, None);
        let mut push = NetworkThreadPush::default();
        while started.elapsed() < run {
            while a.send_budget(to_b, Channel::Bulk) >= msg as u64 + (1 << 20) {
                push.send_bulk.push((to_b, vec![0xb0; msg]));
                let pa = a.service(std::mem::take(&mut push));
                push.wanted_connections = pa.current_connections;
            }
            if vote_sent_at.is_none() && started.elapsed() > run / 2 {
                push.send_bft_live.push((to_b, vec![0x81, 1, 2, 3]));
                vote_sent_at = Some(Instant::now());
            }
            let pa = a.service(std::mem::take(&mut push));
            push.wanted_connections = pa.current_connections;
            for (_, m) in b.service(NetworkThreadPush::default()).received_unreliable_messages {
                if m[0] == 0x81 {
                    vote_latency = Some(vote_sent_at.unwrap().elapsed());
                } else {
                    received += m.len() as u64;
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let elapsed = started.elapsed().as_secs_f64();
        let ceiling = rate as f64 * (elapsed + 0.25) + msg as f64;
        assert!((received as f64) <= ceiling, "received {received} over ceiling {ceiling}: {ctx}");
        assert!((received as f64) >= 0.6 * rate as f64 * elapsed, "received only {received} in {elapsed:.2}s: {ctx}");
        assert!(a.send_backlog_bytes(to_b, Channel::Bulk).unwrap() > 0, "bulk was never held: {ctx}");
        let latency = vote_latency.unwrap_or_else(|| panic!("vote never arrived: {ctx}"));
        assert!(latency < Duration::from_millis(300), "vote waited {latency:?} behind held bulk: {ctx}");
    }

    /// A receiver that asks for data only while `may_download` holds, with at most two answers
    /// in flight as the sync loop has, gets data at about its random cap and not more.
    #[test]
    fn download_cap_holds_a_requester_over_loopback() {
        use rand::Rng;
        let (seed, mut rng) = fuzz_rng();
        let rate = rng.random_range(200_000..=1_000_000u64);
        let msg = rng.random_range(1_000..=128_000usize);
        let in_flight_max = 2;
        let ctx = format!("seed {seed} rate {rate} msg {msg}");
        let limits = TransportLimits { max_download_bytes_per_second: rate, ..Default::default() };
        let (mut a, mut b, to_b, _) = connect_pair(limits);

        let started = Instant::now();
        let run = Duration::from_millis(2000);
        let (mut received, mut asked, mut answered) = (0u64, 0usize, 0usize);
        let (mut push_a, mut push_b) = (NetworkThreadPush::default(), NetworkThreadPush::default());
        while started.elapsed() < run {
            if asked - answered < in_flight_max && b.may_download() {
                push_a.send_bulk.push((to_b, vec![0xb0; msg]));
                asked += 1;
            }
            let pa = a.service(std::mem::take(&mut push_a));
            push_a.wanted_connections = pa.current_connections;
            let pb = b.service(std::mem::take(&mut push_b));
            push_b.wanted_connections = pb.current_connections;
            for (_, m) in pb.received_unreliable_messages {
                received += m.len() as u64;
                answered += 1;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let elapsed = started.elapsed().as_secs_f64();
        let ceiling = rate as f64 * (elapsed + 0.25) + (in_flight_max * msg) as f64;
        assert!((received as f64) <= ceiling, "received {received} over ceiling {ceiling}: {ctx}");
        assert!((received as f64) >= 0.6 * rate as f64 * elapsed, "received only {received} in {elapsed:.2}s: {ctx}");
    }
}
