#![allow(missing_docs)]
#![allow(dead_code)]
#![allow(unused_parens)]
#![allow(clippy::never_loop)]

#![allow(clippy::eq_op)]
// Names here keep the protocol's own spelling (Noise_IK, RTT_mean). Renaming them
// to satisfy the style lint would change every match and every field access.
#![allow(non_snake_case, non_upper_case_globals)]
// Bindings here are often kept for the protocol field they name, even when the
// current path does not read them. Prefixing all of them would hide the names.
#![allow(unused_variables, unused_mut, unused_imports, unused_macros, unused_assignments, unused_unsafe)]
// rand 0.9 renamed thread_rng to rng. The old name still works; the call sites are
// not worth a behavior-adjacent rename in this crate.
#![allow(deprecated)]

/// Whether debug builds stop on dbg_break/dbg_panic/dbg_verify. Tests that feed a node bad peer
/// data turn this off: there, rejecting the data and killing the peer is the behaviour under
/// test, and debug builds then behave as release builds do.
pub static DBG_TRAPS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

#[cfg(debug_assertions)] pub fn dbg_break() {
    if !DBG_TRAPS.load(std::sync::atomic::Ordering::Relaxed) { return; }
    #[cfg(target_arch = "x86_64")] #[allow(unsafe_code)] unsafe { std::arch::asm!("int 3"); }
    // 0xf000 is the immediate clang's __builtin_debugtrap uses, which debuggers step past.
    #[cfg(target_arch = "aarch64")] #[allow(unsafe_code)] unsafe { std::arch::asm!("brk #0xf000"); }
}

#[cfg(debug_assertions)] #[track_caller] pub fn dbg_panic_internal(msg: std::fmt::Arguments<'_>) {
    if !DBG_TRAPS.load(std::sync::atomic::Ordering::Relaxed) { return; }
    dbg_break();
    #[allow(unsafe_code)] unsafe { std::env::set_var("RUST_BACKTRACE", "full"); }
    panic!("{msg}");
}
#[macro_export] macro_rules! dbg_panic {
    ()            => { #[cfg(debug_assertions)] tenderlink::dbg_panic_internal(format_args!("explicit panic")); };
    ($($arg:tt)*) => { #[cfg(debug_assertions)] tenderlink::dbg_panic_internal(format_args!($($arg)*)); };
}

pub fn dbg_verify<T>(t: Option<T>) -> Option<T> {
    #[cfg(debug_assertions)] {
        if t.is_none() { dbg_break(); }
    }

    t
}
pub fn verify<T>(t: Option<T>) -> T {
    #[cfg(debug_assertions)] if t.is_none() { dbg_break(); }

    t.unwrap()
}

// STP 2.0 replaced the magic1 selectors (and the Crosslink magic2); peers on the 1.x or
// 0.x selectors fail closed, so every peer upgrades together.
pub const CRYPTO_MAGIC: u64 = CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b;
// pub const CRYPTO_MAGIC: u64 = CONNECT_MAGIC1_PLAIN_TEXT;

use std::{collections::{HashMap, HashSet}, net::Ipv6Addr, sync::{Arc, Mutex}};
use ed25519_zebra::SigningKey;
use zcash_primitives::bft::{ BftHeight64, FatPointerToTFC, TMSig, PubKeyID, VoteNamespace };

#[derive(Clone, Debug)]
pub struct SortedRosterMember {
    /// The finalizer's identity.
    pub pub_key: PubKeyID,
    /// The hot key it signs with at this height: the one its identity's certificate in force at
    /// the roster's snapshot names. A staked identity with none has no seat.
    pub hot_key: zcash_primitives::bft::scheme::PublicKey,
    pub key_version: u64,
    pub stake: u64,
    pub cumulative_stake: u64, // everyone in array prior to this point (used for determining proposer)
}

#[derive(Clone, PartialEq, Debug)]
pub struct BlockValue(pub Vec<u8>);

