use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use rand::seq::{IteratorRandom, SliceRandom};
use rand::RngExt;
use static_assertions::const_assert;
use tenderlink::stp::{
    max_single_datagram_message_size, CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
    ConnectionKey, STPAddress,
};
use tenderlink::transport::{address_group, address_prefix};
use tenderlink::{SliceRead, STP_ADDRESS_MEMORY_SIZE, STP_ADDRESS_SERIALIZED_SIZE};

use crate::protocol::{
    address_list_packet, read_address_list, try_hole_punch, want_hole_punch, HelloSessions,
    PACKET_TYPE_PEER_ADDRESS_LIST, PACKET_TYPE_TRY_HOLE_PUNCH, PACKET_TYPE_WANT_HOLE_PUNCH,
};

/// STP 2.0 selector (`-fCmrBqp`). The handshake rejects older selectors,
/// so `initial_peer` upgrades configured addresses before dialing.
pub const CRYPTO_MAGIC: u64 = CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b;

/// Earlier Noise IK selectors for X25519 keys. Zebra v16 and v17 generated
/// STP 0.x addresses (`1fgEw5Nx`). STP 1.x used `11Q8bpGo`. The seed alone
/// determines the key, so upgrading the selector preserves peer identity.
const OLD_CRYPTO_MAGIC1S: [u64; 2] = [0x7193_c304_f8d5, 0xa891_6e3c_54d7];

/// What startup does with one `network_initial_peers` entry.
#[derive(Debug, PartialEq)]
pub enum InitialPeer {
    /// Dial this address with its current selector.
    Dial(STPAddress),
    /// Dial the same peer with the current handshake selector.
    Updated(STPAddress),
    /// Not dialled, and why.
    Skipped(String),
}

/// Parse a seed address and migrate older selectors for the same handshake.
pub fn initial_peer(peer_str: &str) -> InitialPeer {
    let Some(mut address) = STPAddress::parse(peer_str) else {
        return InitialPeer::Skipped("not an STP address".to_string());
    };
    if address.magic1 == CRYPTO_MAGIC {
        return InitialPeer::Dial(address);
    }
    if OLD_CRYPTO_MAGIC1S.contains(&address.magic1) {
        address.magic1 = CRYPTO_MAGIC;
        return InitialPeer::Updated(address);
    }
    InitialPeer::Skipped(format!(
        "its selector {} ({}) is not this node's {} ({})",
        tenderlink::stp::b64(&address.magic1.to_le_bytes()[..6]),
        tenderlink::stp::crypto_string_from_connect_magic1(address.magic1).unwrap_or("unknown"),
        tenderlink::stp::b64(&CRYPTO_MAGIC.to_le_bytes()[..6]),
        tenderlink::stp::crypto_string_from_connect_magic1(CRYPTO_MAGIC).unwrap_or("unknown"),
    ))
}

/// Number of prefix buckets for recently heard peers.
pub const MAX_RECENT_BUCKETS: usize = 2048;
/// Maximum number of recent addresses in one bucket.
pub const MAX_PEERS_PER_BUCKET: usize = 128;

/// Number of sender-prefix buckets for gossiped addresses.
pub const MAX_SENDER_BUCKETS: usize = 1024;
/// Eviction threshold for one sender bucket.
pub const MAX_ADDRESSES_PER_SENDER: usize = 64;

/// Estimated maximum payload size of the recent address map in bytes.
pub const MAX_RECENT_ADDRESS_MAP_STORAGE_SIZE: usize =
    MAX_RECENT_BUCKETS * MAX_PEERS_PER_BUCKET * (STP_ADDRESS_MEMORY_SIZE + RECENT_ADDRESS_SIZE);
/// Estimated maximum address payload size of the gossiped address map in bytes.
pub const MAX_ALLEGED_ADDRESS_MAP_STORAGE_SIZE: usize =
    MAX_SENDER_BUCKETS * MAX_ADDRESSES_PER_SENDER * STP_ADDRESS_MEMORY_SIZE;

const ONE_MEGABYTE: usize = 1024 * 1024;

const_assert!(
    64 * ONE_MEGABYTE > MAX_RECENT_ADDRESS_MAP_STORAGE_SIZE + MAX_ALLEGED_ADDRESS_MAP_STORAGE_SIZE
);

/// Last reception time and failure count of a recently heard peer.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RecentPeerAddress {
    recv_time_ns: u64,
    failure_count: u32, // @Todo: Implement this counter!
}
const RECENT_ADDRESS_SIZE: usize =
    8 /* recv_time_ns */ +
    4 /* failure_count */;

/// Bucket addresses by IP prefix (an IPv4 /16 or an IPv6 /32) and handshake selector to diversify
/// peer selection.
pub fn address_bucket(local_secret: u64, address: &STPAddress) -> usize {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&local_secret.to_le_bytes());

    hasher.update(&address_prefix(address.ip).to_le_bytes());
    hasher.update(&address.magic1.to_le_bytes());
    let hash = hasher.finalize();

    usize::from_le_bytes(hash.as_bytes()[..8].try_into().unwrap())
}

/// Whether the connection was selected from our own recent address table.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PeerOrigin {
    /// Inbound or reached through unconfirmed gossip.
    #[default]
    Unsolicited,
    /// Dialled from a diversified set of previously heard addresses.
    Selected,
}

const JUMBO_FRAG_SIZE: usize = max_single_datagram_message_size(CRYPTO_MAGIC).unwrap();
const MAX_PEERS_TO_CONNECT_PER_ATTEMPT: usize = 2;
/// Addresses in one address group that the relays in one address group may have us dial within
/// [`HOLE_PUNCH_WINDOW`], so a peer that asks under many keys and ports does not use up the turns of
/// the others that its relay introduces. A relay is any peer that passes a hole punch request on.
/// Each group of relays has its own turns, or one could keep us from every peer in a group it picks.
const MAX_HOLE_PUNCHES_PER_TARGET_GROUP: usize = 4;
/// Addresses that the relays in one address group may have us dial within [`HOLE_PUNCH_WINDOW`]. A
/// relay can make them up, and each waits for one of the places that our own dials need. A dial
/// waits no longer than the window, so at most twice as many wait at once, of the 256 that can.
const MAX_HOLE_PUNCHES_PER_RELAY_GROUP: usize = 32;
const HOLE_PUNCH_WINDOW: Duration = Duration::from_secs(60);
const RECENT_ADDRESS_TTL_NS: u64 = 10 * 60 * 1_000_000_000;
const_assert!(MAX_RECENT_BUCKETS.is_power_of_two());
const_assert!(MAX_SENDER_BUCKETS.is_power_of_two());

type Connection = (STPAddress, [u8; 64]);

/// An instruction from peer discovery for the caller's transport.
pub enum PeerAction {
    /// Ask the transport to initiate a connection.
    Dial(STPAddress),
    /// Queue a control packet for the given connection.
    SendControl(ConnectionKey, Vec<u8>),
}

/// A dial that a hole punch message had us make.
struct HolePunch {
    target: STPAddress,
    /// The relay's address group, or its own address if it is in none.
    relay_group: u128,
    at: Instant,
}

/// Discovery and session state for the Crosslink peer protocol.
///
/// The caller supplies time, randomness, and the connection snapshot. It applies the resulting
/// actions to the transport and reports accepted messages and disconnected peers back here.
pub struct PeerManager {
    trace: Option<network_trace::SeedTrace>,
    durable: Option<LiveRecords>,
    local_address: STPAddress,
    seeds: Vec<STPAddress>,
    address_secret: u64,
    recent: HashMap<u16, HashMap<STPAddress, RecentPeerAddress>>,
    // Bucketed by sender. The latest sender can relay a hole-punch request for the address.
    alleged: HashMap<u16, HashMap<STPAddress, ConnectionKey>>,
    // The second extra request alternates only when both tables can use it.
    gossip_turn: bool,
    pending_selected: HashMap<ConnectionKey, (STPAddress, Instant)>,
    recent_hole_punches: Vec<HolePunch>,
    hello_sessions: HelloSessions,
}

struct LiveRecords {
    records: crate::records::Records,
    path: Option<std::path::PathBuf>,
    now: u64,
    recovery: bool,
    ordinary_target: usize,
    ordinary_outbound: Vec<[u8; 32]>,
    // Only observed discovery statements, not inferred from shared prefixes.
    provenance: HashMap<[u8; 32], [u8; 32]>,
    provenance_inflight: HashMap<[u8; 32], Instant>,
}

fn identity(address: &STPAddress) -> Option<[u8; 32]> {
    (address.magic1 == CRYPTO_MAGIC)
        .then(|| address.key.as_slice().try_into().ok())
        .flatten()
}

fn record_address(record: &crate::records::Record) -> STPAddress {
    let ip = match record.endpoint.ip() {
        std::net::IpAddr::V4(ip) => ip.to_ipv6_mapped(),
        std::net::IpAddr::V6(ip) => ip,
    };
    STPAddress {
        ip,
        port: record.endpoint.port(),
        magic1: CRYPTO_MAGIC,
        key: record.identity.to_vec(),
    }
}

impl PeerManager {
    /// Start with configured seeds and empty discovery tables.
    pub fn new(local_address: STPAddress, seeds: Vec<STPAddress>, address_secret: u64) -> Self {
        Self {
            trace: None,
            durable: None,
            local_address,
            seeds,
            address_secret,
            recent: HashMap::new(),
            alleged: HashMap::new(),
            gossip_turn: false,
            pending_selected: HashMap::new(),
            recent_hole_punches: Vec::new(),
            hello_sessions: HelloSessions::default(),
        }
    }