#[derive(Clone)]
pub struct ClosureToProposeNewBlock(pub Arc<dyn Fn() -> core::pin::Pin<Box<dyn Future<Output = Option<BlockValue>> + Send>> + Send + Sync + 'static>);
impl std::fmt::Debug for ClosureToProposeNewBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("ClosureToProposeNewBlock(..)") }
}
#[derive(Clone)]
pub struct ClosureToValidateProposedBlock(pub Arc<dyn for<'a> Fn(&'a BlockValue)-> core::pin::Pin<Box<dyn Future<Output = (TMStatus, TMStatusReason)> + Send + 'a>> + Send + Sync + 'static>);
impl std::fmt::Debug for ClosureToValidateProposedBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("ClosureToValidateProposedBlock(..)") }
}
#[derive(Clone)]
// Hands the host a decision this engine reached. The future resolves with the host's decided tip
// once it has reached the decision's height: that height when the host stored the decision, or a
// later one when the host had decided past it. The engine then moves to the height after the tip,
// with the roster and 32-byte vote-namespacing domain separator (the cumulative hash of slashforks
// in effect; `[0; 32]` when there are none) it carries.
pub struct ClosureToPushDecidedBlock(pub Arc<dyn Fn(BlockValue, FatPointerToTFC)-> core::pin::Pin<Box<dyn Future<Output = HostTip> + Send>> + Send + Sync + 'static>);
impl std::fmt::Debug for ClosureToPushDecidedBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("ClosureToPushDecidedBlock(..)") }
}
#[derive(Clone)]
pub struct ClosureToUpdatePeers(pub Arc<dyn Fn(Vec<PeerInfo>) -> core::pin::Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync + 'static>);
impl std::fmt::Debug for ClosureToUpdatePeers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("ClosureToUpdatePeers(..)") }
}

/// The host's newest decided height, and the roster and vote namespace of the height after it, as
/// `ClosureToPushDecidedBlock` answers them. The host publishes it only once that height's decision
/// is stored.
#[derive(Clone, Debug)]
pub struct HostTip {
    pub height: BftHeight64,
    /// The certificate the host stored. Matching only the block id would let an engine retain
    /// rejected signatures after a peer supplied a valid certificate for the same block.
    pub certificate: FatPointerToTFC,
    pub next_roster: Vec<SortedRosterMember>,
    pub next_vote_namespace: VoteNamespace,
}

/// Given the engine's height, synchronously return the host's decided tip if it has reached that
/// height, else `None`. Called once per tick, before consensus runs: an engine the tip has reached
/// takes it as decided and moves to the height after it. The host should perform only a cheap read.
#[derive(Clone)]
pub struct ClosureToReadDecidedTip(pub Arc<dyn Fn(BftHeight64) -> Option<HostTip> + Send + Sync + 'static>);
impl std::fmt::Debug for ClosureToReadDecidedTip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("ClosureToReadDecidedTip(..)") }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum TMStatus {
    Pass, // 2f+1 yes
    /// Not valid as far as this node can tell now. Only `Pass` is final: a proposal that got `Fail`
    /// is asked again on later ticks, since its reason may be one that goes away (see
    /// `TMStatusReason::may_pass_later`). Agreement never relies on a node voting for a value, so
    /// asking again is safe; lines 36 and 49 need it once a missing block arrives.
    Fail, // f+1 no
}

/// Why validation answered as it did. Every reason but `None` is a cause that may go away, so
/// the same proposal may pass later.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub enum TMStatusReason {
    #[default] None,
    /// A PoW block validation reads is missing here; the host fetches it.
    NeedsBlock {
        hash: zcash_primitives::block::BlockHash
    },
    /// BFT is dropped on this node, so it answers no proposal.
    BftDropped,
    /// The validate closure could not reach the thread that validates.
    ValidatorUnreachable,
    /// This node cannot derive the bootstrap genesis from its own chain yet.
    GenesisNotDerivable,
    /// The parent's certificate is here without its signatures, and no proof of it is held yet.
    CertificateUnproven,
}
impl TMStatusReason {
    /// Whether a `Fail` with this reason may become `Pass` for the same proposal later on this node.
    pub fn may_pass_later(&self) -> bool { *self != TMStatusReason::None }
}

#[derive(Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ValueId(pub [u8; 32]);
impl ValueId { pub const NIL: Self = Self([0; 32]); }
/// A value id is the hash of the TFC it names; the conversions keep the bytes as they are.
/// They stay two types because `ValueId::NIL` is a vote for no block, which no block hash is.
impl From<zcash_primitives::bft::TFCHash> for ValueId { fn from(hash: zcash_primitives::bft::TFCHash) -> Self { Self(hash.0) } }
impl From<ValueId> for zcash_primitives::bft::TFCHash { fn from(id: ValueId) -> Self { Self(id.0) } }
impl std::fmt::Display for ValueId { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { fmt_byte_str(f, &self.0) } }
impl std::fmt::Debug   for ValueId { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { fmt_prefixed_byte_str(f, "VId{", &self.0)?; write!(f, "}}") } }

/// How many of `roster` vote: the first `active_roster_max_n`, the network's roster cap.
pub fn active_roster_len(roster: &[SortedRosterMember], active_roster_max_n: usize) -> usize { usize::min(active_roster_max_n, roster.len()) }

/// The stake that decides a value out of `total_stake` active stake: the quorum every rule of the
/// engine counts against. `floor(2n/3)+1` is the smallest stake above two thirds for every `n`, so
/// two quorums always share stake that is not faulty. `2f+1` with `f = (n-1)/3` is not above two
/// thirds unless `n = 3f+1`: otherwise two quorums can share nothing but the `f` faulty members,
/// who sign both values. No stake at all gives 0.
pub fn decision_threshold(total_stake: u64) -> u64 {
    if total_stake == 0 { return 0; }
    // Written so that 2n cannot overflow.
    total_stake / 3 * 2 + total_stake % 3 * 2 / 3 + 1
}

#[derive(Debug, Default, Copy, Clone)]
pub struct PeerInfo {
    pub connected: bool,
    pub root_public_bft_key: Option<PubKeyID>,
    pub latest_status_request_height: BftHeight64,
}

pub use crate::helpers::*;
pub use crate::stp::STPAddress;
pub use crate::stp::fmt_byte_str;
pub use crate::stp::ConnectionKey;
pub use crate::stp::IdentityKeyPair;
pub use crate::stp::fmt_byte_str_rev;
pub use crate::stp::fmt_prefixed_byte_str;
pub use crate::stp::fmt_prefixed_byte_str_rev;
pub use crate::stp::CONNECT_MAGIC1_PLAIN_TEXT;
pub use crate::stp::{total_packet_payload_overhead_from_connect_magic1_inside_udp_payload, max_single_datagram_message_size};
pub use crate::stp::new_keypair_from_connect_magic1_with_seed;
pub use crate::stp::CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b;

pub const MAX_P2P_DISCOVERY_PUBKEY_SIZE: usize = 32;

pub const STP_ADDRESS_SERIALIZED_SIZE: usize = 16 + 8 + MAX_P2P_DISCOVERY_PUBKEY_SIZE; // @Volatile.
pub const STP_ADDRESS_MEMORY_SIZE: usize =
    16 /* ip */ +
     2 /* port */ +
     8 /* magic1 */ +
    32 /* noise curve25519 pk */; // @Volatile.

impl SliceWrite for STPAddress {
    fn write_to(&self, buf: &mut [u8]) -> usize {
        let key             = &self.key[..MAX_P2P_DISCOVERY_PUBKEY_SIZE];
        let port_and_magic1 = (self.port as u64 | self.magic1 << 16);

        let mut o = 0;
        o += self.ip.octets().write_to(&mut buf[o..]);
        o += port_and_magic1 .write_to(&mut buf[o..]);
        o += self.key        .write_to(&mut buf[o..]);
        o
    }
}
impl SliceRead for STPAddress {
    fn read_from(buf: &mut &[u8]) -> Option<Self> {
        let ip_bytes: [u8; 16]                       = SliceRead::read_from(buf)?;
        let port_and_magic1: u64                     = SliceRead::read_from(buf)?;
        let key: [u8; MAX_P2P_DISCOVERY_PUBKEY_SIZE] = SliceRead::read_from(buf)?;
        Some(Self {
            ip:     Ipv6Addr::from(ip_bytes),
            port:   port_and_magic1 as u16,
            magic1: port_and_magic1 >> 16,
            key:    key.to_vec(),
        })
    }
}