    /// Opt in to local durable dial hints. Malformed checkpoints fail closed.
    /// Loading does not authenticate any peer. A missing checkpoint starts empty.
    pub fn enable_records(
        &mut self,
        path: std::path::PathBuf,
        config: crate::records::Config,
        now: u64,
    ) -> std::io::Result<()> {
        let seeds: Vec<_> = self.seeds.iter().filter_map(identity).collect();
        let records = match crate::record_file::load(&path, config.clone(), &seeds, now) {
            Ok(records) => records,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let mut records =
                    crate::records::Records::new(config).map_err(std::io::Error::other)?;
                records.set_seeds(seeds).map_err(std::io::Error::other)?;
                records
            }
            Err(error) => return Err(error),
        };
        self.durable = Some(LiveRecords {
            records,
            path: Some(path),
            now,
            recovery: false,
            ordinary_target: 8,
            ordinary_outbound: Vec::new(),
            provenance: HashMap::new(),
            provenance_inflight: HashMap::new(),
        });
        Ok(())
    }

    /// Opt in without disk state, for ephemeral deployments.
    pub fn enable_memory_records(
        &mut self,
        config: crate::records::Config,
        now: u64,
    ) -> Result<(), &'static str> {
        let mut records = crate::records::Records::new(config)?;
        records.set_seeds(self.seeds.iter().filter_map(identity))?;
        self.durable = Some(LiveRecords {
            records,
            path: None,
            now,
            recovery: false,
            ordinary_target: 8,
            ordinary_outbound: Vec::new(),
            provenance: HashMap::new(),
            provenance_inflight: HashMap::new(),
        });
        Ok(())
    }

    /// Ordinary outbound target used for the soft per-source quarter share.
    pub fn set_record_ordinary_target(&mut self, target: usize) -> Result<(), &'static str> {
        if target == 0 {
            return Err("ordinary target must be positive");
        }
        if let Some(state) = &mut self.durable {
            state.ordinary_target = target;
        }
        Ok(())
    }

    /// Use only actual ordinary outbound sessions for source accounting.
    pub fn set_ordinary_outbound(&mut self, keys: Vec<[u8; 32]>) {
        if let Some(state) = &mut self.durable {
            state.ordinary_outbound = keys;
        }
    }

    /// Bounded owned checkpoint for an external coalescing disk worker.
    /// No disk I/O occurs here; the worker must use record_file::save.
    pub fn checkpoint_records(&self) -> Option<crate::records::Records> {
        self.durable.as_ref().map(|state| state.records.clone())
    }

    /// Gate attributable persisted penalties using the complete authenticated key.
    pub fn record_penalized(&self, address: &STPAddress, now: u64) -> bool {
        self.durable
            .as_ref()
            .and_then(|state| identity(address).and_then(|id| state.records.get(&id)))
            .is_some_and(|record| now < record.penalty_until)
    }

    /// Caller attests sustained authenticated good behavior, not mere connectivity.
    /// Pair with interruption on disconnect, timeout or a gap in verification.
    pub fn authenticated_record_good_behavior(&mut self, address: &STPAddress, now: u64) {
        if let (Some(state), Some(id)) = (&mut self.durable, identity(address)) {
            state.records.authenticated_good_behavior(&id, now);
        }
    }

    /// End the caller-reported uninterrupted interval when its live session retires.
    pub fn interrupt_record_good_behavior(&mut self, address: &STPAddress) {
        if let (Some(state), Some(id)) = (&mut self.durable, identity(address)) {
            state.records.interrupt_good_behavior(&id);
        }
    }

    /// Inject Unix seconds and recovery state before discovery selection.
    pub fn update_record_time(&mut self, now: u64, recovery: bool) {
        if let Some(state) = &mut self.durable {
            state.now = now;
            state.recovery = recovery;
            state.records.prune(now);
        }
    }

    /// Persist bounded successful identities and verified penalties, never sessions.
    pub fn flush_records(&mut self, now: u64) -> std::io::Result<()> {
        if let Some(state) = &mut self.durable {
            state.records.prune(now);
            if let Some(path) = &state.path {
                crate::record_file::save(path, &state.records, now)?;
            }
        }
        Ok(())
    }

    /// Actual observed discovery source, preserving original successful provenance.
    /// Unknown origins remain unknown; the identity itself is not an independent source.
    pub fn record_source(&self, address: &STPAddress) -> Option<[u8; 32]> {
        let state = self.durable.as_ref()?;
        let id = identity(address)?;
        state
            .records
            .get(&id)
            .map(|r| r.original_source)
            .or_else(|| state.provenance.get(&id).copied())
            .filter(|source| *source != [0; 32])
    }

    /// Caller asserts this exact key completed live transport authentication.
    /// Accepted datagrams, gossip, timeouts and persisted hints are insufficient.
    pub fn authenticated_session_success(
        &mut self,
        address: &STPAddress,
        source: Option<[u8; 32]>,
        now: u64,
    ) {
        let observed = self.record_source(address);
        if let (Some(state), Some(id)) = (&mut self.durable, identity(address)) {
            state.provenance_inflight.remove(&id);
            state.records.authenticated_success(
                id,
                observed.or(source).unwrap_or([0; 32]),
                std::net::SocketAddr::new(address.ip.into(), address.port),
                address_group(address.ip).map(|g| g as u64),
                now,
            );
        }
    }

    /// Caller asserts that a session it reported with [`Self::authenticated_session_success`] is
    /// still live.
    pub fn authenticated_session_still_up(&mut self, address: &STPAddress, now: u64) {
        if let (Some(state), Some(id)) = (&mut self.durable, identity(address)) {
            if !state.records.session_still_up(&id, now) {
                self.authenticated_session_success(address, None, now);
            }
        }
    }

    /// Caller must verify objective misconduct attributable to this authenticated key.
    pub fn verified_authenticated_misconduct(&mut self, address: &STPAddress, now: u64) -> bool {
        match (&mut self.durable, identity(address)) {
            (Some(state), Some(id)) => state.records.verified_authenticated_misconduct(&id, now),
            _ => false,
        }
    }

    /// Count recent entries and advertised entries across all address buckets, respectively.
    pub fn address_counts(&self) -> (usize, usize) {
        (
            self.recent.values().map(HashMap::len).sum(),
            self.alleged.values().map(HashMap::len).sum(),
        )
    }

    /// Observe seed decisions on this manager only.
    pub fn set_seed_trace(&mut self, trace: network_trace::SeedTrace) {
        self.trace = Some(trace);
    }

    /// Queue a dial for each configured seed that is currently disconnected.
    pub fn reconnect_seeds(
        &self,
        current_connections: &[Connection],
        initiate_connections: &mut Vec<STPAddress>,
    ) {
        let before = initiate_connections.len();
        initiate_connections.extend(
            self.seeds
                .iter()
                .filter(|address| {
                    !current_connections
                        .iter()
                        .any(|(live, _)| live.connection_key() == address.connection_key())
                })
                .cloned(),
        );
        if let Some(trace) = &self.trace {
            trace.selection(current_connections, &initiate_connections[before..]);
        }
    }

    // Preserve only source associations still referenced by discovery or a
    // bounded local dial offer. Durable original_source is stored separately
    // and is never rewritten by this cache reclamation.
    fn prune_provenance(&mut self) {
        let Some(state) = &mut self.durable else {
            return;
        };
        let referenced: HashSet<_> = self
            .recent
            .values()
            .flat_map(|map| map.keys())
            .chain(self.alleged.values().flat_map(|map| map.keys()))
            .filter_map(identity)
            .chain(state.provenance_inflight.keys().copied())
            .collect();
        state.provenance.retain(|id, _| referenced.contains(id));
    }

    /// Drop stale addresses, configured seeds, and alleged addresses that are already recent.
    pub fn expire_addresses(&mut self, now_ns: u64) {
        self.recent.retain(|_, map| {
            map.retain(|address, entry| {
                !self.seeds.contains(address)
                    && entry.recv_time_ns + RECENT_ADDRESS_TTL_NS >= now_ns
            });
            !map.is_empty()
        });
        self.alleged.retain(|_, map| {
            map.retain(|address, _| {
                let bucket =
                    address_bucket(self.address_secret, address) & (MAX_RECENT_BUCKETS - 1);
                !self.seeds.contains(address)
                    && !self
                        .recent
                        .get(&(bucket as u16))
                        .is_some_and(|recent| recent.contains_key(address))
            });
            !map.is_empty()
        });
        self.prune_provenance();
    }

    /// Select additional peers to dial and queue the corresponding hole-punch requests.
    pub fn select_peers(
        &mut self,
        now: Instant,
        current_connections: &[Connection],
        rng: &mut impl RngExt,
        initiate_connections: &mut Vec<STPAddress>,
        packets_to_send: &mut Vec<(ConnectionKey, Vec<u8>)>,
    ) {
        self.select_peers_with_availability(
            now,
            current_connections,
            rng,
            initiate_connections,
            packets_to_send,
            |_| true,
        );
    }

    /// Opt-in selection excludes only locally known unavailable full addresses
    /// before source scarcity and bucket sampling. The predicate must not reject
    /// global capacity pressure: a fair waiting dial must still register intent.
    /// This snapshot filter is neither a grant nor remote reachability evidence.
    pub fn select_peers_with_availability(
        &mut self,
        now: Instant,
        current_connections: &[Connection],
        rng: &mut impl RngExt,
        initiate_connections: &mut Vec<STPAddress>,
        packets_to_send: &mut Vec<(ConnectionKey, Vec<u8>)>,
        locally_available: impl Fn(&STPAddress) -> bool,
    ) {
        let mut connection_attempts = 0;

        const PEERS_TO_ASK_PUNCH_FOR_RECENTS: usize = 5;
        const PEERS_TO_ASK_PUNCH_FOR_ALLEGEDS: usize = 2;

        // The first request from each table prefers an unconnected group.
        // Further requests from that table keep their sampled order.
        let connected_groups: HashSet<u128> = current_connections
            .iter()
            .filter_map(|(address, _)| address_group(address.ip))
            .collect();
        let group_is_connected = |address: &STPAddress| {
            address_group(address.ip).is_some_and(|group| connected_groups.contains(&group))
        };
        let is_connected = |address: &STPAddress| {
            current_connections
                .iter()
                .any(|(live, _)| live.connection_key() == address.connection_key())
        };

        let live: HashSet<_> = current_connections
            .iter()
            .filter_map(|(a, _)| identity(a))
            .collect();
        let durable_eligible: Option<HashSet<_>> = self.durable.as_ref().map(|state| {
            let candidates = state.records.candidates(state.now, state.recovery);
            let mut available: HashSet<_> = candidates
                .iter()
                .copied()
                .filter(|id| {
                    locally_available(&record_address(
                        state.records.get(id).expect("candidate record"),
                    ))
                })
                .collect();
            // A pending/backed-off stored endpoint must not hide a locally
            // eligible alternate endpoint learned through recent traffic/gossip.
            for address in self
                .recent
                .values()
                .flat_map(|map| map.keys())
                .chain(self.alleged.values().flat_map(|map| map.keys()))
            {
                if !is_connected(address) && locally_available(address) {
                    if let Some(id) = identity(address).filter(|id| state.records.get(id).is_some())
                    {
                        available.insert(id);
                    }
                }
            }
            let mut excluded: Vec<_> = live.iter().copied().collect();
            excluded.extend(candidates.into_iter().filter(|id| !available.contains(id)));
            state
                .records
                .ordinary_candidates_excluding(
                    state.now,
                    state.recovery,
                    &state.ordinary_outbound,
                    state.ordinary_target,
                    &excluded,
                )
                .into_iter()
                .collect()
        });
        let selectable = |address: &STPAddress| {
            !is_connected(address)
                && locally_available(address)
                && self.durable.as_ref().is_none_or(|state| {
                    identity(address).is_none_or(|id| {
                        !live.contains(&id)
                            && (state.records.get(&id).is_none()
                                || durable_eligible
                                    .as_ref()
                                    .is_some_and(|eligible| eligible.contains(&id)))
                    })
                })
        };
        let mut recents: Vec<(&u16, &HashMap<STPAddress, RecentPeerAddress>)> =
            self.recent.iter().collect();
        recents.shuffle(rng);
        // A live/ineligible entry must not consume its whole bucket's opportunity.
        // Sampling remains random: this is not a per-key fairness bound.
        let mut recents: Vec<STPAddress> = recents
            .iter()
            .filter_map(|(_, map)| {
                map.keys()
                    .filter(|address| selectable(address))
                    .choose(rng)
                    .cloned()
            })
            .collect();
        if let Some(state) = &self.durable {
            let eligible = durable_eligible.as_ref().expect("durable eligibility");
            let mut represented: HashSet<_> = recents.iter().filter_map(identity).collect();
            for &id in eligible {
                let address = record_address(state.records.get(&id).expect("candidate record"));
                if selectable(&address) && represented.insert(id) {
                    recents.push(address);
                }
            }
            recents.shuffle(rng);
            // Recovery fallback must not displace a preferred successful peer.
            recents.sort_by_key(|a| {
                let stale = identity(a).is_some_and(|id| state.records.older_hint(&id, state.now));
                (stale, group_is_connected(a))
            });
        }
        if self.durable.is_none() {
            if let Some(new) = recents
                .iter()
                .position(|address| !group_is_connected(address))
            {
                recents.swap(0, new);
            }
        }
        let mut allegeds: Vec<_> = self.alleged.iter().collect();
        allegeds.shuffle(rng);
        let mut allegeds: Vec<(&STPAddress, &ConnectionKey)> = allegeds
            .into_iter()
            .filter_map(|(_, map)| {
                map.iter()
                    .filter(|(address, _)| selectable(address))
                    .choose(rng)
            })
            .collect();
        if let Some(new) = allegeds
            .iter()
            .position(|(address, _)| !group_is_connected(address))
        {
            allegeds.swap(0, new);
        }

        // Give recent peers three of four extra requests across two contested
        // passes. A live bucket draw cannot spend a turn. Existing seed requests
        // are separate. This schedules requests before transport admission.
        let contested = recents.len() >= MAX_PEERS_TO_CONNECT_PER_ATTEMPT && !allegeds.is_empty();
        let reserve = usize::from(contested && self.gossip_turn);
        if contested {
            self.gossip_turn = !self.gossip_turn;
        }
        for address in recents
            .into_iter()
            .take(MAX_PEERS_TO_CONNECT_PER_ATTEMPT - reserve)
        {
            initiate_connections.push(address.clone());
            if let (Some(state), Some(id)) = (&mut self.durable, identity(&address)) {
                if state.provenance.contains_key(&id) {
                    state.provenance_inflight.entry(id).or_insert(now);
                }
            }

            connection_attempts += 1;

            // Reoffers of one pending endpoint must not move its choice time
            // past the original local admission while native acceptance waits.
            let same_pending = self.pending_selected.get(&address.connection_key())
                .is_some_and(|(old, offered)| old == &address
                    && now.checked_duration_since(*offered).is_some_and(|age| age.as_secs() < 30));
            if !same_pending {
                self.pending_selected.insert(address.connection_key(), (address.clone(), now));
            }

            let packet = want_hole_punch(address.connection_key());

            for (addr, _) in current_connections
                .iter()
                .sample(rng, PEERS_TO_ASK_PUNCH_FOR_RECENTS)
            {
                packets_to_send.push((addr.connection_key(), packet.clone()));
            }
        }

        for (address, sender_connection_key) in allegeds {
            if connection_attempts >= MAX_PEERS_TO_CONNECT_PER_ATTEMPT {
                break;
            }
            initiate_connections.push(address.clone());
            if let (Some(state), Some(id)) = (&mut self.durable, identity(&address)) {
                if state.provenance.contains_key(&id) {
                    state.provenance_inflight.entry(id).or_insert(now);
                }
            }

            connection_attempts += 1;

            let packet = want_hole_punch(address.connection_key());

            for (addr, _) in current_connections
                .iter()
                .filter(|(addr, _)| addr.connection_key() != *sender_connection_key)
                .sample(rng, PEERS_TO_ASK_PUNCH_FOR_ALLEGEDS)
            {
                packets_to_send.push((addr.connection_key(), packet.clone()));
            }

            if current_connections
                .iter()
                .any(|(addr, _)| addr.connection_key() == *sender_connection_key)
            {
                packets_to_send.push((*sender_connection_key, packet.clone()));
            }
        }
    }

    /// Gossip a single datagram's worth of recent addresses to each connected peer.
    pub fn gossip(
        &self,
        current_connections: &[Connection],
        rng: &mut impl RngExt,
        packets_to_send: &mut Vec<(ConnectionKey, Vec<u8>)>,
    ) {
        let recent_addrs_n: usize = self.recent.values().map(|m| m.len()).sum();
        let pckt_addrs_n =
            ((JUMBO_FRAG_SIZE - 1) / STP_ADDRESS_SERIALIZED_SIZE).min(recent_addrs_n);

        let mut bucket_keys: Vec<_> = self.recent.keys().collect();
        bucket_keys.shuffle(rng);

        let mut pckt_addrs = HashSet::new();

        loop {
            let prev = pckt_addrs.len();
            for key in &bucket_keys {
                if pckt_addrs.len() >= pckt_addrs_n {
                    break;
                }

                let bucket = &self.recent[*key];
                if let Some(addr) = bucket
                    .keys()
                    .filter(|a| !pckt_addrs.contains(*a))
                    .choose(rng)
                {
                    pckt_addrs.insert(addr.clone());
                }
            }
            if pckt_addrs.len() >= pckt_addrs_n || pckt_addrs.len() <= prev {
                break;
            }
        }

        let packet = address_list_packet::<JUMBO_FRAG_SIZE>(pckt_addrs);
        for (address, _) in current_connections {
            packets_to_send.push((address.connection_key(), packet.clone()));
        }
    }

    /// Dispatch address gossip and hole punches. Other packet types go to the caller.
    // TODO: Rate-limit consumption of the address lists and of the requests to relay a hole punch.
    pub fn receive_discovery(
        &mut self,
        packet_type: u8,
        mut body: &[u8],
        sender: &STPAddress,
        current_connections: &[Connection],
        now: Instant,
        rng: &mut impl RngExt,
    ) -> Option<Result<Option<PeerAction>, &'static str>> {
        Some(match packet_type {
            PACKET_TYPE_PEER_ADDRESS_LIST => read_address_list(body)
                .ok_or("Address read failed")
                .map(|addresses| {
                    self.add_alleged(sender, addresses, rng);
                    None
                }),
            PACKET_TYPE_WANT_HOLE_PUNCH => ConnectionKey::read_from(&mut body)
                .ok_or("Connection key read failed")
                .map(|target| {
                    current_connections
                        .iter()
                        .any(|(live, _)| live.connection_key() == target)
                        .then(|| PeerAction::SendControl(target, try_hole_punch(sender)))
                }),
            PACKET_TYPE_TRY_HOLE_PUNCH => STPAddress::read_from(&mut body)
                .ok_or("Address read failed")
                .map(|target| {
                    (!current_connections.iter().any(|(live, _)| *live == target)
                        && self.may_dial_for_hole_punch(sender, &target, now))
                    .then_some(PeerAction::Dial(target))
                }),
            _ => return None,
        })
    }

    /// Whether `relay` may have us dial `target`. A repeated target costs nothing.
    fn may_dial_for_hole_punch(
        &mut self,
        relay: &STPAddress,
        target: &STPAddress,
        now: Instant,
    ) -> bool {
        let recent = &mut self.recent_hole_punches;
        recent.retain(|punch| now.saturating_duration_since(punch.at) < HOLE_PUNCH_WINDOW);
        if recent.iter().any(|punch| punch.target == *target) {
            return true;
        }
        let relay_group = address_group(relay.ip).unwrap_or(relay.ip.into());
        let target_group = address_group(target.ip);
        let from_relays = recent.iter().filter(|punch| punch.relay_group == relay_group);
        let to_group = from_relays
            .clone()
            .filter(|punch| target_group.is_some() && address_group(punch.target.ip) == target_group);
        if from_relays.count() >= MAX_HOLE_PUNCHES_PER_RELAY_GROUP
            || to_group.count() >= MAX_HOLE_PUNCHES_PER_TARGET_GROUP
        {
            return false;
        }
        recent.push(HolePunch {
            target: target.clone(),
            relay_group,
            at: now,
        });
        true
    }

    fn add_alleged(
        &mut self,
        sender: &STPAddress,
        addresses: impl IntoIterator<Item = STPAddress>,
        rng: &mut impl RngExt,
    ) {
        if self
            .durable
            .as_ref()
            .is_some_and(|state| state.provenance.len() >= 4096)
        {
            self.prune_provenance();
        }
        let bucket = address_bucket(self.address_secret, sender) & (MAX_SENDER_BUCKETS - 1);
        for address in addresses {
            if address.key == self.local_address.key && address.magic1 == self.local_address.magic1
            {
                continue;
            }
            if let (Some(state), Some(id), Some(source)) =
                (&mut self.durable, identity(&address), identity(sender))
            {
                // Bound unauthenticated discovery provenance independently of durable records.
                if state.provenance.len() < 4096 || state.provenance.contains_key(&id) {
                    state.provenance.entry(id).or_insert(source);
                }
                state.records.gossip_source(&id, source);
            }
            let map = self.alleged.entry(bucket as u16).or_default();
            if map.insert(address, sender.connection_key()).is_none()
                && map.len() >= MAX_ADDRESSES_PER_SENDER
            {
                let evicted = map
                    .keys()
                    .choose(rng)
                    .cloned()
                    .expect("the bucket has at least one address");
                map.remove(&evicted);
            }
        }
    }

    /// Record that a peer proved its path by sending a packet the caller accepted.
    pub fn mark_recent(&mut self, address: STPAddress, recv_time_ns: u64) {
        let bucket = address_bucket(self.address_secret, &address) & (MAX_RECENT_BUCKETS - 1);
        let map = self.recent.entry(bucket as u16).or_default();
        if let Some(entry) = map.get_mut(&address) {
            entry.recv_time_ns = recv_time_ns;
            entry.failure_count = 0;
        } else {
            if map.len() >= MAX_PEERS_PER_BUCKET {
                if let Some(oldest) = map
                    .iter()
                    .min_by_key(|(_, entry)| entry.recv_time_ns)
                    .map(|(key, _)| key.clone())
                {
                    map.remove(&oldest);
                }
            }
            map.insert(
                address,
                RecentPeerAddress {
                    recv_time_ns,
                    failure_count: 0,
                },
            );
        }
    }

    /// Remove a killed peer from the live snapshot and recent address table.
    pub fn forget(&mut self, current_connections: &mut Vec<Connection>, address: &STPAddress) {
        let key = address.connection_key();
        self.pending_selected.remove(&key);
        current_connections.retain(|(live, _)| live.connection_key() != key);
        let bucket = address_bucket(self.address_secret, address) & (MAX_RECENT_BUCKETS - 1);
        if let Some(map) = self.recent.get_mut(&(bucket as u16)) {
            map.remove(address);
        }
    }

    /// Retire state before processing the new snapshot's packets. A transport
    /// key may survive a disconnect and a fresh handshake between two polls.
    /// A new connection with no previous session keeps its pending dial marker.
    pub fn retire_changed_sessions(
        &mut self,
        previous: &[Connection],
        current: &[Connection],
        mut retire: impl FnMut(ConnectionKey),
    ) {
        let live: HashMap<_, _> = current
            .iter()
            .map(|(address, session)| (address.connection_key(), (address, session)))
            .collect();
        for (address, session) in previous {
            let key = address.connection_key();
            if live.get(&key) != Some(&(address, session)) {
                self.pending_selected.remove(&key);
                retire(key);
            }
        }
    }

    /// Expire selected dials that still have no response.
    pub fn expire_selections(&mut self, now: Instant) {
        self.pending_selected
            .retain(|_, (_, selected)| now.checked_duration_since(*selected).is_some_and(|age| age.as_secs() < 30));
        if let Some(state) = &mut self.durable {
            state
                .provenance_inflight
                .retain(|_, offered| now.saturating_duration_since(*offered).as_secs() < 30);
        }
        self.prune_provenance();
    }

    /// Consume an offered recent-peer claim only with actual outbound admission
    /// in the current authenticated session. The caller obtains admission from
    /// its transport; offering or locally queueing a dial alone is insufficient.
    /// Inbound or aliased identities cannot consume the honest pending claim.
    pub fn take_selected(&mut self, address: &STPAddress, admitted: Option<Instant>, now: Instant) -> bool {
        let key = address.connection_key();
        let Some((offered_address, offered)) = self.pending_selected.get(&key) else { return false };
        let valid = offered_address == address
            && admitted.is_some_and(|at| *offered <= at && at <= now)
            && now.checked_duration_since(*offered).is_some_and(|age| age.as_secs() < 30);
        if valid { self.pending_selected.remove(&key); }
        valid
    }

    /// Avoid a shared-transport lookup on ordinary packets with no matching offer.
    pub fn has_selected_offer(&self, address: &STPAddress) -> bool {
        self.pending_selected.get(&address.connection_key())
            .is_some_and(|(offered, _)| offered == address)
    }

    /// Queue HELLO once per live handshake. The caller supplies the transport sessions.
    pub fn queue_hellos(
        &mut self,
        connections: impl Iterator<Item = (ConnectionKey, [u8; 64])>,
        packets_to_send: &mut Vec<(ConnectionKey, Vec<u8>)>,
    ) {
        self.hello_sessions.queue(connections, packets_to_send);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{rngs::StdRng, SeedableRng};

    use tenderlink::transport::{ConsumerHandle, NetworkThreadPush};
    use tenderlink::SliceWrite;

    fn test_address(id: u8) -> STPAddress {
        STPAddress {
            ip: std::net::Ipv6Addr::LOCALHOST,
            port: 12000 + u16::from(id),
            magic1: CRYPTO_MAGIC,
            key: vec![id; 32],
        }
    }

    #[test]
    fn preserved_secret_prefix_bucketing_ignores_endpoint_identity_churn() {
        for ip in ["::ffff:45.7.1.1", "2001:db8:1::1"] {
            let mut base = test_address(1);
            base.ip = ip.parse().unwrap();
            let expected = address_bucket(17, &base);
            for n in 0..128u8 {
                let mut changed = base.clone();
                changed.key = vec![n; 32];
                changed.port = 1000 + u16::from(n);
                changed.ip = if base.ip.to_ipv4_mapped().is_some() {
                    std::net::Ipv4Addr::new(45, 7, n, 2).to_ipv6_mapped()
                } else {
                    std::net::Ipv6Addr::new(0x2001, 0xdb8, u16::from(n), 0, 0, 0, 0, 2)
                };
                assert_eq!(address_bucket(17, &changed), expected);
            }
            // Functional input-dependence check, not a cryptographic claim.
            assert!((18..34).any(|secret| address_bucket(secret, &base) != expected));
        }
    }

    #[test]
    fn preserved_recent_bucket_oldest_eviction_refresh_and_ten_minute_expiry() {
        let mut manager = PeerManager::new(test_address(250), vec![], 17);
        let addresses: Vec<_> = (0..129u8).map(test_address).collect();
        for (n, address) in addresses[..128].iter().enumerate() {
            manager.mark_recent(address.clone(), u64::try_from(n).unwrap());
        }
        manager.mark_recent(addresses[0].clone(), 200);
        manager.mark_recent(addresses[128].clone(), 201);
        let bucket = u16::try_from(address_bucket(17, &addresses[0]) & (MAX_RECENT_BUCKETS - 1)).unwrap();
        let map = &manager.recent[&bucket];
        assert_eq!(map.len(), 128);
        assert!(map.contains_key(&addresses[0]));
        assert!(!map.contains_key(&addresses[1]));
        assert!(map.contains_key(&addresses[128]));
        manager.expire_addresses(200 + RECENT_ADDRESS_TTL_NS);
        assert!(manager.recent[&bucket].contains_key(&addresses[0]));
        manager.expire_addresses(201 + RECENT_ADDRESS_TTL_NS);
        assert!(!manager.recent[&bucket].contains_key(&addresses[0]));
        manager.expire_addresses(202 + RECENT_ADDRESS_TTL_NS);
        assert!(manager.recent.is_empty());
    }

    #[test]
    fn preserved_diverse_recent_flood_has_finite_bucket_and_entry_bounds() {
        let mut manager = PeerManager::new(test_address(250), vec![], 17);
        for n in 0..16384u32 {
            let mut address = test_address(1);
            address.ip =
                std::net::Ipv4Addr::new(45 + u8::try_from(n / 256).unwrap(), u8::try_from(n % 256).unwrap(), 1, 1).to_ipv6_mapped();
            address.key[..4].copy_from_slice(&n.to_le_bytes());
            manager.mark_recent(address, u64::from(n));
            assert!(manager.recent.len() <= 2048);
        }
        assert!(
            manager.recent.len() >= 2000,
            "fixture must exercise broad prefix supply"
        );
        assert!(manager.recent.values().all(|bucket| bucket.len() <= 128));
        assert!(manager.address_counts().0 <= 2048 * 128);
    }

    #[test]
    fn preserved_sender_prefix_budget_survives_key_and_port_churn() {
        let mut manager = PeerManager::new(test_address(250), vec![], 17);
        let mut rng = StdRng::seed_from_u64(19);
        for n in 0..256u16 {
            let mut sender = test_address(1);
            sender.ip = std::net::Ipv4Addr::new(45, 7, u8::try_from(n).unwrap(), 1).to_ipv6_mapped();
            sender.port = 1000 + n;
            sender.key[..2].copy_from_slice(&n.to_le_bytes());
            let mut advertised = test_address(2);
            advertised.port = 2000 + n;
            advertised.key[..2].copy_from_slice(&n.to_le_bytes());
            manager.add_alleged(&sender, [advertised], &mut rng);
            assert_eq!(manager.alleged.len(), 1);
            // Preserve the historical insert-then-evict threshold: 63.
            assert!(manager.address_counts().1 <= 63);
        }
        assert_eq!(manager.address_counts(), (0, 63));
    }

    #[test]
    fn preserved_encoded_hearsay_never_creates_direct_recency() {
        let mut manager = PeerManager::new(test_address(250), vec![], 17);
        let sender = test_address(1);
        let candidate = test_address(2);
        let packet = address_list_packet::<JUMBO_FRAG_SIZE>([candidate.clone()].into());
        let mut rng = StdRng::seed_from_u64(19);
        assert!(
            manager
                .receive_discovery(packet[0], &packet[1..], &sender, &[], Instant::now(), &mut rng)
                .unwrap()
                .is_ok()
        );
        assert_eq!(manager.address_counts(), (0, 1));
        assert!(manager.pending_selected.is_empty());
        manager.mark_recent(candidate, 1);
        manager.expire_addresses(1);
        assert_eq!(manager.address_counts(), (1, 0));
    }

    #[test]
    fn durable_hints_require_explicit_authentication_and_keep_full_source() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("records");
        let local = test_address(1);
        let peer = test_address(2);
        let source = test_address(3);
        let mut manager = PeerManager::new(local.clone(), vec![], 7);
        manager
            .enable_records(path.clone(), crate::records::Config::default(), 10)
            .unwrap();
        let mut rng = StdRng::seed_from_u64(8);
        manager.add_alleged(&source, [peer.clone()], &mut rng);
        assert_eq!(manager.record_source(&peer), Some([3; 32]));
        manager.mark_recent(peer.clone(), 0);
        manager.flush_records(10).unwrap();
        let mut restarted = PeerManager::new(local.clone(), vec![], 7);
        restarted
            .enable_records(path.clone(), crate::records::Config::default(), 10)
            .unwrap();
        assert!(restarted
            .durable
            .as_ref()
            .unwrap()
            .records
            .candidates(10, true)
            .is_empty());
        manager.authenticated_session_success(&peer, None, 10);
        manager.flush_records(10).unwrap();
        restarted
            .enable_records(path, crate::records::Config::default(), 10)
            .unwrap();
        assert_eq!(restarted.record_source(&peer), Some([3; 32]));
        assert!(restarted.pending_selected.is_empty());
        let mut dials = vec![];
        restarted.select_peers(Instant::now(), &[], &mut rng, &mut dials, &mut vec![]);
        assert_eq!(dials, vec![peer.clone()]);
        assert!(restarted.verified_authenticated_misconduct(&peer, 10));
        let mut fresh_endpoint = peer.clone();
        fresh_endpoint.port += 100;
        restarted.mark_recent(fresh_endpoint.clone(), 0);
        restarted.add_alleged(&source, [fresh_endpoint], &mut rng);
        dials.clear();
        restarted.select_peers(Instant::now(), &[], &mut rng, &mut dials, &mut vec![]);
        assert!(dials.is_empty());
        restarted.recent.clear();
        restarted.alleged.clear();
        restarted.update_record_time(10 + 86401, false);
        dials.clear();
        restarted.select_peers(Instant::now(), &[], &mut rng, &mut dials, &mut vec![]);
        assert!(dials.is_empty());
        restarted.update_record_time(10 + 86401, true);
        restarted.select_peers(Instant::now(), &[], &mut rng, &mut dials, &mut vec![]);
        assert_eq!(dials, vec![peer]);
    }

    #[test]
    fn durable_live_inbound_source_does_not_block_scarcity_fallback() {
        let mut manager = PeerManager::new(test_address(1), vec![], 7);
        manager
            .enable_memory_records(crate::records::Config::default(), 10)
            .unwrap();
        manager.set_record_ordinary_target(4).unwrap();
        let outbound = test_address(2);
        let candidate = test_address(3);
        let inbound = test_address(4);
        manager.authenticated_session_success(&outbound, Some([7; 32]), 10);
        manager.authenticated_session_success(&candidate, Some([7; 32]), 10);
        manager.authenticated_session_success(&inbound, Some([8; 32]), 10);
        manager.set_ordinary_outbound(vec![[2; 32]]);
        let mut dials = vec![];
        manager.select_peers(
            Instant::now(),
            &[(outbound, [1; 64]), (inbound, [2; 64])],
            &mut StdRng::seed_from_u64(1),
            &mut dials,
            &mut vec![],
        );
        assert_eq!(dials, vec![candidate]);
    }

    #[test]
    fn durable_recovery_prioritizes_fresh_before_older_hints() {
        for seed in 0..32 {
            let mut manager = PeerManager::new(test_address(1), vec![], 7);
            manager
                .enable_memory_records(crate::records::Config::default(), 100_000)
                .unwrap();
            let fresh = [test_address(2), test_address(3)];
            for peer in &fresh {
                manager.authenticated_session_success(peer, None, 100_000);
            }
            let old = test_address(4);
            manager.authenticated_session_success(&old, Some([9; 32]), 1);
            manager.update_record_time(100_000, true);
            let mut dials = vec![];
            manager.select_peers(
                Instant::now(),
                &[],
                &mut StdRng::seed_from_u64(seed),
                &mut dials,
                &mut vec![],
            );
            assert_eq!(dials.len(), 2);
            assert!(dials.iter().all(|address| fresh.contains(address)));
        }
    }

    #[test]
    fn durable_selection_matches_independent_relation_before_and_after_disk_restart() {
        use selection::{DurableEntry, durable_permits};
        const NOW: u64 = 1000;
        let directory = tempfile::tempdir().unwrap();
        let clock = Instant::now();
        let mut checked = 0;
        let mut nonempty = 0;
        // Six states per identity: fresh, older, expired, penalized,
        // locally unavailable, and live (including inbound).
        for encoded in 0..216 {
            let states = [encoded % 6, (encoded / 6) % 6, encoded / 36];
            for source in 0..3usize {
                for recovery in [false, true] {
                    let config = crate::records::Config {
                        preferred_age: 4, retention: 20, penalty_base: 2,
                        penalty_cap: 8, ..Default::default()
                    };
                    let path = directory.path().join(format!("{encoded}-{source}-{recovery}"));
                    let peers = [audit_public(2, 2), audit_public(3, 3), audit_public(4, 4)];
                    let anchor = audit_public(9, 2);
                    let mut manager = PeerManager::new(audit_public(1, 1), vec![], 19);
                    manager.enable_records(path.clone(), config.clone(), NOW).unwrap();
                    for (i, peer) in peers.iter().enumerate() {
                        let age = match states[i] { 1 => 10, 2 => 30, _ => 1 };
                        let origin = if i == 0 { [50; 32] } else { [51; 32] };
                        manager.authenticated_session_success(peer, Some(origin), NOW - age);
                        if states[i] == 3 {
                            assert!(manager.verified_authenticated_misconduct(peer, NOW));
                        }
                    }
                    manager.authenticated_session_success(&anchor, Some([50 + u8::try_from(source).unwrap(); 32]), NOW);
                    let entries: Vec<_> = states.iter().enumerate().map(|(i, &s)| DurableEntry {
                        source: usize::from(i != 0), fresh: s != 1 && s != 2,
                        retained: s != 2, penalized: s == 3, available: s != 4,
                        live: s == 5, held_group: i == 0,
                    }).collect();
                    let mut live = vec![(anchor.clone(), [9; 64])];
                    live.extend(peers.iter().enumerate().filter(|(i, _)| states[*i] == 5)
                        .map(|(_, p)| (p.clone(), [5; 64])));
                    for restarted in [false, true] {
                        if restarted {
                            manager.flush_records(NOW).unwrap();
                            manager = PeerManager::new(audit_public(1, 1), vec![], 19);
                            manager.enable_records(path.clone(), config.clone(), NOW).unwrap();
                            assert!(manager.pending_selected.is_empty(), "disk hints cannot restore selection claims");
                        }
                        manager.update_record_time(NOW, recovery);
                        manager.set_record_ordinary_target(4).unwrap();
                        manager.set_ordinary_outbound(vec![[9; 32]]);
                        let mut dials = Vec::new();
                        manager.select_peers_with_availability(clock, &live,
                            &mut StdRng::seed_from_u64(u64::try_from(encoded).unwrap()), &mut dials, &mut vec![],
                            |a| peers.iter().position(|p| p == a).is_none_or(|i| states[i] != 4));
                        let chosen: Vec<_> = dials.iter().map(|a| {
                            peers.iter().position(|p| p == a).expect("only retained candidate endpoints")
                        }).collect();
                        assert!(durable_permits(&entries, &[source], 4, recovery, &chosen),
                            "case={encoded} source={source} recovery={recovery} restart={restarted} chosen={chosen:?}");
                        if !chosen.is_empty() {
                            assert!(!durable_permits(&entries, &[source], 4, recovery, &[]), "empty capture must fail");
                            nonempty += 1;
                        }
                        for dial in dials {
                            assert!(!manager.take_selected(&dial, None, clock), "a restored hint or offer is not admission");
                            // Supplied admission is a caller premise here; real STP
                            // provenance is checked separately across transport.
                            assert!(manager.take_selected(&dial, Some(clock), clock));
                        }
                        checked += 1;
                    }
                }
            }
        }
        assert_eq!(checked, 2592);
        assert!(nonempty > 1000, "matrix must exercise usable hints");
        let fresh = DurableEntry { source: 0, fresh: true, retained: true,
            penalized: false, live: false, available: true, held_group: false };
        let old = DurableEntry { fresh: false, ..fresh };
        assert!(!durable_permits(&[fresh, fresh, old], &[], 4, true, &[0, 2]), "older hint cannot displace preferred service");
        assert!(!durable_permits(&[fresh, old], &[], 4, true, &[1, 0]), "preferred hint must precede recovery fallback");
        let unavailable = DurableEntry { available: false, ..fresh };
        assert!(!durable_permits(&[unavailable], &[], 4, true, &[0]), "unavailable endpoint is not an opportunity");
        eprintln!("durable independent relation: {checked} selections including disk restart; {nonempty} nonempty");
    }

    fn connect_attribution_pair(
        caller: &mut ConsumerHandle,
        listener: &mut ConsumerHandle,
        caller_dials: Vec<STPAddress>,
        listener_dials: Vec<STPAddress>,
    ) -> (Vec<Connection>, Vec<Connection>) {
        let mut caller_live = caller
            .service(NetworkThreadPush {
                initiate_connections: caller_dials,
                ..Default::default()
            })
            .unwrap()
            .current_connections;
        let mut listener_live = listener
            .service(NetworkThreadPush {
                initiate_connections: listener_dials,
                ..Default::default()
            })
            .unwrap()
            .current_connections;
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while caller_live.is_empty() || listener_live.is_empty() {
            assert!(
                Instant::now() < deadline,
                "real STP admission did not complete"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
            caller_live = caller
                .service(NetworkThreadPush {
                    wanted_connections: caller_live,
                    ..Default::default()
                })
                .unwrap()
                .current_connections;
            listener_live = listener
                .service(NetworkThreadPush {
                    wanted_connections: listener_live,
                    ..Default::default()
                })
                .unwrap()
                .current_connections;
        }
        (caller_live, listener_live)
    }

    #[test]
    fn real_stp_selection_attribution_controls_preferred_relay_tip() {
        use tenderlink::{stp::new_keypair_from_connect_magic1,
            transport::{Consumer, SharedTransport}};
        use std::net::{IpAddr, Ipv6Addr, UdpSocket};
        let node = || {
            let key = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
            let socket = UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)).unwrap();
            let port = socket.local_addr().unwrap().port();
            drop(socket);
            let address = STPAddress::from(Ipv6Addr::LOCALHOST, port, &key);
            let transport = SharedTransport::with_bind_ip(vec![key], port, None,
                (1_000_000, 512 * 1024, 8 << 20), Default::default(), IpAddr::V6(Ipv6Addr::LOCALHOST));
            (transport, address)
        };
        for native_outbound in [false, true] {
            let (transport, local) = node();
            let (remote_transport, remote) = node();
            let mut caller = transport.attach(Consumer::Base);
            let mut listener = remote_transport.attach(Consumer::Base);
            let mut manager = PeerManager::new(local.clone(), vec![], 17);
            // Prior direct recency is a supplied precondition. Current admission
            // and authentication below use real STP, without injected events.
            manager.mark_recent(remote.clone(), 0);
            let mut requests = Vec::new();
            manager.select_peers(Instant::now(), &[], &mut StdRng::seed_from_u64(17),
                &mut requests, &mut vec![]);
            assert_eq!(requests, vec![remote.clone()]);
            let (caller_dials, listener_dials) = if native_outbound {
                (requests, vec![])
            } else {
                (vec![], vec![local])
            };
            let (live, _) = connect_attribution_pair(&mut caller, &mut listener, caller_dials, listener_dials);
            assert_eq!(live.len(), 1);
            assert_eq!(live[0].0, remote);
            let admission = transport.outbound_admitted_at(&remote, live[0].1);
            assert_eq!(transport.recovery_sessions().into_iter().find(|s| s.address == remote).unwrap().accepted_dial, admission,
                "recovery and relay attribution must share the same transport provenance");
            assert_eq!(admission.is_some(), native_outbound);
            let selected = manager.has_selected_offer(&remote)
                && manager.take_selected(&remote, admission, Instant::now());
            assert_eq!(selected, native_outbound);
            // Heights are controlled unverified reports, not ledger delivery.
            let gate = relay_gate::evaluate([(selected, 1000), (false, 100)].into_iter(), 100, false);
            assert_eq!(gate, if native_outbound { (1000, false) } else { (100, true) });
            if !native_outbound {
                assert_ne!(gate, relay_gate::evaluate([(true, 1000), (false, 100)].into_iter(), 100, false),
                    "negative control: request-only attribution lets inbound reports dominate");
                assert_eq!(manager.pending_selected.len(), 1, "inbound cannot spend the pending claim");
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn receive_attribution_packet(
        receiver: &mut ConsumerHandle,
        live: &[Connection],
    ) -> (ConnectionKey, Vec<u8>) {
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let pull = receiver
                .service(NetworkThreadPush {
                    wanted_connections: live.to_vec(),
                    ..Default::default()
                })
                .unwrap();
            assert_eq!(pull.current_connections, live);
            if let Some(packet) = pull.received_unreliable_messages.into_iter().next() {
                return packet;
            }
            assert!(
                Instant::now() < deadline,
                "the real peer must deliver its packet"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run with the two public-classified aliases on isolated Linux loopback"]
    fn reopened_public_record_credits_only_its_fresh_outbound_session() {
        use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
        use tenderlink::{
            stp::{IdentityKeyPair, new_keypair_from_connect_magic1},
            transport::{Consumer, SharedTransport},
        };

        let parent =
            std::env::var_os("P110_PARENT_NETNS").expect("set the parent network namespace");
        let netns = std::fs::read_link("/proc/self/ns/net").unwrap();
        assert_ne!(
            netns.as_os_str(),
            parent,
            "run inside a fresh network namespace"
        );
        let local_ip = Ipv4Addr::new(45, 1, 1, 1);
        let remote_ip = Ipv4Addr::new(45, 2, 1, 1);
        let make_endpoint = |ip: Ipv4Addr| {
            let key = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
            let socket = UdpSocket::bind((ip, 0)).expect("bind the fixture's isolated alias");
            let address = STPAddress::from(
                ip.to_ipv6_mapped(),
                socket.local_addr().unwrap().port(),
                &key,
            );
            (address, key)
        };
        let bind = |address: &STPAddress, key: &IdentityKeyPair| {
            let ip = address.ip.to_ipv4_mapped().unwrap();
            SharedTransport::with_bind_ip(
                vec![key.clone()],
                address.port,
                None,
                (1_000_000, 512 * 1024, 8 << 20),
                Default::default(),
                ip.into(),
            )
        };
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("peers-v1");
        let receive_gossip = |manager: &mut PeerManager,
                              caller: &mut ConsumerHandle,
                              live: &[Connection],
                              expected_sender: &STPAddress,
                              sent: &[u8]| {
            let (from, bytes) = receive_attribution_packet(caller, live);
            assert_eq!(bytes, sent);
            assert_eq!(bytes[0], PACKET_TYPE_PEER_ADDRESS_LIST);
            // Resolve the sender from the delivered packet and the current
            // authenticated snapshot before calling the discovery decoder.
            let (observed, _) = live
                .iter()
                .find(|(address, _)| address.connection_key() == from)
                .expect("packet belongs to a current session");
            assert_eq!(observed, expected_sender);
            assert!(matches!(
                manager.receive_discovery(
                    bytes[0],
                    &bytes[1..],
                    observed,
                    live,
                    Instant::now(),
                    &mut StdRng::seed_from_u64(17),
                ),
                Some(Ok(None))
            ));
        };

        for native_outbound in [true, false] {
            let (local, local_key) = make_endpoint(local_ip);
            let (remote, remote_key) = make_endpoint(remote_ip);
            let (advertiser, advertiser_key) = make_endpoint(local_ip);
            let source: [u8; 32] = advertiser.key.as_slice().try_into().unwrap();
            let remote_id: [u8; 32] = remote.key.as_slice().try_into().unwrap();
            assert_ne!(source, remote_id);
            let group = u64::from(0xffff_0000 | (u32::from(remote_ip) >> 16));
            let path = path.with_extension(if native_outbound {
                "outbound"
            } else {
                "inbound"
            });
            let first_epoch = {
                let local_transport = bind(&local, &local_key);
                let remote_transport = bind(&remote, &remote_key);
                let mut caller = local_transport.attach(Consumer::Base);
                let mut listener = remote_transport.attach(Consumer::Base);
                let mut manager = PeerManager::new(local.clone(), vec![], 17);
                manager
                    .enable_records(path.clone(), Default::default(), 100)
                    .unwrap();
                let (advertisement, dials) = {
                    let source_transport = bind(&advertiser, &advertiser_key);
                    let mut source_link = source_transport.attach(Consumer::Base);
                    let (live, source_live) = connect_attribution_pair(
                        &mut caller,
                        &mut source_link,
                        vec![],
                        vec![local.clone()],
                    );
                    let mut source_manager = PeerManager::new(advertiser.clone(), vec![], 17);
                    source_manager.mark_recent(remote.clone(), 0);
                    let mut messages = Vec::new();
                    source_manager.gossip(
                        &source_live,
                        &mut StdRng::seed_from_u64(17),
                        &mut messages,
                    );
                    let [(to, advertisement)] = messages.as_slice() else {
                        panic!("exactly one gossip datagram is required")
                    };
                    assert_eq!(*to, local.connection_key());
                    source_link
                        .service(NetworkThreadPush {
                            wanted_connections: source_live,
                            send_unreliable: messages.clone(),
                            ..Default::default()
                        })
                        .unwrap();
                    receive_gossip(&mut manager, &mut caller, &live, &advertiser, advertisement);
                    assert_eq!(manager.record_source(&remote), Some(source));
                    manager.flush_records(100).unwrap();
                    assert_eq!(
                        std::fs::read_to_string(&path).unwrap(),
                        "peer-records-v1 0\n"
                    );
                    let mut dials = Vec::new();
                    manager.select_peers(
                        Instant::now(),
                        &live,
                        &mut StdRng::seed_from_u64(17),
                        &mut dials,
                        &mut vec![],
                    );
                    assert_eq!(dials.as_slice(), std::slice::from_ref(&remote));
                    (advertisement.clone(), dials)
                };
                let (old, candidate_live) =
                    connect_attribution_pair(&mut caller, &mut listener, dials, vec![]);
                let [(authenticated, epoch)] = old.as_slice() else {
                    panic!("one historical session required")
                };
                assert_eq!(authenticated, &remote);
                assert!(
                    local_transport
                        .outbound_admitted_at(authenticated, *epoch)
                        .is_some()
                );
                // The same bytes now arrive from a distinct authenticated peer.
                // Neither the advertised key nor this later sender may replace
                // the recorded first sender.
                listener
                    .service(NetworkThreadPush {
                        wanted_connections: candidate_live,
                        send_unreliable: vec![(local.connection_key(), advertisement.clone())],
                        ..Default::default()
                    })
                    .unwrap();
                receive_gossip(&mut manager, &mut caller, &old, &remote, &advertisement);
                assert_eq!(manager.record_source(&remote), Some(source));
                manager.authenticated_session_success(authenticated, None, 100);
                manager.flush_records(100).unwrap();
                let contents = std::fs::read_to_string(&path).unwrap();
                let (header, row) = contents.split_once('\n').unwrap();
                assert_eq!(header, "peer-records-v1 1");
                let record: crate::records::Record = serde_json::from_str(row).unwrap();
                assert_eq!(record.identity, remote_id);
                assert_eq!(
                    record.endpoint,
                    SocketAddr::new(remote.ip.into(), remote.port)
                );
                assert_eq!(record.public_address_group, Some(group));
                assert_eq!(record.original_source, source);
                assert_eq!(record.last_success, 100);
                *epoch
            };

            let local_transport = bind(&local, &local_key);
            let remote_transport = bind(&remote, &remote_key);
            let mut caller = local_transport.attach(Consumer::Base);
            let mut listener = remote_transport.attach(Consumer::Base);
            let mut reopened = PeerManager::new(local.clone(), vec![], 17);
            reopened
                .enable_records(path, Default::default(), 101)
                .unwrap();
            assert!(local_transport.recovery_sessions().is_empty());
            assert_eq!(reopened.record_source(&remote), Some(source));
            assert!(
                !reopened.has_selected_offer(&remote),
                "restart restores only a hint"
            );

            let offered_at = Instant::now();
            let available = local_transport.dial_availability(offered_at);
            let mut offers = Vec::new();
            reopened.select_peers_with_availability(
                offered_at,
                &[],
                &mut StdRng::seed_from_u64(17),
                &mut offers,
                &mut vec![],
                |address| !available.known_dial_unavailable(address),
            );
            assert_eq!(offers.as_slice(), std::slice::from_ref(&remote));
            assert!(reopened.has_selected_offer(&remote));
            assert!(
                !reopened.take_selected(&remote, None, Instant::now()),
                "offer alone is insufficient"
            );
            let (caller_dials, listener_dials) = if native_outbound {
                (offers, vec![])
            } else {
                (vec![], vec![local.clone()])
            };
            let (current, remote_live) =
                connect_attribution_pair(&mut caller, &mut listener, caller_dials, listener_dials);
            let [(authenticated, epoch)] = current.as_slice() else {
                panic!("one current session required")
            };
            assert_eq!(authenticated, &remote);
            assert_ne!(*epoch, first_epoch);

            let mut sender = PeerManager::new(remote.clone(), vec![], 17);
            let mut hellos = Vec::new();
            sender.queue_hellos(
                remote_live.iter().map(|(a, h)| (a.connection_key(), *h)),
                &mut hellos,
            );
            assert_eq!(hellos.len(), 1);
            listener
                .service(NetworkThreadPush {
                    wanted_connections: remote_live,
                    send_unreliable: hellos,
                    ..Default::default()
                })
                .unwrap();
            let (from, hello) = receive_attribution_packet(&mut caller, &current);
            assert_eq!(from, remote.connection_key());
            assert_eq!(hello.first(), Some(&crate::PACKET_TYPE_HELLO));
            let (version, _) = crate::PeerProtocol::default()
                .receive_hello(&hello[1..])
                .expect("the real HELLO decodes");
            assert_eq!(version, crate::PROTOCOL_VERSION);

            let admitted = local_transport.outbound_admitted_at(authenticated, *epoch);
            let sessions = local_transport.recovery_sessions();
            assert_eq!(sessions.len(), 1);
            assert_eq!(sessions[0].address, remote);
            assert_eq!(sessions[0].handshake, *epoch);
            assert_eq!(sessions[0].accepted_dial, admitted);
            assert_eq!(sessions[0].outbound, native_outbound);
            assert_eq!(admitted.is_some(), native_outbound);
            assert!(admitted.is_none_or(|at| offered_at <= at && at <= Instant::now()));

            let mut alias = remote.clone();
            alias.port = if alias.port == u16::MAX {
                alias.port - 1
            } else {
                alias.port + 1
            };
            assert_eq!(local_transport.outbound_admitted_at(&alias, *epoch), None);
            assert!(!reopened.take_selected(&alias, admitted, Instant::now()));
            assert_eq!(
                local_transport.outbound_admitted_at(authenticated, first_epoch),
                None
            );
            assert!(!reopened.take_selected(authenticated, None, Instant::now()));
            assert!(
                reopened.has_selected_offer(authenticated),
                "invalid inputs cannot consume the offer"
            );
            assert_eq!(
                reopened.take_selected(authenticated, admitted, Instant::now()),
                native_outbound
            );
            assert_eq!(reopened.has_selected_offer(authenticated), !native_outbound);
            assert!(
                !reopened.take_selected(authenticated, admitted, Instant::now()),
                "credit cannot repeat"
            );
        }
    }

    fn audit_public(id: u8, group: u8) -> STPAddress {
        let mut address = test_address(id);
        address.ip = std::net::Ipv4Addr::new(45, group, 1, id).to_ipv6_mapped();
        address
    }

    #[test]
    fn known_local_unavailability_precedes_source_scarcity_without_changing_legacy() {
        let outbound = audit_public(2, 2);
        let fallback = audit_public(3, 3);
        let under_cap = audit_public(4, 4);
        let mut manager = PeerManager::new(audit_public(1, 1), vec![], 19);
        manager
            .enable_memory_records(Default::default(), 10)
            .unwrap();
        manager.set_record_ordinary_target(4).unwrap();
        for (address, source) in [
            (&outbound, [7; 32]),
            (&fallback, [7; 32]),
            (&under_cap, [8; 32]),
        ] {
            manager.authenticated_session_success(address, Some(source), 10);
        }
        manager.set_ordinary_outbound(vec![[2; 32]]);
        let live = [(outbound, [2; 64])];
        let mut rng = StdRng::seed_from_u64(1);
        let mut legacy = vec![];
        manager.select_peers(Instant::now(), &live, &mut rng, &mut legacy, &mut vec![]);
        assert_eq!(legacy, vec![under_cap.clone()]);
        for _ in 0..64 {
            let mut dials = vec![];
            manager.select_peers_with_availability(
                Instant::now(),
                &live,
                &mut rng,
                &mut dials,
                &mut vec![],
                |address| address != &under_cap,
            );
            assert_eq!(dials, vec![fallback.clone()]);
        }
        // Once the local restriction expires, the under-cap candidate is again
        // preferred. No remote-failure inference or new cooldown was invented.
        let mut restored = vec![];
        manager.select_peers_with_availability(
            Instant::now(),
            &live,
            &mut rng,
            &mut restored,
            &mut vec![],
            |_| true,
        );
        assert_eq!(restored, vec![under_cap]);
    }

    #[test]
    fn local_unavailability_is_filtered_before_recent_and_gossip_bucket_draws() {
        let blocked = audit_public(2, 2);
        let candidate = audit_public(3, 2);
        for seed in 0..64 {
            for alleged in [false, true] {
                let mut manager = PeerManager::new(audit_public(1, 1), vec![], 19);
                if alleged {
                    manager.add_alleged(
                        &audit_public(4, 4),
                        [blocked.clone(), candidate.clone()],
                        &mut StdRng::seed_from_u64(1),
                    );
                } else {
                    manager.mark_recent(blocked.clone(), 0);
                    manager.mark_recent(candidate.clone(), 0);
                }
                let mut dials = vec![];
                manager.select_peers_with_availability(
                    Instant::now(),
                    &[],
                    &mut StdRng::seed_from_u64(seed),
                    &mut dials,
                    &mut vec![],
                    |address| address != &blocked,
                );
                assert_eq!(dials, vec![candidate.clone()]);
            }
        }
    }

    #[test]
    fn unavailable_fresh_record_does_not_hide_older_recovery_fallback() {
        let fresh = audit_public(2, 2);
        let retained = audit_public(3, 3);
        let mut manager = PeerManager::new(audit_public(1, 1), vec![], 19);
        manager
            .enable_memory_records(Default::default(), 100_000)
            .unwrap();
        manager.authenticated_session_success(&retained, Some([7; 32]), 1);
        manager.authenticated_session_success(&fresh, Some([8; 32]), 100_000);
        manager.update_record_time(100_000, true);
        let mut dials = vec![];
        manager.select_peers_with_availability(
            Instant::now(),
            &[],
            &mut StdRng::seed_from_u64(1),
            &mut dials,
            &mut vec![],
            |address| address != &fresh,
        );
        assert_eq!(dials, vec![retained]);
    }

    /// One identity moves between endpoints while recent, gossip and durable hints coexist.
    /// Authentication and admission times are caller inputs; selection never creates them.
    #[test]
    fn mixed_endpoint_reoffers_keep_selected_credit_with_its_own_admission() {
        use std::time::Duration;
        for seed in 0..16 {
            let a = audit_public(2, 2);
            let mut b = a.clone();
            b.port += 1;
            assert_ne!(a.connection_key(), b.connection_key());
            assert_eq!(identity(&a), identity(&b));
            let origin = [4; 32];
            let relay = audit_public(5, 5);
            let mut manager = PeerManager::new(audit_public(1, 1), vec![], 19);
            manager.enable_memory_records(Default::default(), 100).unwrap();
            manager.authenticated_session_success(&a, Some(origin), 100);
            manager.mark_recent(a.clone(), 0);
            let mut rng = StdRng::seed_from_u64(seed);
            manager.add_alleged(&relay, [b.clone()], &mut rng);
            let start = Instant::now();
            let mut dials = Vec::new();
            manager.select_peers_with_availability(start, &[], &mut rng, &mut dials,
                &mut vec![], |address| address == &a);
            assert_eq!(dials, [a.clone()]);
            assert!(manager.has_selected_offer(&a));
            assert!(!manager.has_selected_offer(&b));
            let a_admitted = start + Duration::from_secs(1);

            // A durable identity does not turn the alternate's gossip offer into a
            // recent-peer claim, even when its original endpoint is locally unavailable.
            dials.clear();
            manager.select_peers_with_availability(start + Duration::from_secs(6), &[],
                &mut rng, &mut dials, &mut vec![], |address| address == &b);
            assert_eq!(dials, [b.clone()]);
            assert!(!manager.has_selected_offer(&b));
            assert!(!manager.take_selected(&b, Some(a_admitted), start + Duration::from_secs(7)));
            assert!(!manager.take_selected(&b, Some(start + Duration::from_secs(6)),
                start + Duration::from_secs(7)));

            // The caller now reports B's authentication. This updates the successful
            // endpoint, while retaining the identity's original recorded source.
            manager.authenticated_session_success(&b, Some([5; 32]), 101);
            manager.update_record_time(101, false);
            let records = manager.checkpoint_records().unwrap();
            let record = records.get(&[2; 32]).unwrap();
            assert_eq!(record.endpoint, std::net::SocketAddr::new(b.ip.into(), b.port));
            assert_eq!(record.original_source, origin);
            assert_eq!(manager.record_source(&b), Some(origin));
            for seconds in [10, 16, 22] {
                dials.clear();
                manager.select_peers_with_availability(start + Duration::from_secs(seconds),
                    &[], &mut rng, &mut dials, &mut vec![], |address| address == &b);
                assert!(!dials.is_empty() && dials.iter().all(|address| address == &b));
                assert!(manager.has_selected_offer(&b));
            }
            let response = start + Duration::from_secs(24);
            assert!(!manager.take_selected(&b, None, response));
            assert!(!manager.take_selected(&b, Some(a_admitted), response));
            assert!(manager.has_selected_offer(&b));

            let previous = [(a.clone(), [1; 64])];
            let current = [(b.clone(), [2; 64])];
            assert!(selection::retire(1, 0));
            assert!(!selection::retire(0, 2));
            let mut retired = Vec::new();
            manager.retire_changed_sessions(&previous, &current, |key| retired.push(key));
            assert_eq!(retired, [a.connection_key()]);
            assert!(!manager.take_selected(&a, Some(a_admitted), response));
            assert!(manager.has_selected_offer(&b));
            let b_admitted = start + Duration::from_secs(11);
            assert!(manager.take_selected(&b, Some(b_admitted), response),
                "B reoffers must retain B's original offer time, seed {seed}");
            assert!(!manager.take_selected(&b, Some(b_admitted), response));
            assert_eq!(manager.record_source(&b), Some(origin));
        }
    }

    #[test]
    fn available_alternate_endpoint_is_not_hidden_by_backed_off_durable_endpoint() {
        let stored = audit_public(2, 2);
        let mut alternate = stored.clone();
        alternate.port += 1;
        let mut manager = PeerManager::new(audit_public(1, 1), vec![], 19);
        manager
            .enable_memory_records(Default::default(), 10)
            .unwrap();
        manager.authenticated_session_success(&stored, Some([4; 32]), 10);
        let mut rng = StdRng::seed_from_u64(1);
        manager.add_alleged(&audit_public(4, 4), [alternate.clone()], &mut rng);
        let mut dials = vec![];
        manager.select_peers_with_availability(
            Instant::now(),
            &[],
            &mut rng,
            &mut dials,
            &mut vec![],
            |address| address != &stored,
        );
        assert_eq!(dials, vec![alternate]);
        assert_eq!(
            manager
                .checkpoint_records()
                .unwrap()
                .get(&[2; 32])
                .unwrap()
                .endpoint
                .port(),
            stored.port
        );
    }

    #[test]
    fn bucket_draws_filter_live_and_penalized_entries_before_sampling() {
        let excluded = audit_public(2, 2);
        let candidate = audit_public(3, 2);
        for seed in 0..64 {
            for alleged in [false, true] {
                let mut manager = PeerManager::new(audit_public(1, 1), vec![], 19);
                if alleged {
                    manager.add_alleged(
                        &audit_public(4, 4),
                        [excluded.clone(), candidate.clone()],
                        &mut StdRng::seed_from_u64(1),
                    );
                } else {
                    manager.mark_recent(excluded.clone(), 0);
                    manager.mark_recent(candidate.clone(), 0);
                }
                let mut dials = vec![];
                manager.select_peers(
                    Instant::now(),
                    &[(excluded.clone(), [2; 64])],
                    &mut StdRng::seed_from_u64(seed),
                    &mut dials,
                    &mut vec![],
                );
                assert_eq!(
                    dials,
                    vec![candidate.clone()],
                    "live draw seed={seed} alleged={alleged}"
                );
            }
            let mut manager = PeerManager::new(audit_public(1, 1), vec![], 19);
            manager
                .enable_memory_records(Default::default(), 10)
                .unwrap();
            manager.authenticated_session_success(&excluded, Some([4; 32]), 10);
            assert!(manager.verified_authenticated_misconduct(&excluded, 10));
            manager.mark_recent(excluded.clone(), 0);
            manager.mark_recent(candidate.clone(), 0);
            let mut dials = vec![];
            manager.select_peers(
                Instant::now(),
                &[],
                &mut StdRng::seed_from_u64(seed),
                &mut dials,
                &mut vec![],
            );
            assert_eq!(dials, vec![candidate.clone()], "penalized draw seed={seed}");
        }
    }

    #[test]
    fn in_flight_provenance_survives_address_retirement_until_selection_expiry() {
        let mut manager = PeerManager::new(audit_public(1, 1), vec![], 19);
        manager
            .enable_memory_records(Default::default(), 10)
            .unwrap();
        let peer = audit_public(3, 3);
        let at = Instant::now();
        let mut rng = StdRng::seed_from_u64(1);
        manager.add_alleged(&audit_public(4, 4), [peer.clone()], &mut rng);
        let mut dials = vec![];
        manager.select_peers(at, &[], &mut rng, &mut dials, &mut vec![]);
        assert_eq!(dials, vec![peer.clone()]);
        // Remove the address reference, keeping only the bounded dial offer.
        manager.alleged.clear();
        manager.expire_addresses(RECENT_ADDRESS_TTL_NS + 1);
        assert_eq!(manager.record_source(&peer), Some([4; 32]));
        manager.expire_selections(at + std::time::Duration::from_millis(29_999));
        assert_eq!(manager.record_source(&peer), Some([4; 32]));
        manager.expire_selections(at + std::time::Duration::from_secs(30));
        assert_eq!(manager.record_source(&peer), None);
    }

    #[test]
    fn stale_unreferenced_provenance_does_not_close_future_discovery() {
        let mut manager = PeerManager::new(audit_public(1, 1), vec![], 19);
        manager
            .enable_memory_records(Default::default(), 10)
            .unwrap();
        let original = audit_public(2, 2);
        manager.authenticated_session_success(&original, Some([9; 32]), 10);
        let mut rng = StdRng::seed_from_u64(1);
        for batch in 0u32..128 {
            let addresses: Vec<_> = (batch * 32..(batch + 1) * 32)
                .map(|n| {
                    let mut address = audit_public(5, n as u8);
                    address.ip =
                        std::net::Ipv4Addr::new(45, n as u8, (n >> 8) as u8, 1).to_ipv6_mapped();
                    address.key = vec![0; 32];
                    address.key[..4].copy_from_slice(&n.to_le_bytes());
                    address
                })
                .collect();
            manager.add_alleged(&audit_public(4, 4), addresses.clone(), &mut rng);
            for address in addresses {
                manager.mark_recent(address, 0);
            }
        }
        assert_eq!(manager.durable.as_ref().unwrap().provenance.len(), 4096);
        manager.mark_recent(original.clone(), 0);
        manager.expire_addresses(RECENT_ADDRESS_TTL_NS + 1);
        let new = audit_public(3, 3);
        manager.add_alleged(
            &audit_public(4, 4),
            [new.clone()],
            &mut StdRng::seed_from_u64(1),
        );
        manager.authenticated_session_success(&new, None, 11);
        assert_eq!(manager.record_source(&new), Some([4; 32]));
        assert_eq!(manager.record_source(&original), Some([9; 32]));
        assert!(manager.durable.as_ref().unwrap().provenance.len() <= 4096);
    }

    #[test]
    fn durable_unknown_origin_never_claims_independent_provenance() {
        let directory = tempfile::tempdir().unwrap();
        let mut manager = PeerManager::new(test_address(1), vec![], 7);
        manager
            .enable_records(
                directory.path().join("records"),
                crate::records::Config::default(),
                10,
            )
            .unwrap();
        let peer = test_address(2);
        manager.authenticated_session_success(&peer, None, 10);
        assert_eq!(manager.record_source(&peer), None);
        manager.add_alleged(
            &test_address(3),
            [peer.clone()],
            &mut StdRng::seed_from_u64(8),
        );
        assert_eq!(manager.record_source(&peer), None);
        assert_eq!(
            manager
                .durable
                .as_ref()
                .unwrap()
                .records
                .get(&[2; 32])
                .unwrap()
                .recent_sources,
            vec![[0; 32], [3; 32]]
        );
    }

    #[test]
    fn trace_contract_reconnect_seeds_reports_only_this_calls_input_and_output() {
        let seed = test_address(2);
        let other = test_address(3);
        let probe = network_trace::testing::TraceProbe::new(&seed);
        let mut manager = PeerManager::new(test_address(1), vec![other.clone(), seed.clone()], 17);
        manager.set_seed_trace(probe.observer());
        let mut dials = Vec::new();
        let live = [(seed.clone(), [1; 64])];

        probe.expect(&["Selection 0 1"], || {
            manager.reconnect_seeds(&[(other.clone(), [2; 64])], &mut dials)
        });
        assert_eq!(dials.as_slice(), std::slice::from_ref(&seed));

        // The vector already contains the seed. This call appends only the other peer.
        probe.expect(&["Selection 1 0"], || {
            manager.reconnect_seeds(&live, &mut dials)
        });
        assert_eq!(dials, [seed, other]);

        // Deliberately watch a seed missing from the manager's configuration. A
        // recorder that infers "requested" from "!live" would hide this mismatch.
        let mut empty = PeerManager::new(test_address(1), vec![], 17);
        empty.set_seed_trace(probe.observer());
        probe.expect(&["Selection 0 0"], || {
            empty.reconnect_seeds(&[], &mut dials)
        });
        assert_eq!(dials.len(), 2);
    }

    #[test]
    fn live_seed_suppresses_dials_until_the_next_disconnect() {
        let seed = test_address(2);
        let manager = PeerManager::new(test_address(1), vec![seed.clone()], 17);
        let mut dials = Vec::new();
        manager.reconnect_seeds(&[], &mut dials);
        assert_eq!(dials.as_slice(), std::slice::from_ref(&seed));

        // The transport can report an inbound session before the peer sends HELLO.
        dials.clear();
        manager.reconnect_seeds(&[(seed.clone(), [1; 64])], &mut dials);
        assert!(dials.is_empty());
        manager.reconnect_seeds(&[], &mut dials);
        assert_eq!(dials, [seed]);
    }

    #[test]
    fn gossiped_address_is_dialled_and_counted_until_confirmed() {
        let local = test_address(1);
        let sender = test_address(2);
        let advertised = test_address(3);
        let live = [(sender.clone(), [0; 64])];
        let mut manager = PeerManager::new(local, vec![], 17);
        let mut rng = StdRng::seed_from_u64(0);
        let mut body = [0; STP_ADDRESS_SERIALIZED_SIZE];
        advertised.write_to(&mut body);
        assert!(matches!(
            manager.receive_discovery(0x04, &body, &sender, &live, Instant::now(), &mut rng),
            Some(Ok(None))
        ));
        assert_eq!(manager.address_counts(), (0, 1));

        let mut dials = Vec::new();
        let mut packets = Vec::new();
        manager.select_peers(Instant::now(), &live, &mut rng, &mut dials, &mut packets);
        assert_eq!(dials.as_slice(), std::slice::from_ref(&advertised));
        assert_eq!(packets.len(), 1);
        let (recipient, packet) = &packets[0];
        assert_eq!(*recipient, sender.connection_key());
        assert_eq!(packet[0], 0x05);
        assert_eq!(
            ConnectionKey::read_from(&mut &packet[1..]),
            Some(advertised.connection_key())
        );

        manager.mark_recent(sender, 0);
        manager.mark_recent(advertised, 0);
        manager.expire_addresses(0);
        assert_eq!(manager.address_counts(), (2, 0));
    }

    #[test]
    fn hole_punch_relay_asks_the_target_to_dial_the_requester() {
        let requester = test_address(1);
        let relay = test_address(2);
        let target = test_address(3);
        let mut relay_manager = PeerManager::new(relay.clone(), vec![], 17);
        let mut target_manager = PeerManager::new(target.clone(), vec![], 18);
        let mut rng = StdRng::seed_from_u64(0);

        let mut body = [0; STP_ADDRESS_SERIALIZED_SIZE];
        let len = target.connection_key().write_to(&mut body);
        let live = [(requester.clone(), [0; 64]), (target.clone(), [1; 64])];
        let Some(Ok(Some(PeerAction::SendControl(recipient, packet)))) =
            relay_manager.receive_discovery(0x05, &body[..len], &requester, &live, Instant::now(), &mut rng)
        else {
            panic!("expected a relayed hole-punch request");
        };
        assert_eq!(recipient, target.connection_key());
        assert_eq!(packet[0], 0x06);
        let action = target_manager.receive_discovery(
            packet[0],
            &packet[1..],
            &relay,
            &[(relay.clone(), [1; 64])],
            Instant::now(),
            &mut rng,
        );
        assert!(
            matches!(action, Some(Ok(Some(PeerAction::Dial(address)))) if address == requester)
        );
    }

    #[test]
    fn hole_punch_dials_are_limited_per_target_group_relay_group_and_window() {
        let mut manager = PeerManager::new(test_address(1), vec![], 17);
        let mut rng = StdRng::seed_from_u64(0);
        let start = Instant::now();
        let mut dials = |relay: &STPAddress, target: &STPAddress, now: Instant| {
            let mut body = [0; STP_ADDRESS_SERIALIZED_SIZE];
            target.write_to(&mut body);
            let action = manager.receive_discovery(0x06, &body, relay, &[], now, &mut rng);
            matches!(action, Some(Ok(Some(PeerAction::Dial(address)))) if address == *target)
        };
        let relay = audit_public(2, 2);
        let mut neighbour = audit_public(3, 3);
        neighbour.ip = relay.ip;
        let other_relay = audit_public(4, 4);

        let in_group = |id: u8| audit_public(id, 10);
        for id in 0..MAX_HOLE_PUNCHES_PER_TARGET_GROUP as u8 {
            assert!(dials(&relay, &in_group(10 + id), start));
        }
        assert!(!dials(&relay, &in_group(50), start));
        assert!(!dials(&neighbour, &in_group(50), start), "one group of relays has one allowance");
        assert!(dials(&other_relay, &in_group(50), start), "one relay does not use up another's turns");
        assert!(dials(&relay, &in_group(10), start), "asking again is free");

        for used in MAX_HOLE_PUNCHES_PER_TARGET_GROUP..MAX_HOLE_PUNCHES_PER_RELAY_GROUP {
            assert!(dials(&relay, &audit_public(100, 100 + used as u8), start));
        }
        let more = audit_public(60, 60);
        assert!(!dials(&relay, &more, start));
        assert!(!dials(&neighbour, &more, start), "one group of relays has one allowance");
        assert!(dials(&other_relay, &audit_public(61, 61), start), "another has its own");

        let later = start + HOLE_PUNCH_WINDOW;
        assert!(!dials(&relay, &more, later - Duration::from_nanos(1)));
        assert!(dials(&relay, &more, later));
        assert!(dials(&relay, &in_group(51), later));
    }

    #[test]
    fn selected_reoffers_preserve_original_choice_until_its_expiry() {
        let peer = audit_public(2, 2);
        let mut manager = PeerManager::new(audit_public(1, 1), vec![], 19);
        manager.mark_recent(peer.clone(), 0);
        let start = Instant::now();
        let mut rng = StdRng::seed_from_u64(17);
        for seconds in [0, 6, 12, 18] {
            let mut requests = Vec::new();
            manager.select_peers(start + std::time::Duration::from_secs(seconds), &[],
                &mut rng, &mut requests, &mut vec![]);
            assert_eq!(requests, vec![peer.clone()]);
        }
        let admission = start + std::time::Duration::from_secs(1);
        let response = start + std::time::Duration::from_secs(20);
        assert!(manager.take_selected(&peer, Some(admission), response),
            "reoffering must not erase an earlier genuine admission within the same claim");
        manager.select_peers(start + std::time::Duration::from_secs(36), &[],
            &mut rng, &mut vec![], &mut vec![]);
        assert!(!manager.take_selected(&peer, Some(admission), start + std::time::Duration::from_secs(37)),
            "a new claim cannot adopt an old accepted attempt");
    }

    #[test]
    fn poll_replacement_cannot_inherit_selected_origin() {
        let mut manager = PeerManager::new(test_address(0), vec![], 17);
        let [kept, replaced, gone, first] = [1, 2, 3, 4].map(test_address);
        let old = [
            (kept.clone(), [1; 64]),
            (replaced.clone(), [2; 64]),
            (gone.clone(), [3; 64]),
        ];
        let new = [
            (first.clone(), [4; 64]),
            (replaced.clone(), [5; 64]),
            (kept.clone(), [1; 64]),
        ];
        let now = Instant::now();
        let mut selected: HashSet<_> = old.iter().map(|(a, _)| a.connection_key()).collect();
        // The former key-only retention rule leaves the replacement selected.
        selected.retain(|k| new.iter().any(|(a, _)| a.connection_key() == *k));
        assert!(selected.contains(&replaced.connection_key()));
        for a in [&kept, &replaced, &gone, &first] {
            manager
                .pending_selected
                .insert(a.connection_key(), (a.clone(), now));
        }
        let mut retired = Vec::new();
        manager.retire_changed_sessions(&old, &new, |k| {
            selected.remove(&k);
            retired.push(k);
        });
        assert_eq!(selected, HashSet::from([kept.connection_key()]));
        assert_eq!(retired, [replaced.connection_key(), gone.connection_key()]);
        assert!(!manager.take_selected(&replaced, Some(now), now));
        assert!(!manager.take_selected(&gone, Some(now), now));
        assert!(manager.take_selected(&kept, Some(now), now));
        assert!(manager.take_selected(&first, Some(now), now));
        manager.retire_changed_sessions(&new, &new, |_| panic!("unchanged session"));
    }

    #[test]
    fn recent_dials_are_selected_until_they_respond_or_expire() {
        let mut local = STPAddress::parse(
            "[::ffff:45.63.75.9]:12001:-fCmrBqp:-w4ArAa4esTUBjgig6xIQJ4N8DlwL5aufGMcDPGzPE4",
        )
        .unwrap();
        let peer = local.clone();
        local.port += 1;
        let mut manager = PeerManager::new(local, vec![], 17);
        let mut rng = StdRng::seed_from_u64(0);
        let mut dials = Vec::new();
        let mut packets = Vec::new();
        let now = Instant::now();

        manager.mark_recent(peer.clone(), 0);
        manager.expire_addresses(RECENT_ADDRESS_TTL_NS);
        manager.select_peers(now, &[], &mut rng, &mut dials, &mut packets);
        assert_eq!(dials.as_slice(), std::slice::from_ref(&peer));
        assert!(manager.take_selected(&peer, Some(now), now));
        assert!(!manager.take_selected(&peer, Some(now), now));

        manager.select_peers(now, &[], &mut rng, &mut dials, &mut packets);
        manager.expire_selections(now + std::time::Duration::from_secs(30));
        assert!(!manager.take_selected(&peer, Some(now), now));

        manager.forget(&mut vec![(peer.clone(), [0; 64])], &peer);
        dials.clear();
        manager.select_peers(now, &[], &mut rng, &mut dials, &mut packets);
        assert!(dials.is_empty());
    }

    #[test]
    fn selected_origin_requires_exact_current_outbound_admission_not_a_dial_offer() {
        let peer = test_address(2);
        let mut manager = PeerManager::new(test_address(1), vec![], 17);
        let now = Instant::now();
        let mut rng = StdRng::seed_from_u64(19);
        manager.mark_recent(peer.clone(), 0);
        manager.select_peers(now, &[], &mut rng, &mut Vec::new(), &mut Vec::new());
        // Counterexample to the former key-only gate: the request exists but
        // was refused/never admitted. An inbound high-tip sender is unsolicited.
        assert!(manager.pending_selected.contains_key(&peer.connection_key()));
        assert!(!manager.take_selected(&peer, None, now));
        let mut alias = peer.clone();
        alias.key[31] ^= 1; // Existing routing-key fixture, not a key search.
        assert_eq!(alias.connection_key(), peer.connection_key());
        assert!(!manager.take_selected(&alias, Some(now), now));
        for admitted in [now - std::time::Duration::from_nanos(1), now + std::time::Duration::from_nanos(1)] {
            assert!(!manager.take_selected(&peer, Some(admitted), now));
        }
        assert_eq!(manager.pending_selected.len(), 1);
        assert!(manager.take_selected(&peer, Some(now), now));
        assert!(!manager.take_selected(&peer, Some(now), now));
        // Restart and mere gossip supply no selected-origin claim.
        let mut restarted = PeerManager::new(test_address(1), vec![], 17);
        restarted.add_alleged(&test_address(3), [peer.clone()], &mut rng);
        restarted.select_peers(now, &[], &mut rng, &mut Vec::new(), &mut Vec::new());
        assert!(!restarted.take_selected(&peer, Some(now), now));
    }

    #[test]
    fn selected_offer_rejects_expiry_future_clock_and_changed_endpoint() {
        let peer = test_address(2);
        let now = Instant::now();
        let mut manager = PeerManager::new(test_address(1), vec![], 17);
        manager.pending_selected.insert(peer.connection_key(), (peer.clone(), now));
        assert!(!manager.take_selected(&peer, Some(now), now - std::time::Duration::from_nanos(1)));
        let mut changed_port = peer.clone();
        changed_port.port += 1;
        let mut changed_ip = peer.clone();
        changed_ip.ip = "::ffff:45.1.1.1".parse().unwrap();
        let mut changed_magic = peer.clone();
        changed_magic.magic1 ^= 1;
        for changed in [changed_port, changed_ip, changed_magic] {
            assert!(!manager.take_selected(&changed, Some(now), now));
        }
        assert!(!manager.take_selected(&peer, Some(now), now + std::time::Duration::from_secs(30)));
        assert!(manager.take_selected(&peer, Some(now), now + std::time::Duration::from_millis(29999)));
        manager.pending_selected.insert(peer.connection_key(), (peer.clone(), now));
        manager.expire_selections(now + std::time::Duration::from_secs(30));
        assert!(!manager.take_selected(&peer, Some(now), now));
    }

    /// A config written by v16 or v17 names its peers with the 0.x selector. Each is dialled
    /// with the current selector and the same key, and any other selector is skipped, so the
    /// node starts either way.
    #[test]
    fn initial_peers_with_an_older_selector_are_dialled_with_the_current_one() {
        // The same feature-net node as `zebrad generate` of v17 wrote it and as dev lists it.
        let v17 = "[::ffff:45.63.75.9]:12001:1fgEw5Nx:-w4ArAa4esTUBjgig6xIQJ4N8DlwL5aufGMcDPGzPE4";
        let current =
            "[::ffff:45.63.75.9]:12001:-fCmrBqp:-w4ArAa4esTUBjgig6xIQJ4N8DlwL5aufGMcDPGzPE4";
        let address = STPAddress::parse(current).unwrap();
        assert_eq!(initial_peer(current), InitialPeer::Dial(address.clone()));
        assert_eq!(initial_peer(v17), InitialPeer::Updated(address.clone()));
        assert_eq!(
            initial_peer(&v17.replace("1fgEw5Nx", "11Q8bpGo")),
            InitialPeer::Updated(address.clone())
        );
        assert_eq!(format!("{address:?}"), current);

        // Plaintext, of 1.0 or now, and a selector no release used.
        for selector in ["Gwn4skNt", "qzmupjQf", "AQAAAAAA"] {
            let peer = v17.replace("1fgEw5Nx", selector);
            assert!(
                matches!(initial_peer(&peer), InitialPeer::Skipped(_)),
                "{peer}"
            );
        }
        assert_eq!(
            initial_peer("45.63.75.9:12001"),
            InitialPeer::Skipped("not an STP address".to_string())
        );
    }

    /// Random addresses crowded into few groups, some connected: the first dial goes to a group we
    /// have no connection to if any bucket holds only such addresses, the second is open to all, one
    /// bucket never gives two, and no connected peer is dialled.
    #[test]
    fn fuzz_dials_prefer_new_address_groups() {
        use rand::RngExt;
        let seed: u64 = std::env::var("FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().random());
        let mut rng = StdRng::seed_from_u64(seed);
        let (mut preferred, mut open_to_held, mut live_candidates) = (0, 0, 0);
        for case in 0..5_000 {
            let groups = rng.random_range(1..12u8);
            let mut address = || {
                let group = rng.random_range(0..groups);
                let ip = if group % 2 == 0 {
                    std::net::Ipv4Addr::new(45, group, rng.random(), rng.random()).to_ipv6_mapped()
                } else {
                    let mut parts: [u16; 8] = rng.random();
                    parts[0] = 0x2600;
                    parts[1] = u16::from(group);
                    parts.into()
                };
                STPAddress {
                    ip,
                    port: rng.random(),
                    magic1: CRYPTO_MAGIC,
                    key: vec![rng.random(); 32],
                }
            };
            let connections: Vec<Connection> =
                (0..case % 6).map(|_| (address(), [0; 64])).collect();
            let mut candidates: Vec<STPAddress> = (0..case % 23).map(|_| address()).collect();
            for (live, _) in &connections {
                if rng.random_bool(0.2) {
                    candidates.push(live.clone());
                    live_candidates += 1;
                }
            }
            let mut manager = PeerManager::new(test_address(1), Vec::new(), rng.random());
            let use_recent = rng.random_bool(0.5);
            let sender = test_address(2).connection_key();
            for candidate in &candidates {
                let bucket = (address_bucket(manager.address_secret, candidate)
                    & (MAX_RECENT_BUCKETS - 1)) as u16;
                if use_recent {
                    let entry = RecentPeerAddress {
                        recv_time_ns: 0,
                        failure_count: 0,
                    };
                    manager
                        .recent
                        .entry(bucket)
                        .or_default()
                        .insert(candidate.clone(), entry);
                } else {
                    manager
                        .alleged
                        .entry(bucket)
                        .or_default()
                        .insert(candidate.clone(), sender);
                }
            }
            let held = |address: &STPAddress| {
                connections
                    .iter()
                    .any(|(live, _)| address_group(live.ip) == address_group(address.ip))
            };
            let secret = manager.address_secret;
            let bucket =
                |address: &STPAddress| address_bucket(secret, address) & (MAX_RECENT_BUCKETS - 1);
            let live = |address: &STPAddress| connections.iter().any(|(live, _)| live == address);
            // Of each bucket: whether all its addresses are in new groups, and whether none is live.
            let mut buckets: HashMap<usize, (bool, bool)> = HashMap::new();
            for candidate in &candidates {
                let entry = buckets.entry(bucket(candidate)).or_insert((true, true));
                entry.0 &= !held(candidate);
                entry.1 &= !live(candidate);
            }
            let new_buckets = buckets.values().filter(|(new, _)| *new).count();
            let sure_buckets = buckets.values().filter(|(_, sure)| *sure).count();

            let mut dials = Vec::new();
            manager.select_peers(
                Instant::now(),
                &connections,
                &mut rng,
                &mut dials,
                &mut Vec::new(),
            );
            assert!(
                dials.len() >= sure_buckets.min(MAX_PEERS_TO_CONNECT_PER_ATTEMPT),
                "seed {seed} case {case}"
            );
            assert!(
                dials.len() <= buckets.len().min(MAX_PEERS_TO_CONNECT_PER_ATTEMPT),
                "seed {seed} case {case}"
            );
            assert!(
                !dials.iter().any(&live),
                "seed {seed} case {case}: dialled a connected peer"
            );
            assert!(
                new_buckets == 0 || !held(&dials[0]),
                "seed {seed} case {case}: {dials:?}"
            );
            let from: HashSet<usize> = dials.iter().map(&bucket).collect();
            assert_eq!(
                from.len(),
                dials.len(),
                "seed {seed} case {case}: two from one bucket"
            );
            preferred += usize::from(new_buckets > 0 && new_buckets < buckets.len());
            open_to_held += usize::from(new_buckets > 1 && held(&dials[1]));
        }
        eprintln!("FUZZ_SEED={seed}: {preferred} preferred, {open_to_held} open to held groups, {live_candidates} live candidates");
        assert!(
            preferred > 1_500 && open_to_held > 600 && live_candidates > 1_200,
            "seed {seed}"
        );
    }

    /// Any `network_initial_peers` entry, well-formed or mangled, with any selector and key: startup
    /// never panics, dials only with `CRYPTO_MAGIC`, rewrites exactly the older selectors keeping
    /// the address and key, and the dialled address prints as an entry that dials itself.
    #[test]
    fn fuzz_initial_peers() {
        use rand::{RngExt, SeedableRng};
        let seed: u64 = std::env::var("FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().random());
        let mut rng = rand_chacha::ChaCha20Rng::seed_from_u64(seed);
        let b64 = |bytes: &[u8]| tenderlink::stp::b64(bytes);
        let selectors = [
            "-fCmrBqp", "1fgEw5Nx", "11Q8bpGo", "Gwn4skNt", "qzmupjQf", "AQAAAAAA",
        ];
        let (mut dialled, mut updated, mut skipped) = (0, 0, 0);
        for case in 0..20_000 {
            let ip = match rng.random_range(0..3) {
                0 => format!(
                    "[::ffff:{}.{}.{}.{}]",
                    rng.random::<u8>(),
                    rng.random::<u8>(),
                    rng.random::<u8>(),
                    rng.random::<u8>()
                ),
                1 => format!("[{}]", std::net::Ipv6Addr::from(rng.random::<u128>())),
                _ => format!(
                    "{}.{}.{}.{}",
                    rng.random::<u8>(),
                    rng.random::<u8>(),
                    rng.random::<u8>(),
                    rng.random::<u8>()
                ),
            };
            let selector = if rng.random_bool(0.8) {
                selectors[rng.random_range(0..selectors.len())].to_string()
            } else {
                b64(&rng.random::<[u8; 6]>())
            };
            let key_len = if rng.random_bool(0.9) {
                32
            } else {
                rng.random_range(0..40)
            };
            let key: Vec<u8> = (0..key_len).map(|_| rng.random::<u8>()).collect();
            let mut entry = format!("{ip}:{}:{selector}:{}", rng.random::<u16>(), b64(&key));
            if rng.random_bool(0.3) {
                let mut bytes = entry.into_bytes();
                for _ in 0..rng.random_range(1..4) {
                    let i = rng.random_range(0..=bytes.len());
                    match rng.random_range(0..3) {
                        0 => bytes.truncate(i),
                        1 => bytes.insert(i, b":[]-_.0aZ"[rng.random_range(0..9)]),
                        _ => {
                            if i < bytes.len() {
                                bytes[i] = rng.random_range(0x20..0x7f);
                            }
                        }
                    }
                }
                entry = String::from_utf8(bytes).unwrap();
            }

            let parsed = STPAddress::parse(&entry);
            let outcome = initial_peer(&entry);
            let address = match (&parsed, &outcome) {
                (None, InitialPeer::Skipped(_)) => {
                    skipped += 1;
                    continue;
                }
                (None, _) => panic!(
                    "unparsable entry dialled; seed {seed} case {case}: {entry} -> {outcome:?}"
                ),
                (Some(p), InitialPeer::Dial(a)) => {
                    assert!(
                        p.magic1 == CRYPTO_MAGIC && a == p,
                        "seed {seed} case {case}: {entry} -> {outcome:?}"
                    );
                    dialled += 1;
                    a
                }
                (Some(p), InitialPeer::Updated(a)) => {
                    assert!(
                        OLD_CRYPTO_MAGIC1S.contains(&p.magic1),
                        "seed {seed} case {case}: {entry} -> {outcome:?}"
                    );
                    assert_eq!(
                        (a.ip, a.port, a.magic1, &a.key),
                        (p.ip, p.port, CRYPTO_MAGIC, &p.key),
                        "seed {seed} case {case}: {entry}"
                    );
                    updated += 1;
                    a
                }
                (Some(p), InitialPeer::Skipped(_)) => {
                    assert!(
                        p.magic1 != CRYPTO_MAGIC && !OLD_CRYPTO_MAGIC1S.contains(&p.magic1),
                        "seed {seed} case {case}: {entry} -> {outcome:?}"
                    );
                    skipped += 1;
                    continue;
                }
            };
            let printed = format!("{address:?}");
            assert_eq!(
                initial_peer(&printed),
                InitialPeer::Dial(address.clone()),
                "seed {seed} case {case}: {entry} printed as {printed}"
            );
        }
        assert!(
            dialled > 1000 && updated > 1000 && skipped > 1000,
            "seed {seed}: {dialled} dialled, {updated} updated, {skipped} skipped"
        );
    }
}

#[cfg(test)]
#[path = "../formal/seed_networking/discovery/selection.rs"]
mod selection;

#[cfg(test)]
#[path = "../../zebra-state/src/new_network/relay_tip.rs"]
mod relay_gate;

#[cfg(test)]
mod selection_checks {
    use super::*;
    use rand::{rngs::StdRng, SeedableRng};
    use selection::{permits, Entry};
    use std::net::Ipv4Addr;
    use std::time::Duration;

    fn public(id: u8, group: u8) -> STPAddress {
        STPAddress {
            ip: Ipv4Addr::new(45, group, 1, id).to_ipv6_mapped(),
            port: 12000 + u16::from(id),
            magic1: CRYPTO_MAGIC,
            key: vec![id; 32],
        }
    }

    #[test]
    fn session_changes_match_observed_handshake_relation() {
        let addresses = [1, 2, 3, 4].map(|i| public(i, i));
        let mut legacy_mismatches = 0;
        let now = Instant::now();
        for mut labels in 0..3usize.pow(8) {
            let mut manager = PeerManager::new(public(0, 0), vec![], 17);
            let mut before = Vec::new();
            let mut after = Vec::new();
            let mut expected = HashSet::new();
            for address in &addresses {
                let old = (labels % 3) as u8;
                let new = (labels / 3 % 3) as u8;
                labels /= 9;
                let key = address.connection_key();
                manager.pending_selected.insert(key, (address.clone(), now));
                if old != 0 {
                    before.push((address.clone(), [old; 64]));
                }
                if new != 0 {
                    after.push((address.clone(), [new; 64]));
                }
                if selection::retire(old, new) {
                    expected.insert(key);
                    legacy_mismatches += usize::from(new != 0);
                }
            }
            after.reverse();
            let mut actual = HashSet::new();
            manager.retire_changed_sessions(&before, &after, |k| assert!(actual.insert(k)));
            assert_eq!(expected, actual);
            for address in &addresses {
                assert_eq!(manager.take_selected(address, Some(now), now), !expected.contains(&address.connection_key()));
            }
        }
        assert_eq!(legacy_mismatches, 4 * 2 * 9usize.pow(3));
    }

    #[test]
    fn two_table_selection_and_origin() {
        let mut rng = StdRng::seed_from_u64(342);
        let now = Instant::now();
        let peers = [public(1, 0), public(2, 0), public(3, 1), public(4, 2)];
        let mut counts = [0usize; 3];
        for recent in 0..16usize {
            for live in 0..16usize {
                for buckets in [[0, 1, 2, 3], [0, 0, 1, 1], [0, 1, 0, 1], [0; 4]] {
                    for external in [false, true] {
                        let sender = public(5, 0);
                        let mut manager = PeerManager::new(public(6, 3), vec![], 17);
                        let mut connections = Vec::new();
                        if external {
                            connections.push((sender.clone(), [1; 64]));
                        }
                        let mut entries = Vec::new();
                        for (i, peer) in peers.iter().enumerate() {
                            let entry = Entry {
                                recent: recent & (1 << i) != 0,
                                bucket: buckets[i],
                                live: live & (1 << i) != 0,
                                held_group: if i < 2 {
                                    external || live & 3 != 0
                                } else {
                                    live & (1 << i) != 0
                                },
                            };
                            if entry.live {
                                connections.push((peer.clone(), [2; 64]));
                            }
                            let b = entry.bucket as u16;
                            if entry.recent {
                                manager.recent.entry(b).or_default().insert(
                                    peer.clone(),
                                    RecentPeerAddress {
                                        recv_time_ns: 0,
                                        failure_count: 0,
                                    },
                                );
                            } else {
                                manager
                                    .alleged
                                    .entry(b)
                                    .or_default()
                                    .insert(peer.clone(), sender.connection_key());
                            }
                            entries.push(entry);
                        }
                        for owed in [false, true] {
                            manager.gossip_turn = owed;
                            // Existing seed requests must survive the append unchanged.
                            let mut dials = vec![sender.clone()];
                            manager.select_peers(
                                now,
                                &connections,
                                &mut rng,
                                &mut dials,
                                &mut Vec::new(),
                            );
                            assert_eq!(dials[0], sender);
                            let output: Vec<_> = dials[1..]
                                .iter()
                                .map(|a| peers.iter().position(|p| p == a).unwrap())
                                .collect();
                            assert!(
                                permits(&entries, &output, owed, manager.gossip_turn),
                                "{entries:?} -> {output:?}"
                            );
                            counts[output.len()] += 1;
                            manager.expire_selections(now + Duration::from_millis(29999));
                            for (i, p) in peers.iter().enumerate() {
                                assert_eq!(
                                    manager.take_selected(p, Some(now), now),
                                    entries[i].recent && output.contains(&i)
                                );
                                assert!(!manager.take_selected(p, Some(now), now));
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(counts.iter().sum::<usize>(), 4096);
        assert!(counts.iter().all(|&n| n > 0));
    }

    #[test]
    fn selection_relation_rejects_incomplete_and_wrong_outputs() {
        let held = Entry {
            recent: true,
            bucket: 0,
            live: false,
            held_group: true,
        };
        let fresh = Entry {
            bucket: 1,
            held_group: false,
            ..held
        };
        let alleged = Entry {
            recent: false,
            ..fresh
        };
        let entries = [
            held,
            fresh,
            alleged,
            Entry {
                live: true,
                bucket: 2,
                ..held
            },
        ];
        assert!(permits(&entries, &[1, 0], false, true));
        assert!(permits(&entries, &[1, 2], true, false));
        assert!(!permits(&entries, &[1, 0], true, false));
        assert!(!permits(&entries, &[1, 2], true, true));
        assert!(!permits(&entries, &[2, 1], true, false));
        for wrong in [
            &[][..],
            &[1],
            &[0, 1],
            &[1, 2],
            &[1, 1],
            &[1, 3],
            &[1, 4],
            &[1, 0, 2],
        ] {
            assert!(!permits(&entries, wrong, false, true), "{wrong:?}");
        }
        assert!(!permits(
            &[held, Entry { bucket: 0, ..fresh }],
            &[1, 0],
            false,
            false
        ));
    }
    #[test]
    fn expiry_refresh_restart_and_seed_requests() {
        let mut rng = StdRng::seed_from_u64(343);
        let candidate = public(1, 0);
        let sender = public(2, 1);
        let local = public(3, 2);
        let mut cases = 0;
        for flags in 0..16usize {
            let seed = flags & 1 != 0;
            let recent = flags & 2 != 0;
            let alleged = flags & 4 != 0;
            let refresh = flags & 8 != 0;
            let seeds = if seed {
                vec![candidate.clone()]
            } else {
                vec![]
            };
            for age in [0, 599_999_999_999, 600_000_000_000, 600_000_000_001] {
                let mut manager = PeerManager::new(local.clone(), seeds.clone(), 17);
                if recent {
                    manager.mark_recent(candidate.clone(), 0);
                }
                if alleged {
                    manager.add_alleged(&sender, [candidate.clone()], &mut rng);
                }
                if refresh {
                    manager.mark_recent(candidate.clone(), 1);
                }
                let now = age + 1;
                let last = if refresh {
                    Some(age)
                } else {
                    recent.then_some(now)
                };
                let (r, a) = selection::retained(seed, last, alleged);
                manager.expire_addresses(now);
                assert_eq!(manager.address_counts(), (usize::from(r), usize::from(a)));
                let restarted = PeerManager::new(local.clone(), seeds.clone(), 18);
                assert_eq!(restarted.address_counts(), (0, 0));
                let mut requests = Vec::new();
                restarted.reconnect_seeds(&[], &mut requests);
                assert_eq!(requests, seeds);
                cases += 1;
            }
        }
        assert_eq!(cases, 64);

        let peers = [candidate, sender, public(4, 3)];
        for order in [[0, 1, 2], [2, 1, 0], [1, 0, 1]] {
            let seeds = order.iter().map(|&i| peers[i].clone()).collect();
            let manager = PeerManager::new(local.clone(), seeds, 17);
            for mask in 0..8usize {
                let live: Vec<_> = (0..3)
                    .filter(|&i| mask & (1 << i) != 0)
                    .map(|i| (peers[i].clone(), [1; 64]))
                    .collect();
                let expected: Vec<_> = selection::requests(&order, mask)
                    .into_iter()
                    .map(|i| peers[i].clone())
                    .collect();
                for _ in 0..2 {
                    let mut requests = Vec::new();
                    manager.reconnect_seeds(&live, &mut requests);
                    assert_eq!(requests, expected);
                }
            }
        }
    }

    #[test]
    fn ongoing_gossip_supply_requires_fresh_recent_input() {
        let mut rng = StdRng::seed_from_u64(344);
        let now = Instant::now();
        let local = public(10, 10);
        let relay = public(11, 11);
        let first = public(12, 12);
        let second = public(13, 13);
        let mut source = PeerManager::new(relay.clone(), vec![], 17);
        let mut receiver = PeerManager::new(local.clone(), vec![], 18);
        let live = [(relay.clone(), [1; 64])];

        // Deliver the actual encoded gossip, including when records already exist.
        for round in 0..4 {
            if round == 0 {
                source.mark_recent(first.clone(), 0);
            }
            if round == 1 {
                source.mark_recent(second.clone(), 1);
            }
            if round == 2 {
                source.expire_addresses(RECENT_ADDRESS_TTL_NS + 2);
            }
            if round == 3 {
                source = PeerManager::new(relay.clone(), vec![], 17);
                receiver = PeerManager::new(local.clone(), vec![], 18);
            }
            let mut packets = Vec::new();
            source.gossip(&[(local.clone(), [2; 64])], &mut rng, &mut packets);
            assert_eq!(packets.len(), 1);
            let (recipient, packet) = &packets[0];
            assert_eq!(*recipient, local.connection_key());
            let advertised = read_address_list(&packet[1..]).unwrap();
            let expected = match round {
                0 => vec![first.clone()],
                1 => vec![first.clone(), second.clone()],
                _ => vec![],
            };
            assert_eq!(advertised.len(), expected.len());
            assert!(expected.iter().all(|a| advertised.contains(a)));
            assert!(matches!(
                receiver.receive_discovery(packet[0], &packet[1..], &relay, &live, Instant::now(), &mut rng),
                Some(Ok(None))
            ));
            receiver.expire_addresses(RECENT_ADDRESS_TTL_NS + 2);
            let expected_stored = match round {
                0 => 1,
                1 | 2 => 2,
                _ => 0,
            };
            assert_eq!(receiver.address_counts(), (0, expected_stored));
            for bucket in receiver.alleged.values() {
                assert!(bucket.values().all(|key| *key == relay.connection_key()));
            }
            let mut dials = Vec::new();
            receiver.select_peers(now, &live, &mut rng, &mut dials, &mut Vec::new());
            // Both candidates have one sender bucket: only one is sampled.
            assert_eq!(dials.len(), usize::from(expected_stored > 0));
            for dial in dials {
                assert!(!receiver.take_selected(&dial, Some(now), now));
            }
        }
    }

    #[test]
    fn contested_passes_give_three_recent_requests_and_one_gossip_request() {
        let mut rng = StdRng::seed_from_u64(345);
        let now = Instant::now();
        let relay = public(2, 2);
        let fresh = public(3, 3);
        let first = public(4, 4);
        let bucket = |a: &STPAddress| address_bucket(19, a) & (MAX_RECENT_BUCKETS - 1);
        let second = (5..=255)
            .map(|i| public(i, i))
            .find(|a| bucket(a) != bucket(&first))
            .unwrap();
        let mut source = PeerManager::new(relay.clone(), vec![], 20);
        source.mark_recent(fresh.clone(), 0);
        let live = [(relay.clone(), [1; 64])];
        for filled in 0..=2 {
            let local = public(1, 1);
            let mut manager = PeerManager::new(local.clone(), vec![], 19);
            for address in [&first, &second].into_iter().take(filled) {
                manager.mark_recent(address.clone(), 0);
            }
            for pass in 0..32 {
                let mut packets = Vec::new();
                source.gossip(&[(local.clone(), [2; 64])], &mut rng, &mut packets);
                assert_eq!(packets.len(), 1);
                let packet = &packets[0].1;
                assert!(matches!(
                    manager.receive_discovery(packet[0], &packet[1..], &relay, &live, Instant::now(), &mut rng),
                    Some(Ok(None))
                ));
                let at = now + Duration::from_secs(pass * 6);
                manager.expire_addresses(pass * 6_000_000_000);
                manager.expire_selections(at);
                assert_eq!(manager.address_counts(), (filled, 1));
                let mut dials = Vec::new();
                manager.select_peers(at, &live, &mut rng, &mut dials, &mut Vec::new());
                assert_eq!(dials.len(), (filled + 1).min(2));
                assert_eq!(dials.contains(&fresh), filled < 2 || pass % 2 == 1);
                assert!(!manager.take_selected(&fresh, Some(at), at));
                for a in [&first, &second] {
                    assert_eq!(manager.take_selected(a, Some(at), at), dials.contains(a));
                }
            }
            if filled == 2 {
                // The middle pass samples a now-live gossip address. It must
                // leave the second contested pass due even when time advances.
                let both = [live[0].clone(), (fresh.clone(), [3; 64])];
                for (i, connections) in [live.as_slice(), both.as_slice(), live.as_slice()]
                    .into_iter()
                    .enumerate()
                {
                    let mut requests = Vec::new();
                    manager.select_peers(
                        now + Duration::from_secs(200 + i as u64 * 6),
                        connections,
                        &mut rng,
                        &mut requests,
                        &mut Vec::new(),
                    );
                    assert_eq!(requests.len(), 2);
                    assert_eq!(requests.contains(&fresh), i == 2);
                }
            }
            manager.expire_addresses(RECENT_ADDRESS_TTL_NS);
            assert_eq!(manager.address_counts(), (filled, 1));
            manager.expire_addresses(RECENT_ADDRESS_TTL_NS + 1);
            let mut after = Vec::new();
            manager.select_peers(
                now + Duration::from_nanos(RECENT_ADDRESS_TTL_NS + 1),
                &live,
                &mut rng,
                &mut after,
                &mut Vec::new(),
            );
            assert_eq!(after, vec![fresh.clone()]);
        }
    }
}