impl SliceWrite for TMSig    { fn write_to(&self, buf: &mut [u8]) -> usize { self.0.write_to(buf) } }
impl SliceWrite for PubKeyID { fn write_to(&self, buf: &mut [u8]) -> usize { self.0.write_to(buf) } }
impl SliceRead  for TMSig    { fn read_from(buf: &mut &[u8]) -> Option<Self> { Some(Self(SliceRead::read_from(buf)?)) } }
impl SliceRead  for PubKeyID { fn read_from(buf: &mut &[u8]) -> Option<Self> { Some(Self(SliceRead::read_from(buf)?)) } }
impl SliceWrite for BftHeight64 { fn write_to(&self, buf: &mut [u8]) -> usize { self.0.write_to(buf) } }
impl SliceRead  for BftHeight64 { fn read_from(buf: &mut &[u8]) -> Option<Self> { Some(Self(u64::read_from(buf)?)) } }

/// Sign `data` for vote namespacing: the 32-byte `namespace` (a cumulative hash of the
/// slashforks in effect at this height) is appended before signing. A nil namespace
/// (`[0; 32]`) appends nothing. Mirrored by [`TMSig::verify_with_namespace`].
fn sign_with_namespace(key: &SigningKey, data: &[u8], namespace: &VoteNamespace) -> [u8; 64] {
    if *namespace == VoteNamespace::NIL {
        key.sign(data).to_bytes()
    } else {
        let mut buf = Vec::with_capacity(data.len() + 32);
        buf.extend_from_slice(data);
        buf.extend_from_slice(&namespace.0);
        key.sign(&buf).to_bytes()
    }
}

// Stopgap budget counted in distinct STP endpoints, shared across all identities.
pub const DEFAULT_MAX_BFT_ADDRESSES: usize = 4096;

#[derive(Debug, Clone)]
pub struct BftAddressMap {
    max_addresses: usize,
    pub by_key:  HashMap<PubKeyID, HashSet<STPAddress>>,
    pub by_addr: HashMap<STPAddress, PubKeyID>,
    pub last_packet_utcs: HashMap<PubKeyID, i64>,
}
impl Default for BftAddressMap {
    fn default() -> Self { Self::with_limit(DEFAULT_MAX_BFT_ADDRESSES) }
}
impl BftAddressMap {
    pub fn new() -> Self { Self::default() }

    fn with_limit(max_addresses: usize) -> Self {
        Self { max_addresses, by_key: HashMap::new(), by_addr: HashMap::new(), last_packet_utcs: HashMap::new() }
    }

    fn remove_route(&mut self, key: PubKeyID, addr: &STPAddress) {
        self.by_addr.remove(addr);
        let routes = self.by_key.get_mut(&key).expect("reverse index has a forward route");
        routes.remove(addr);
        if routes.is_empty() {
            self.by_key.remove(&key);
            self.last_packet_utcs.remove(&key);
        }
    }

    fn insert(&mut self, roster: &HashSet<PubKeyID>, key: &PubKeyID, addr: &STPAddress) {
        if let Some(owner) = self.by_addr.get(addr).copied() {
            if owner != *key {
                if roster.contains(&owner) && !roster.contains(key) {
                    return;
                }
                self.remove_route(owner, addr);
            }
        } else if self.by_addr.len() >= self.max_addresses {
            // Spend eviction work only on the first route for a roster identity.
            if self.by_key.contains_key(key) || !roster.contains(key) {
                return;
            }
            let victim = self.by_key.iter().find(|(owner, _)| !roster.contains(*owner))
                .or_else(|| self.by_key.iter().find(|(_, routes)| routes.len() > 1));
            let Some((&owner, routes)) = victim else { return };
            let endpoint = routes.iter().next().expect("nonempty route bucket").clone();
            self.remove_route(owner, &endpoint);
        }
        self.by_key.entry(*key).or_default().insert(addr.clone());
        self.by_addr.insert(addr.clone(), *key);
    }

    pub fn get_key(&self, addr: &STPAddress) -> Option<&PubKeyID> { self.by_addr.get(addr) }

    pub fn contains_key(&self, key: &PubKeyID) -> bool { self.by_key.contains_key(key) }

    pub fn all_addrs(&self) -> impl Iterator<Item = (&STPAddress, &PubKeyID)> { self.by_addr.iter() }
}

/// A finalizer played by a test. What it sends the node arrives as from a connected peer, after
/// the transport; what the node sends it comes back here instead of going to a socket.
pub struct SyntheticBftPeer {
    pub address: STPAddress,
    /// The STP handshake hash the node holds for this connection; the identity hello signs over it.
    pub handshake_hash: [u8; 64],
    pub inbound: std::sync::mpsc::Sender<Vec<u8>>,
    pub outbound: std::sync::mpsc::Receiver<Vec<u8>>,
    /// Cleared when the node disconnects the peer. It is not reconnected.
    pub alive: Arc<std::sync::atomic::AtomicBool>,
}

struct SyntheticBftPeerLink {
    address: STPAddress,
    handshake_hash: [u8; 64],
    inbound: std::sync::mpsc::Receiver<Vec<u8>>,
    outbound: std::sync::mpsc::Sender<Vec<u8>>,
    alive: Arc<std::sync::atomic::AtomicBool>,
}

/// Picked up by the engine loop on its next pass.
static SYNTHETIC_BFT_PEERS_TO_ATTACH: Mutex<Vec<SyntheticBftPeerLink>> = Mutex::new(Vec::new());

/// Connects synthetic finalizer peer `index` to the running engine. Distinct indices are distinct
/// peers.
pub fn attach_synthetic_bft_peer(index: u16) -> SyntheticBftPeer {
    // 127.3.x.y is loopback nobody listens on (127.2 is the PoW side's), so a gossiped or dialled
    // address reaches nothing. The key's first two bytes make the ConnectionKey unique per index.
    let [hi, lo] = index.to_be_bytes();
    let mut key = vec![0x5f; 32];
    key[..2].copy_from_slice(&index.to_le_bytes());
    let address = STPAddress {
        ip: std::net::Ipv4Addr::new(127, 3, hi, lo).to_ipv6_mapped(),
        port: 8234,
        magic1: CRYPTO_MAGIC,
        key,
    };
    let mut handshake_hash = [0x5f; 64];
    handshake_hash[..2].copy_from_slice(&index.to_le_bytes());

    let (inbound_tx, inbound_rx) = std::sync::mpsc::channel();
    let (outbound_tx, outbound_rx) = std::sync::mpsc::channel();
    let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
    SYNTHETIC_BFT_PEERS_TO_ATTACH.lock().unwrap().push(SyntheticBftPeerLink {
        address: address.clone(), handshake_hash, inbound: inbound_rx, outbound: outbound_tx, alive: alive.clone(),
    });
    SyntheticBftPeer { address, handshake_hash, inbound: inbound_tx, outbound: outbound_rx, alive }
}

/// Set by a test that reads [`engine::runtime::engine_view`].
pub static PUBLISH_ENGINE_VIEW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Engine-loop passes finished, ticking or not. Three passes after an input arrives, the engine
/// has taken it in, read it and, if a tick was due, acted on it and handed out what it sent.
pub static LOOP_PASSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

// One per process: a process runs one engine. Where a test runs several, each wake gives the
// others a spurious pass, which only takes in and hands out packets.
static ENGINE_WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Start the engine loop's next pass now rather than at the end of its idle sleep, for input that
/// reaches it around the transport, such as a synthetic peer's packets. Timers still follow the
/// clock, so an early pass only takes in and hands out packets sooner. Wakes that arrive together
/// share one pass. Callable from any thread.
pub fn wake_engine() {
    ENGINE_WAKE.notify_one();
}

/// The largest value a proposer may propose. A node allocates the size a proposal names before it
/// has any of the bytes, so a proposal must not be able to name an arbitrary one.
pub const PROPOSAL_MAX_SIZE: usize = 1 << 20;

pub use shielded_transport_pigeon::{stp, native_sockets};
pub mod transport;
/// The consensus engine: a variant of Tendermint, weighted by stake, that works in bounded memory.
pub mod engine;
pub mod helpers;
