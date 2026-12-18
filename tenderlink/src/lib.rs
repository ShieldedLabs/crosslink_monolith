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



// Signed application format, also persisted with proposal signatures: STP 0.2 used
// 1184 UDP bytes - 22 crypto bytes - 8 framing bytes = 1154 application bytes.
// Do not derive this from the transport MTU: STP 1.0 fits 1179 application bytes,
// but changing these chunk boundaries invalidates signatures in existing history.
const PROPOSAL_PACKET_SIZE: usize = 1154;
const_assert!(PROPOSAL_PACKET_SIZE <= max_single_datagram_message_size(CRYPTO_MAGIC).unwrap());

// Tweak this!
const MAX_BANDWIDTH_BYTES_PER_SECOND: usize = 1_000_000;


// STP 2.0 replaced the magic1 selectors (and the Crosslink magic2); peers on the 1.x or
// 0.x selectors fail closed, so every peer upgrades together.
pub const CRYPTO_MAGIC: u64 = CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b;
// pub const CRYPTO_MAGIC: u64 = CONNECT_MAGIC1_PLAIN_TEXT;


use static_assertions::const_assert;
use std::{hash::DefaultHasher, net::{Ipv6Addr, SocketAddr, SocketAddrV6}, sync::{Arc, Mutex}};
use ed25519_zebra::{SigningKey, VerificationKeyBytes, VerificationKey};
use rand::{seq::{IndexedRandom, SliceRandom}, Rng, RngCore, SeedableRng};
use rand_chacha::ChaCha20Rng;
use rand_pcg::Lcg128CmDxsm64 as SimRng;
use snow::resolvers::CryptoResolver;
use tokio::time::Instant;
use zcash_primitives::bft::{ BftHeight64, Certificate, HashKey, HashKeys, FatPointerToTFC, TMSig, PubKeyID, TFCAndFatPointerToIt, TFC, VoteNamespace, signer_bitmap_len };

// The send tick and the peer gossip period are apparent durations: they are read through
// `zebra_debug_time::real_duration` before they are waited on. The tick is what actually puts
// proposals and votes on the wire, so a step that waits on a message has to dilate with it --
// which is why `Timeout::new` dilates Prevote and Precommit and leaves Propose real (it waits on
// the proposer's own work, not on the wire). A real 250 ms tick against a 90x-dilated 5.6 ms
// Prevote timeout expires every such step several ticks before its messages can be sent, which
// leaves the chain advancing only when a message happens to land inside a step by luck.
// `PEER_CONNECT_DURATION` stays real: it paces reconnection against a real TCP stack, not against
// the chain clock.
//
// Every read that decides a step timeout, a tick or a gossip goes through
// `zebra_debug_time::instant_now`, so a test can supply the clock and choose when each fires.
// Reconnection and the network statistics read the real clock.
const TICK_DURATION:         std::time::Duration = std::time::Duration::from_millis(250);
const PEER_GOSSIP_DURATION:  std::time::Duration = std::time::Duration::from_millis(1500);
const PEER_CONNECT_DURATION: std::time::Duration = std::time::Duration::from_millis(5000);
/// ID_HELLO is re-sent on a live session one to two of these after the last, renewing the
/// attestations long before their 24 h expiry.
const ID_HELLO_REFRESH_SECS: u64 = 3 * 60 * 60;

// NOTE: Sam and Phillip discussed forward jumps; Noise trial decryption already protects connectsions against replay attacks.
const NONCE_FORWARD_JUMP_TOLERANCE: u64 = 512;

fn is_timeout(e: std::io::ErrorKind) -> bool{
    e == std::io::ErrorKind::WouldBlock || e == std::io::ErrorKind::TimedOut
}

#[derive(Default)]
pub struct NetworkStats {
    bytes_sent: usize,
    packets_sent: usize,
    messages_processed: usize,
    process_time: std::time::Duration,
}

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

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum TMStep {
    Propose,
    Prevote,
    // ALT: extra sign step
    Precommit,
}

#[derive(Debug)]
pub struct TMDecision {
    round_i: usize,
    value: BlockValue,
    //signatures: Vec<TMSig>, // ability to prove to others e.g. those catching up
}

pub struct TMVote {
    approve: bool,
    todo_sign_bytes: [u8; 96],
}

#[derive(Clone, PartialEq, Debug)]
pub struct BlockValue(pub Vec<u8>); // NOTE (azmr): currently exactly-divided by chunk size for simplicity
impl BlockValue {
    fn id_from_value(&self, hash_keys: &HashKeys) -> ValueId { ValueId(hash_keys.value_id.hash(&self.0)) }
    fn chunks_n(&self) -> usize { self.0.len().div_ceil(PROPOSAL_CHUNK_DATA_SIZE) }
    fn chunk_o_size(&self, chunk_i: usize) -> (usize, usize) {
        let o = chunk_i * PROPOSAL_CHUNK_DATA_SIZE;
        (o, usize::min(PROPOSAL_CHUNK_DATA_SIZE, self.0.len() - o))
    }
}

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
/// Whether this node votes for a valid proposal now: the voting rule of the protocol the engine
/// runs under, which the host answers from its own view of the world. Validity is the same for
/// every node and never changes, so one answer is kept; this is one node's view at the moment it
/// asks, so the engine asks before every prevote and precommit for a value and keeps no answer.
///
/// While the answer is no the engine waits, exactly as it would had the messages that call for
/// the vote not reached it yet, and the step's timeout votes nil. Tendermint's rules are the same
/// with it as without: it only delays what a node reacts to. A decision is not a vote, and the
/// engine decides on 2f+1 precommits without asking.
#[derive(Clone)]
pub struct ClosureToCheckVote(pub Arc<dyn for<'a> Fn(&'a BlockValue)-> core::pin::Pin<Box<dyn Future<Output = bool> + Send + 'a>> + Send + Sync + 'static>);
impl std::fmt::Debug for ClosureToCheckVote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("ClosureToCheckVote(..)") }
}
#[derive(Clone)]
// Hands the host a decision this engine reached. The future resolves with the host's decided tip
// once it has reached the decision's height: that height when the host stored the decision, or a
// later one when the host had decided past it. The engine then moves to the height after the tip,
// with the roster, 32-byte vote-namespacing domain separator (the cumulative hash of slashforks in
// effect; `[0; 32]` when there are none) and quorum rule (see `decision_threshold`) it carries.
pub struct ClosureToPushDecidedBlock(pub Arc<dyn Fn(BlockValue, FatPointerToTFC)-> core::pin::Pin<Box<dyn Future<Output = HostTip> + Send>> + Send + Sync + 'static>);
impl ClosureToPushDecidedBlock {
    /// A host that stores every decision it is handed and answers with its height as the tip,
    /// the next height voting with `next_roster`: for engines run without a node.
    pub fn echo(next_roster: Vec<SortedRosterMember>, next_vote_namespace: VoteNamespace, next_strict_quorum: bool) -> Self {
        Self(Arc::new(move |_, fat_pointer| {
            let tip = HostTip {
                height: fat_pointer.get_vote_template().height,
                certificate: fat_pointer,
                next_roster: next_roster.clone(),
                next_vote_namespace,
                next_strict_quorum,
            };
            Box::pin(async move { tip })
        }))
    }
}
impl std::fmt::Debug for ClosureToPushDecidedBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("ClosureToPushDecidedBlock(..)") }
}
#[derive(Clone)]
pub struct ClosureToUpdatePeers(pub Arc<dyn Fn(Vec<PeerInfo>) -> core::pin::Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync + 'static>);
impl std::fmt::Debug for ClosureToUpdatePeers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("ClosureToUpdatePeers(..)") }
}
#[derive(Clone)]
pub struct ClosureToAccessBft(pub Arc<dyn for<'a> Fn(&'a TMState, &'a BftAddressMap) -> core::pin::Pin<Box<dyn Future<Output = ()> + Send + 'a>> + Send + Sync + 'static>);
impl std::fmt::Debug for ClosureToAccessBft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("ClosureToAccessBft(..)") }
}

/// Given a decided BFT height the engine no longer holds, synchronously return the round that
/// decided it, built from the host database exactly as the rounds ingested at startup are built,
/// or `None` if it cannot be read. The host should perform only a short database read.
#[derive(Clone)]
pub struct ClosureToFetchDecidedRound(pub Arc<dyn Fn(BftHeight64) -> Option<RoundData> + Send + Sync + 'static>);
impl std::fmt::Debug for ClosureToFetchDecidedRound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("ClosureToFetchDecidedRound(..)") }
}

/// The host's newest decided height, and the roster, vote namespace and quorum rule of the height
/// after it, as `ClosureToPushDecidedBlock` answers them. The host publishes it only once that
/// height's decision is stored, so it can read the round back (`ClosureToFetchDecidedRound`).
#[derive(Clone, Debug)]
pub struct HostTip {
    pub height: BftHeight64,
    /// The certificate the host stored. Matching only the block id would let an engine retain
    /// rejected signatures after a peer supplied a valid certificate for the same block.
    pub certificate: FatPointerToTFC,
    pub next_roster: Vec<SortedRosterMember>,
    pub next_vote_namespace: VoteNamespace,
    pub next_strict_quorum: bool,
}

/// Given the engine's height, synchronously return the host's decided tip if it has reached that
/// height, else `None`. Called once per tick, before consensus runs: an engine the tip has reached
/// takes it as decided and moves to the height after it. The host should perform only a cheap read.
#[derive(Clone)]
pub struct ClosureToReadDecidedTip(pub Arc<dyn Fn(BftHeight64) -> Option<HostTip> + Send + Sync + 'static>);
impl std::fmt::Debug for ClosureToReadDecidedTip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("ClosureToReadDecidedTip(..)") }
}

/// One WAL per signing key: every signature the key has made is in this node's WAL, up to what
/// the WAL prunes. The node relies on it never to sign a height twice: it resumes each height it
/// holds a record of, and signs nothing below the highest height it holds a record of where it
/// holds none. A key that signs from another machine, or from another WAL, defeats every local
/// rule; run each finalizer key in one place.
pub(crate) const ASSUME_ONE_WAL_PER_KEY: () = ();

/// Store this node's WAL record for a BFT height (`Wal::encode`), replacing the one stored for
/// that height before, and answer `true` once it would survive a crash. The engine sends nothing
/// it signed until the record holding it is stored, and signs nothing more while this answers
/// `false`. The host gives the records back to `entry_point` on the next start.
#[derive(Clone)]
pub struct ClosureToWriteWal(pub Arc<dyn Fn(BftHeight64, Vec<u8>) -> core::pin::Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync + 'static>);
impl std::fmt::Debug for ClosureToWriteWal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("ClosureToWriteWal(..)") }
}

/// A message this node signed at a height.
#[derive(Clone, PartialEq, Debug)]
pub enum WalMsg {
    Vote { round: u32, is_precommit: bool, value_id: ValueId },
    Proposal { round: u32, valid_round: i64, value: BlockValue },
}

impl WalMsg {
    fn round(&self) -> u32 {
        match self { WalMsg::Vote { round, .. } | WalMsg::Proposal { round, .. } => *round }
    }
}

/// What a finalizer must still know about a height after a crash: every message it signed there,
/// the value it is locked on, and its valid value together with the prevotes that made it valid.
///
/// Tendermint is safe only if no correct node signs two votes in one step or prevotes against its
/// lock. A finalizer that forgot both could, after a crash, prevote another value in a round where
/// a quorum had already locked one, and crashes alone could then decide two values at one height.
/// The prevotes travel with the valid value because a re-proposal of it is accepted only by nodes
/// that hold them, and after a crash of the whole network no node does unless it stored them.
#[derive(Clone, PartialEq, Debug)]
pub struct Wal {
    pub height: BftHeight64,
    pub msgs: Vec<WalMsg>,
    pub locked: (Option<BlockValue>, i64),
    pub valid: (Option<BlockValue>, i64),
    pub valid_prevotes: Vec<(u16, TMSig)>,
}

const WAL_VERSION: u8 = 2;
const WAL_CHECKSUM_SIZE: usize = 16;
const WAL_MSG_PREVOTE:   u8 = 0;
const WAL_MSG_PRECOMMIT: u8 = 1;
const WAL_MSG_PROPOSAL:  u8 = 2;

impl Wal {
    pub fn new(height: BftHeight64) -> Wal {
        Wal { height, msgs: Vec::new(), locked: (None, -1), valid: (None, -1), valid_prevotes: Vec::new() }
    }

    pub fn encode(&self) -> Vec<u8> {
        fn put_value(out: &mut Vec<u8>, value: &(Option<BlockValue>, i64)) {
            match value {
                (Some(value), round) if *round >= 0 => {
                    out.extend_from_slice(&round.to_le_bytes());
                    out.extend_from_slice(&(value.0.len() as u32).to_le_bytes());
                    out.extend_from_slice(&value.0);
                }
                _ => out.extend_from_slice(&(-1i64).to_le_bytes()),
            }
        }
        let mut out = Vec::new();
        out.push(WAL_VERSION);
        out.extend_from_slice(&self.height.0.to_le_bytes());
        out.extend_from_slice(&(self.msgs.len() as u32).to_le_bytes());
        for msg in &self.msgs {
            match msg {
                WalMsg::Vote { round, is_precommit, value_id } => {
                    out.push(if *is_precommit { WAL_MSG_PRECOMMIT } else { WAL_MSG_PREVOTE });
                    out.extend_from_slice(&round.to_le_bytes());
                    out.extend_from_slice(&value_id.0);
                }
                WalMsg::Proposal { round, valid_round, value } => {
                    out.push(WAL_MSG_PROPOSAL);
                    out.extend_from_slice(&round.to_le_bytes());
                    out.extend_from_slice(&valid_round.to_le_bytes());
                    out.extend_from_slice(&(value.0.len() as u32).to_le_bytes());
                    out.extend_from_slice(&value.0);
                }
            }
        }
        put_value(&mut out, &self.locked);
        put_value(&mut out, &self.valid);
        out.extend_from_slice(&(self.valid_prevotes.len() as u16).to_le_bytes());
        for (roster_i, sig) in &self.valid_prevotes {
            out.extend_from_slice(&roster_i.to_le_bytes());
            out.extend_from_slice(&sig.0);
        }
        let checksum = Self::checksum(&out);
        out.extend_from_slice(&checksum);
        out
    }

    // A flipped bit in a stored vote's value id would otherwise read back as a vote for another
    // value, which the node then sends again: a second vote in that step.
    fn checksum(body: &[u8]) -> [u8; WAL_CHECKSUM_SIZE] {
        let hash = blake3::Hasher::new_derive_key("Tenderlink WAL Record Checksum").update(body).finalize();
        hash.as_bytes()[..WAL_CHECKSUM_SIZE].try_into().unwrap()
    }

    /// `None` for anything `encode` cannot have written.
    pub fn decode(bytes: &[u8]) -> Option<Wal> {
        fn take<'a>(buf: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
            if buf.len() < n { return None; }
            let (head, rest) = buf.split_at(n);
            *buf = rest;
            Some(head)
        }
        fn take_n<const N: usize>(buf: &mut &[u8]) -> Option<[u8; N]> { take(buf, N)?.try_into().ok() }
        fn take_bytes(buf: &mut &[u8]) -> Option<BlockValue> {
            let len = u32::from_le_bytes(take_n(buf)?) as usize;
            if len > PROPOSAL_MAX_SIZE { return None; }
            Some(BlockValue(take(buf, len)?.to_vec()))
        }
        fn take_value(buf: &mut &[u8]) -> Option<(Option<BlockValue>, i64)> {
            let round = i64::from_le_bytes(take_n(buf)?);
            match round {
                -1 => Some((None, -1)),
                0..=0xFFFF_FFFF => Some((Some(take_bytes(buf)?), round)),
                _ => None,
            }
        }

        let (body, checksum) = bytes.split_at_checked(bytes.len().checked_sub(WAL_CHECKSUM_SIZE)?)?;
        if checksum != Self::checksum(body) { return None; }
        let buf = &mut &body[..];
        if take_n::<1>(buf)?[0] != WAL_VERSION { return None; }
        let height = BftHeight64(u64::from_le_bytes(take_n(buf)?));
        let msgs_n = u32::from_le_bytes(take_n(buf)?) as usize;
        let mut msgs = Vec::with_capacity(msgs_n.min(buf.len()));
        for _ in 0..msgs_n {
            let kind = take_n::<1>(buf)?[0];
            let round = u32::from_le_bytes(take_n(buf)?);
            msgs.push(match kind {
                WAL_MSG_PREVOTE | WAL_MSG_PRECOMMIT => WalMsg::Vote { round, is_precommit: kind == WAL_MSG_PRECOMMIT, value_id: ValueId(take_n(buf)?) },
                WAL_MSG_PROPOSAL => {
                    let valid_round = i64::from_le_bytes(take_n(buf)?);
                    if valid_round < -1 || valid_round >= round as i64 { return None; }
                    WalMsg::Proposal { round, valid_round, value: take_bytes(buf)? }
                }
                _ => return None,
            });
        }
        let locked = take_value(buf)?;
        let valid = take_value(buf)?;
        let prevotes_n = u16::from_le_bytes(take_n(buf)?) as usize;
        let mut valid_prevotes = Vec::with_capacity(prevotes_n.min(buf.len()));
        for _ in 0..prevotes_n {
            valid_prevotes.push((u16::from_le_bytes(take_n(buf)?), TMSig(take_n(buf)?)));
        }
        if !buf.is_empty() { return None; }
        Some(Wal { height, msgs, locked, valid, valid_prevotes })
    }
}

pub fn round_data_to_fat_pointer(round_data: &RoundData, roster: &[SortedRosterMember]) -> FatPointerToTFC {
    let vote_for_block_without_finalizer_public_key: [u8; zcash_primitives::bft::BFT_INFO_SIZE];
    {
        let mut sign_data = [0; zcash_primitives::bft::BFT_INFO_SIZE];
        round_data.proposal_id.0.write_to(&mut sign_data[0..32]);
        round_data.height.write_to(&mut sign_data[32..]);
        (round_data.round | PRECOMMIT_ROUND_BIT).write_to(&mut sign_data[40..]);
        vote_for_block_without_finalizer_public_key = sign_data;
    }

    // Only the active part of the roster votes, so a signer's index in it is its position in the
    // certificate's bitmap.
    let active_n = active_roster_len(roster, round_data.active_roster_max_n);
    let signed = round_data.msg_val_sigs
        .iter()
        .take(active_n)
        .map(|x| &x[1])
        .enumerate()
        .filter(|(_, (value_id, commit_signature))| *value_id == round_data.proposal_id && *commit_signature != TMSig::NIL)
        // The legacy engine signs without a context, so its certificates verify under no hot
        // key (PoC shortcut S9).
        .map(|(roster_i, (_, commit_signature))| (roster_i, (&zcash_primitives::bft::scheme::Signature::Ed25519(commit_signature.0)).into()));
    let certificate = Certificate::from_signers(signer_bitmap_len(round_data.active_roster_max_n), signed)
        .expect("increasing indices below the roster cap fit its bitmap");
    FatPointerToTFC { vote_for_block_without_finalizer_public_key, certificate }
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
}
impl TMStatusReason {
    /// Whether a `Fail` with this reason may become `Pass` for the same proposal later on this node.
    pub fn may_pass_later(&self) -> bool { *self != TMStatusReason::None }
}

/// What `check_and_incorporate_msg` did with a message.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum MsgStatus {
    /// Taken, or already held.
    Pass,
    /// Refused.
    Fail,
    /// A value vote stored before any chunk of the round's proposal arrived, so whether it is for
    /// the proposal is not known yet.
    StoredBeforeProposal,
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

#[derive(Debug, Clone)]
pub struct RoundData {
    pub height: BftHeight64,
    pub round: u32,
    // parallel with sorted roster arrays
    // TODO: keep parallel with each other, but be sparse in members
    pub proposal: BlockValue,
    pub proposal_valid_round: i64,
    pub proposal_sigs: Vec<TMSig>,
    pub proposal_sigs_n: usize, // filling sigs with random-access
    pub proposal_id: ValueId,
    /// The latest answer on the proposal's validity. Only `Pass` is kept for good; any other answer
    /// is asked again on the next `bft_update` (see `proposal_is_valid`).
    pub proposal_checked_validity: (TMStatus, TMStatusReason),
    /// Whether `proposal_checked_validity` was answered in the current `bft_update` pass, so the
    /// conditions of one pass ask the closure at most once.
    pub proposal_validity_asked_this_pass: bool,
    // TODO: handle early outs because of this
    pub proposal_is_faulty: bool,

    // TODO: we may be able to compress valueid, but we do need to track it before we have the proposal
    pub msg_val_sigs: Vec<[(ValueId, TMSig); 2]>, // prevote then precommit
    // NIL votes are stored apart from value votes: a finalizer that restarts mid-height can
    // legitimately sign both (e.g. NIL this life, a value last life), so NIL + value is not
    // equivocation -- only two different *value* votes are. Both slots count toward the tallies.
    pub msg_nil_sigs: Vec<[TMSig; 2]>, // prevote then precommit
    // A finalizer's latest value vote that is not the one in `msg_val_sigs`: it signed two values in
    // the step. `msg_val_sigs` keeps its vote for the proposal we hold when it has one, so this is its
    // vote for something else. It adds nothing to `counts`, which already has the finalizer from its
    // other vote. It is read when asking how much stake is behind one particular value: a 2f+1 for a
    // value we do not hold must not be hidden by what the same finalizers also signed. Newest wins,
    // so a finalizer cannot fill memory, and may be shorter than `msg_val_sigs` (see `other_vote`).
    pub msg_other_sigs: Vec<[(ValueId, TMSig); 2]>, // prevote then precommit
    pub roster: Vec<SortedRosterMember>,

    pub counts: ConsensusCounts,
    // TODO: can probably do this from whether *our* node has a valid value
    // TODO: by round or for whole state?
    pub active_timeout: Option<Timeout>,
    pub timeout_triggered: [bool; 2],

    /// Vote-namespacing domain separator for this round's height: a cumulative hash of the
    /// slashforks in effect (nil `[0; 32]` when there are none → no-op, backwards compatible).
    /// Mixed into all signed payloads at this height. Set from the per-height value supplied
    /// externally (copied from [`TMState::vote_namespace`] at creation, or from ingest data).
    pub vote_namespace: VoteNamespace,
    /// Whether this height decides by the strict quorum rather than `2f+1` (see
    /// [`decision_threshold`]). Supplied per height like `vote_namespace`.
    pub strict_quorum: bool,
    /// The network's roster cap: only the first this-many of `roster` vote. Copied from
    /// [`TMState::active_roster_max_n`] at creation, or set by whoever builds ingest data. Zero
    /// in `EMPTY`, so a builder that forgets it gets a round nobody votes in, not a guess.
    pub active_roster_max_n: usize,
}
impl RoundData {
    pub const EMPTY: RoundData = RoundData {
        height: BftHeight64(0),
        round: 0,
        proposal: BlockValue(Vec::new()), // NOTE(azmr): don't alloc until we know the size (signed by proposer)
        proposal_valid_round: -1,
        proposal_sigs: Vec::new(),
        proposal_sigs_n: 0,
        proposal_id: ValueId::NIL,
        proposal_checked_validity: (TMStatus::Fail, TMStatusReason::None),
        proposal_validity_asked_this_pass: false,
        proposal_is_faulty: false,
        // TODO: probably put both step messages next to each other
        msg_val_sigs: Vec::new(),
        msg_nil_sigs: Vec::new(),
        msg_other_sigs: Vec::new(),
        roster: Vec::new(),
        counts: ConsensusCounts::ZERO,

        active_timeout: None,
        timeout_triggered: [false;2],
        vote_namespace: VoteNamespace::NIL,
        strict_quorum: false,
        active_roster_max_n: 0,
    };

    fn has_full_proposal(&self) -> bool {
        self.proposal_sigs_n > 0 && self.proposal_sigs_n == self.proposal_sigs.len()
    }

    fn other_vote(&self, roster_i: usize, is_precommit: usize) -> (ValueId, TMSig) {
        self.msg_other_sigs.get(roster_i).map_or((ValueId::NIL, TMSig::NIL), |votes| votes[is_precommit])
    }

    fn set_other_vote(&mut self, roster_i: usize, is_precommit: usize, vote: (ValueId, TMSig)) {
        if self.msg_other_sigs.len() <= roster_i {
            self.msg_other_sigs.resize(roster_i + 1, [(ValueId::NIL, TMSig::NIL); 2]);
        }
        self.msg_other_sigs[roster_i][is_precommit] = vote;
    }

    /// Stake of the active roster that voted for exactly `value_id` in this step, whatever else the
    /// same finalizers signed.
    fn stake_voting_for(&self, is_precommit: usize, value_id: ValueId) -> u64 {
        let roster_n = active_roster_len(&self.roster, self.active_roster_max_n).min(self.msg_val_sigs.len());
        (0..roster_n).filter(|&i| {
            let (val_id, val_sig) = self.msg_val_sigs[i][is_precommit];
            let (other_id, other_sig) = self.other_vote(i, is_precommit);
            (val_id == value_id && val_sig != TMSig::NIL) || (other_id == value_id && other_sig != TMSig::NIL)
        }).map(|i| self.roster[i].stake).sum()
    }

    /// Makes `msg_val_sigs` hold every finalizer's vote for `value_id` that we have, moving what was
    /// there to `msg_other_sigs`. `counts` is stale afterwards.
    fn prefer_votes_for(&mut self, value_id: ValueId) {
        for roster_i in 0..self.msg_val_sigs.len() {
            for is_precommit in 0..2 {
                let other = self.other_vote(roster_i, is_precommit);
                if other.0 == value_id && other.1 != TMSig::NIL {
                    let displaced = self.msg_val_sigs[roster_i][is_precommit];
                    self.msg_val_sigs[roster_i][is_precommit] = other;
                    self.set_other_vote(roster_i, is_precommit, displaced);
                }
            }
        }
    }

    fn recount(&mut self, roster: &[SortedRosterMember]) {
        let mut counts = ConsensusCounts::ZERO;
        for (roster_i, sig) in self.msg_val_sigs.iter().enumerate() {
            counts = counts + ConsensusCounts::from(&(*sig, self.msg_nil_sigs[roster_i], roster[roster_i].stake, self.proposal_id));
        }
        self.counts = counts;
    }

    /// The decision quorum of the active roster's stake, as `bft_update` computes it.
    fn big_threshold(&self, roster: &[SortedRosterMember]) -> u64 {
        let total: u64 = roster[..active_roster_len(roster, self.active_roster_max_n)].iter().map(|m| m.stake).sum();
        decision_threshold(total, self.strict_quorum)
    }

    /// Whether the proposal we hold has a quorum of precommits: it is decided, whether or not we
    /// have its bytes yet. Not before the proposal is known, when every value vote is
    /// provisionally for it.
    pub fn proposal_is_certified(&self, roster: &[SortedRosterMember]) -> bool {
        let big_threshold = self.big_threshold(roster);
        self.proposal_id != ValueId::NIL && big_threshold > 0 && big_threshold <= self.counts.yes_precommits
    }

    /// Throws away the bytes received for the proposal, keeping which proposal it is.
    fn restart_proposal_assembly(&mut self) {
        self.proposal                  = BlockValue(Vec::new());
        self.proposal_sigs             = Vec::new();
        self.proposal_sigs_n           = 0;
        self.proposal_checked_validity = (TMStatus::Fail, TMStatusReason::None);
        self.proposal_validity_asked_this_pass = false;
        self.proposal_is_faulty        = false;
    }

    /// A conflicting chunk that arrives before the certificate flags a whole proposal faulty without
    /// touching its bytes, and once those are the real ones every honest chunk is a repeat, so the
    /// chunk path never revisits the flag. Once certified, the bytes are whatever hashes to the id:
    /// keep them if they do and fetch them again if they do not.
    fn settle_faulty_if_certified(&mut self, roster: &[SortedRosterMember], hash_keys: &HashKeys) {
        if !self.proposal_is_faulty || !self.has_full_proposal() || !self.proposal_is_certified(roster) {
            return;
        }
        if self.proposal.id_from_value(hash_keys) == self.proposal_id {
            self.proposal_is_faulty        = false;
            self.proposal_checked_validity = (TMStatus::Fail, TMStatusReason::None);
            self.proposal_validity_asked_this_pass = false;
        } else {
            tracing::warn!(name: "bft.proposal_hash_mismatch", height = self.height.0, round = self.round, proposal = %self.proposal_id, "Restarting decided proposal assembly");
            self.restart_proposal_assembly();
        }
    }

    /// Called when a precommit for `value_id` has just been stored. If `value_id` is not the proposal
    /// we hold and now has a quorum of precommits, it is decided, so it replaces ours: the votes
    /// stay, the bytes of ours go, and its bytes are taken as they arrive. Only one value can reach
    /// a strict two-thirds quorum while less than a third of the stake is faulty, and a value that
    /// has is never given up for another. Under `2f+1` that holds only when the stake is `3f+1`:
    /// otherwise `f` equivocators can bring two values to `2f+1`, which is why the strict quorum
    /// replaces it from FeaturenetUpgrade2.
    fn adopt_if_certified(&mut self, value_id: ValueId, roster: &[SortedRosterMember]) -> bool {
        if self.proposal_id == ValueId::NIL || self.proposal_id == value_id || self.proposal_is_certified(roster) {
            return false;
        }
        let big_threshold = self.big_threshold(roster);
        if big_threshold == 0 || self.stake_voting_for(1, value_id) < big_threshold {
            return false;
        }
        tracing::debug!(name: "bft.certified_proposal_adopted", height = self.height.0, round = self.round, proposal = %value_id, previous = %self.proposal_id);
        self.prefer_votes_for(value_id);
        self.restart_proposal_assembly();
        self.proposal_id          = value_id;
        self.proposal_valid_round = -1;
        self.recount(roster);
        true
    }

    /// The same question asked of every value we hold a precommit for, for when the proposal has
    /// only just become known and the precommits were already here.
    fn adopt_any_certified(&mut self, roster: &[SortedRosterMember]) -> bool {
        for roster_i in 0..self.msg_val_sigs.len() {
            for (value_id, sig) in [self.msg_val_sigs[roster_i][1], self.other_vote(roster_i, 1)] {
                if sig != TMSig::NIL && self.adopt_if_certified(value_id, roster) {
                    return true;
                }
            }
        }
        false
    }

    fn flush_for_amnesiac_proposer(&mut self, value_id: ValueId, valid_round: i64, roster: &[SortedRosterMember], proposal_size: u32) {
        let roster_n = active_roster_len(roster, self.active_roster_max_n);
        *self = RoundData {
            height:               self.height,
            round:                self.round,
            proposal_id:          value_id,
            proposal_valid_round: valid_round,
            msg_val_sigs:         vec![[(ValueId::NIL, TMSig::NIL); 2]; roster_n],
            msg_nil_sigs:         vec![[TMSig::NIL; 2]; roster_n],
            msg_other_sigs:       vec![[(ValueId::NIL, TMSig::NIL); 2]; roster_n],
            roster:               Vec::from(&roster[0..roster_n]),
            active_timeout:       self.active_timeout.clone(),
            timeout_triggered:    self.timeout_triggered,
            vote_namespace:       self.vote_namespace, // current height's namespace
            strict_quorum:        self.strict_quorum,
            active_roster_max_n:  self.active_roster_max_n,
            ..RoundData::EMPTY
        };
        self.proposal.0    = vec![0;          proposal_size as usize];
        self.proposal_sigs = vec![TMSig::NIL; self.proposal.chunks_n()];
    }
    // A decided round read back from storage has no valid round, since zebra-state keeps only the
    // block, the certificate and the chunk signatures. But the proposer signed the valid round into
    // every chunk header, and a peer that is behind checks each chunk it is served against that
    // header, so serving the round with -1 after a restart gets every chunk refused. Find the valid
    // round the first chunk's signature verifies under: one signature check for most decisions above
    // round 0, and none for round 0, which can only cite -1.
    //
    // The roster cap is the engine's: a restored round is built without one (`EMPTY` holds 0).
    fn recover_proposal_valid_round(&mut self, hash_keys: &HashKeys, active_roster_max_n: usize) {
        if self.round == 0 || self.proposal_valid_round != -1 || self.roster.is_empty() { return; }
        let Some(chunk_i) = self.proposal_sigs.iter().position(|sig| *sig != TMSig::NIL) else { return; };
        if chunk_i >= self.proposal.chunks_n() { return; }
        let (Some(_), proposer) = TMState::proposer_from_height_round(hash_keys, &self.roster, active_roster_max_n, self.height, self.round) else { return; };
        let (chunk_o, chunk_size) = self.proposal.chunk_o_size(chunk_i);
        let mut signed_data = vec![0u8; PacketProposalChunkHeader::SERIALIZED_SIZE + chunk_size];
        signed_data[PacketProposalChunkHeader::SERIALIZED_SIZE..].copy_from_slice(&self.proposal.0[chunk_o..chunk_o + chunk_size]);
        // Most recent rounds first, and not thousands back, so a corrupt entry cannot stall startup.
        for valid_round in std::iter::once(-1).chain((0..self.round as i64).rev().take(4096)) {
            PacketProposalChunkHeader {
                chunk_i: chunk_i as u32, proposal_size: self.proposal.0.len() as u32, round: self.round,
                valid_round, height: self.height, proposal_id: self.proposal_id,
            }.write_to(&mut signed_data);
            if self.proposal_sigs[chunk_i].verify_with_namespace(proposer, &signed_data, &self.vote_namespace).is_ok() {
                self.proposal_valid_round = valid_round;
                return;
            }
        }
    }
    fn has_enough_info_to_determine_validity(&self) -> bool {
        self.proposal_is_faulty || self.has_full_proposal()
    }
    /// Whether the proposal is valid. `Pass` is kept for good. Any other answer holds for the rest
    /// of this `bft_update` pass only, and the next pass asks again: a `Fail` may turn into a
    /// `Pass` once, say, a missing PoW block arrives, and lines 36 and 49 must see that.
    async fn proposal_is_valid(&mut self, validate_closure: ClosureToValidateProposedBlock) -> TMStatus {
        // TODO: may want to start doing some of these on < proposal_chunks_n, i.e. shortcut known-invalid
        if self.proposal_checked_validity.0 != TMStatus::Pass && !self.proposal_validity_asked_this_pass {
            if self.proposal_is_faulty {
                self.proposal_checked_validity = (TMStatus::Fail, TMStatusReason::None);
                self.proposal_validity_asked_this_pass = true;
            } else if self.has_full_proposal() {
                self.proposal_checked_validity = validate_closure.0(&self.proposal).await;
                self.proposal_validity_asked_this_pass = true;
            }
        }
        self.proposal_checked_validity.0
    }

    /// Starts a new `bft_update` pass: an answer other than `Pass` is asked again.
    fn forget_unsettled_validity(&mut self) {
        self.proposal_validity_asked_this_pass = false;
    }
}

enum TMMsgData {
    Proposal(BlockValue, i64),
    Prevote(ValueId),
    Precommit(ValueId),
}
pub struct TMMsg {
    height: BftHeight64,
    round: u32,
    data: TMMsgData, // ALT: byteslice + step distinguisher
    sig: TMSig,
}

#[derive(Clone, Copy, PartialEq)]
pub struct ConsensusCounts {
    pub anys: u64,
    pub prevotes: u64, // nil_prevotes + yes_prevotes + prevotes for a different value
    pub nil_prevotes: u64,
    pub yes_prevotes: u64,
    pub precommits: u64, // nil_precommits + yes_precommits + precommits for a different value
    pub yes_precommits: u64,
}
impl ConsensusCounts {
    const ZERO: Self = Self {
        anys: 0,
        prevotes: 0,
        precommits: 0,
        yes_prevotes: 0,
        yes_precommits: 0,
        nil_prevotes: 0,
    };
}
impl std::ops::Add for ConsensusCounts {
    type Output = Self;
    fn add(self, rhs: ConsensusCounts) -> ConsensusCounts {
        ConsensusCounts {
            anys:           self.anys           + rhs.anys,
            prevotes:       self.prevotes       + rhs.prevotes,
            nil_prevotes:   self.nil_prevotes   + rhs.nil_prevotes,
            yes_prevotes:   self.yes_prevotes   + rhs.yes_prevotes,
            precommits:     self.precommits     + rhs.precommits,
            yes_precommits: self.yes_precommits + rhs.yes_precommits,
        }
    }
}
impl std::ops::Sub for ConsensusCounts {
    type Output = Self;
    fn sub(self, rhs: ConsensusCounts) -> ConsensusCounts {
        ConsensusCounts {
            anys:           self.anys           - rhs.anys,
            prevotes:       self.prevotes       - rhs.prevotes,
            nil_prevotes:   self.nil_prevotes   - rhs.nil_prevotes,
            yes_prevotes:   self.yes_prevotes   - rhs.yes_prevotes,
            precommits:     self.precommits     - rhs.precommits,
            yes_precommits: self.yes_precommits - rhs.yes_precommits,
        }
    }
}
// One finalizer's contribution: its value votes, its nil votes, its stake, and the round's proposal.
impl From<&([(ValueId, TMSig); 2], [TMSig; 2], u64, ValueId)> for ConsensusCounts {
    fn from(val: &([(ValueId, TMSig); 2], [TMSig; 2], u64, ValueId)) -> ConsensusCounts {
        let (val, nil, stake, proposal_id) = val;
        let has_sigs     = [(val[0].1 != TMSig::NIL) as usize, (val[1].1 != TMSig::NIL) as usize];
        let has_nil_sigs = [(nil[0]   != TMSig::NIL) as usize, (nil[1]   != TMSig::NIL) as usize];
        let has_any_sigs = has_sigs[0] | has_sigs[1] | has_nil_sigs[0] | has_nil_sigs[1]; // TODO: confirm prevote + precommit from the same person counts as 1

        // A dual voter (NIL + value in the same step) counts once toward the any-vote
        // totals but toward both the nil and yes tallies, so nv+yv can exceed v; every
        // condition consumes each count independently, so the overlap is harmless.
        //
        // A vote for a value other than the round's proposal is a vote all the same: it counts toward
        // the any-vote totals, which is what lines 34, 47 and 55 wait on, and toward neither tally.
        // When the proposer signs two values the finalizers can split over them, and a node that
        // counted only its own side would never see 2f+1 votes and never time the step out. Until
        // the proposal is known every value vote is taken to be for it; the tally is redone when the
        // proposal arrives.
        let is_for_proposal = |value_id: ValueId| (*proposal_id == ValueId::NIL || value_id == *proposal_id) as usize;
        let mut status = [[0,0], [0,0]];
        status[0][1] = has_sigs[0] & is_for_proposal(val[0].0);
        status[1][1] = has_sigs[1] & is_for_proposal(val[1].0);
        status[0][0] |= has_nil_sigs[0];
        status[1][0] |= has_nil_sigs[1];

        ConsensusCounts {
            anys: has_any_sigs as u64 * stake,
            prevotes: (has_sigs[0] | has_nil_sigs[0]) as u64 * stake,
            nil_prevotes: status[0][0] as u64 * stake,
            yes_prevotes: status[0][1] as u64 * stake,
            precommits: (has_sigs[1] | has_nil_sigs[1]) as u64 * stake,
            yes_precommits: status[1][1] as u64 * stake,
        }
    }
}
impl std::fmt::Debug for ConsensusCounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Counts {{ a:{}  v:{} (nv:{} yv:{})  c:{} (yc:{}) }}",
            self.anys,
            self.prevotes,
            self.nil_prevotes,
            self.yes_prevotes,
            self.precommits,
            self.yes_precommits,
        )
    }
}


fn roster_i_from_pub_key(roster: &[SortedRosterMember], pub_key: PubKeyID) -> Option<usize> {
    roster.iter().position(|m| m.pub_key == pub_key)
}

#[derive(Debug, Clone)]
pub struct Timeout { time: Instant, height: BftHeight64, round: u32, step: TMStep }
impl Timeout {
    fn new(now: Instant, height: BftHeight64, round: u32, step: TMStep) -> Timeout {
        use std::time::Duration;
        let timeout = match step {
            // Note(Sam): These timeout should be tuned to match the maximum network load block time. An additional
            // virtue of a short block time that I had not considered is that it hides round stalls better.
            // A TFC is one small packet (sigma headers + sigs), so propose only needs to
            // cover one proposal RTT plus validation; prevote/precommit cover one vote-gossip
            // RTT. The +500 ms/round ramp remains the safety valve for slow rounds.
            TMStep::Propose   => Duration::from_millis(2000) + round * Duration::from_millis(500),
            TMStep::Prevote   => Duration::from_millis(500)  + round * Duration::from_millis(500),
            TMStep::Precommit => Duration::from_millis(500)  + round * Duration::from_millis(500),
        };
        // A step's timeout dilates exactly when the thing it waits for dilates.
        //
        // Prevote and Precommit wait on vote gossip, which leaves on the send tick, and the tick
        // is dilated: they are apparent durations, divided by the multiplier so the rounds pace
        // against the dilated chain the way they would against a real one.
        //
        // Propose waits on the proposer instead: reading the chain, building the block and one
        // delivery of it. That is real work on a real state service and costs the same wall time
        // however fast the chain clock runs, so dilating this step only makes every proposal late
        // by construction. On a debug build under mining load it measures around 1.2 s, with a
        // tail past 6 s, which is what the 2 s base and the 500 ms/round ramp were tuned to cover.
        //
        // All of this is the identity when dilation is off.
        let timeout = match step {
            TMStep::Propose => timeout,
            TMStep::Prevote | TMStep::Precommit => zebra_debug_time::real_duration(timeout),
        };

        Timeout{ time: now + timeout, height, round, step }
    }
}


/// How many of `roster` vote: the first `active_roster_max_n`, the network's roster cap.
pub fn active_roster_len(roster: &[SortedRosterMember], active_roster_max_n: usize) -> usize { usize::min(active_roster_max_n, roster.len()) }
fn total_roster_len(roster: &[SortedRosterMember])  -> usize { roster.len() }

// Tendermint line 28 needs 2f+1 prevotes for the value in the round the proposal cites, vr, not in the
// current round: nobody can cast the first current-round yes prevote for a re-proposal, so counting the
// current round leaves split locks with no way out. The count is bound to the value rather than to round
// vr's proposal, because a node can hold a round's prevotes without ever receiving its proposal, and
// until the proposal arrives the stored prevotes may name several values. Stake and threshold both come
// from round vr's own roster. Stored votes were signature-checked on arrival.
fn has_prevote_certificate(rounds_data: &[RoundData], height: BftHeight64, round: u32, vr: i64, value_id: ValueId) -> bool {
    let Ok(vr) = u32::try_from(vr) else { return false; };
    if vr >= round { return false; }
    let Ok(vr_i) = rounds_data.binary_search_by_key(&(height, vr), |el| (el.height, el.round)) else { return false; };
    let rd = &rounds_data[vr_i];

    let roster_n = active_roster_len(&rd.roster, rd.active_roster_max_n);
    let total_stake: u64 = rd.roster[..roster_n].iter().map(|m| m.stake).sum();
    if total_stake == 0 { return false; }
    let value_stake = rd.stake_voting_for(0, value_id);

    decision_threshold(total_stake, rd.strict_quorum) <= value_stake
}

/// The stake that decides a value out of `total_stake` active stake: the quorum every rule of the
/// engine counts against. `2f+1` with `f = (n-1)/3` is the smallest stake above two thirds only
/// when `n = 3f+1`; for `3f+2` and `3f+3` two quorums can share nothing but the `f` faulty
/// members, who sign both values. The strict quorum, `floor(2n/3)+1`, is the smallest stake above
/// two thirds for every `n`, so two quorums always share stake that is not faulty. Which applies
/// is chosen per height by the caller: the strict quorum from FeaturenetUpgrade2. A roster small
/// enough that `f` is 0 needs all of its stake either way; none at all gives 0.
pub fn decision_threshold(total_stake: u64, strict_quorum: bool) -> u64 {
    let f = TMState::f_from_n(total_stake.max(1));
    if f == 0 {
        total_stake
    } else if strict_quorum {
        // floor(2n/3) + 1, written so that 2n cannot overflow.
        total_stake / 3 * 2 + total_stake % 3 * 2 / 3 + 1
    } else {
        2*f + 1
    }
}



pub const RECENT_COMMIT_ROUND_CACHE_LIMIT: usize = 1024;
const FETCHED_DECIDED_ROUND_MEMO_LIMIT: usize = 16;
const DECIDED_ROUND_FETCH_RETRY: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug)]
pub struct TMState {
    pub hash_keys: HashKeys,
    pub my_port: u16,
    pub my_signing_key: SigningKey,
    pub my_pub_key: PubKeyID,
    pub round: u32,
    pub step: TMStep,
    /// basically the chain of agreed blocks
    pub height: BftHeight64,
    /// Vote-namespacing domain separator for the current [`height`](Self::height): a cumulative
    /// hash of the slashforks in effect (nil `[0; 32]` when none → backwards compatible). Supplied
    /// externally per height (initial value at startup; updated from the decided-block closure's
    /// return when the height advances), and copied into each [`RoundData`] as rounds are created.
    pub vote_namespace: VoteNamespace,
    /// The network's roster cap: only the first this-many roster members vote.
    pub active_roster_max_n: usize,
    /// Whether the current height decides by the strict quorum; supplied and copied as
    /// [`vote_namespace`](Self::vote_namespace) is.
    pub strict_quorum: bool,
    /// most recent "possible decision value" - successful proposal + prevote
    /// when valid_value was updated
    pub valid_value_round: (Option<BlockValue>, i64), // TODO
    /// last value sent for precommit // TODO: non-nil only?
    /// last round on which a *non-nil* value was sent
    pub locked_value_round: (Option<BlockValue>, i64), // TODO

    /// Everything this node has signed at the current height, as the WAL holds it.
    pub own_msgs: Vec<WalMsg>,
    /// The stored records of heights above the current one, taken in as the node reaches them.
    /// Only a start whose decided chain ended below heights it had voted at has any.
    wal_ahead: Vec<Wal>,
    /// The height up to which this node signs nothing where it holds no readable WAL record: the
    /// highest height of any WAL record it was started with, readable or not, since its key has
    /// signed there ([ASSUME_ONE_WAL_PER_KEY]), or the host's [TMState::signing_floor] if higher.
    signed_up_to: Option<BftHeight64>,
    /// A height the host knows TFCs up to will be decided without this node, set before `start`:
    /// the last TFC of a chain prefix being imported. Up to it, at a height the node holds no
    /// readable WAL record of, it signs nothing, so it never decides a TFC of its own there that
    /// races the one being loaded.
    pub signing_floor: Option<BftHeight64>,
    /// The heights, from the current one up, whose stored record was read at start.
    wal_held: Vec<BftHeight64>,

    pub rounds_data: Vec<RoundData>,

    /// A contiguous window of decided heights, beginning at the first entry's height.
    pub recent_commit_round_cache: Vec<RoundData>,
    pub recent_commit_round_cache_limit: usize,
    // FIFO of old host reads, including misses until their retry deadline. Both are bounded.
    fetched_decided_rounds: Vec<(BftHeight64, Option<RoundData>, std::time::Instant)>,

    /// Dedup for the always-on sig-fault print: one line per distinct
    /// (height, round, claimed roster_i, packet_type). Re-delivered dead votes
    /// would otherwise flood, and a global time cap hides all but the first
    /// failing index in each packet.
    sig_fault_printed: std::collections::HashSet<(BftHeight64, u32, usize, u8)>,

    propose_closure: ClosureToProposeNewBlock,
    validate_closure: ClosureToValidateProposedBlock,
    /// Set by `entry_point`; `init` leaves one that always says yes, for engines with no host chain.
    check_vote_closure: ClosureToCheckVote,
    push_block_closure: ClosureToPushDecidedBlock,

    update_peers_cmd_closure: ClosureToUpdatePeers,
    bft_access_closure: ClosureToAccessBft,
    fetch_decided_round_closure: ClosureToFetchDecidedRound,
    write_wal_closure: ClosureToWriteWal,
    /// Set by `entry_point`; `init` leaves one that gives nothing, for engines with no host chain.
    read_tip_closure: ClosureToReadDecidedTip,
}

impl TMState {
    fn init(
        my_signing_key: SigningKey, my_pub_key: PubKeyID, my_port: u16, active_roster_max_n: usize,
        propose_closure: ClosureToProposeNewBlock,
        validate_closure: ClosureToValidateProposedBlock,
        push_block_closure: ClosureToPushDecidedBlock,
        update_peers_cmd_closure: ClosureToUpdatePeers,
        bft_access_closure: ClosureToAccessBft,
        fetch_decided_round_closure: ClosureToFetchDecidedRound,
        write_wal_closure: ClosureToWriteWal,
    ) -> Self {
        Self {
            hash_keys: HashKeys::default(),
            my_port,
            my_signing_key,
            my_pub_key,
            round: 0,
            step: TMStep::Propose,
            height: BftHeight64(0),
            vote_namespace: VoteNamespace::NIL,
            active_roster_max_n,
            strict_quorum: false,
            valid_value_round: (None, -1), // TODO: is this actually protocol-relevant or just a cache?
            locked_value_round: (None, -1),
            own_msgs: Vec::new(),
            wal_ahead: Vec::new(),
            signed_up_to: None,
            signing_floor: None,
            wal_held: Vec::new(),

            rounds_data: Vec::new(),
            recent_commit_round_cache: Vec::new(),
            recent_commit_round_cache_limit: RECENT_COMMIT_ROUND_CACHE_LIMIT,
            fetched_decided_rounds: Vec::new(),
            sig_fault_printed: std::collections::HashSet::new(),

            propose_closure,
            validate_closure,
            check_vote_closure: ClosureToCheckVote(Arc::new(|_| Box::pin(async { true }))),
            push_block_closure,
            update_peers_cmd_closure,
            bft_access_closure,
            fetch_decided_round_closure,
            write_wal_closure,
            read_tip_closure: ClosureToReadDecidedTip(Arc::new(|_| None)),
        }
    }

    /// Whether this node votes for the proposal of round `round_i` now (see `ClosureToCheckVote`).
    async fn votes_for(&self, round_i: usize) -> bool {
        let rd = &self.rounds_data[round_i];
        let votes = self.check_vote_closure.0(&rd.proposal).await;
        if !votes {
            tracing::debug!(name: "bft.vote_withheld", height = rd.height.0, round = rd.round, proposal = %rd.proposal_id);
        }
        votes
    }

    fn own_vote(&self, round: u32, is_precommit: bool) -> Option<ValueId> {
        self.own_msgs.iter().find_map(|msg| match msg {
            WalMsg::Vote { round: r, is_precommit: p, value_id } if (*r, *p) == (round, is_precommit) => Some(*value_id),
            _ => None,
        })
    }

    fn own_proposal(&self, round: u32) -> Option<(BlockValue, i64)> {
        self.own_msgs.iter().find_map(|msg| match msg {
            WalMsg::Proposal { round: r, valid_round, value } if *r == round => Some((value.clone(), *valid_round)),
            _ => None,
        })
    }

    /// The record of the current height that `write_wal` stores.
    pub fn wal_record(&self) -> Wal {
        let mut valid_prevotes = Vec::new();
        if let (Some(valid), valid_round) = &self.valid_value_round &&
           let Ok(valid_round) = u32::try_from(*valid_round) &&
           let Ok(round_i) = self.rounds_data.binary_search_by_key(&(self.height, valid_round), |rd| (rd.height, rd.round))
        {
            let rd = &self.rounds_data[round_i];
            let valid_id = valid.id_from_value(&self.hash_keys);
            for roster_i in 0..rd.msg_val_sigs.len() {
                for (value_id, sig) in [rd.msg_val_sigs[roster_i][0], rd.other_vote(roster_i, 0)] {
                    if value_id == valid_id && sig != TMSig::NIL {
                        valid_prevotes.push((roster_i as u16, sig));
                        break;
                    }
                }
            }
        }
        Wal {
            height: self.height,
            msgs: self.own_msgs.clone(),
            locked: self.locked_value_round.clone(),
            valid: self.valid_value_round.clone(),
            valid_prevotes,
        }
    }

    async fn write_wal(&mut self, roster: &[SortedRosterMember]) -> bool {
        // Below the highest height its key signed at, a height with no record is one it may have
        // signed at and pruned, or never reached; either way it cannot know what it signed, so it
        // signs nothing there and follows the others.
        let () = ASSUME_ONE_WAL_PER_KEY;
        if self.signed_up_to.is_some_and(|highest| self.height <= highest) && !self.wal_held.contains(&self.height) {
            return false;
        }
        let stored = (self.write_wal_closure.0)(self.height, self.wal_record().encode()).await;
        if !stored {
            tracing::error!(name: "bft.wal_write_failed", height = self.height.0, round = self.round, "Signing paused until the WAL record can be stored");
        }
        stored
    }

    /// Signs this node's vote for `value_id` in step `is_precommit` of round `round_i` and sends
    /// it, once the WAL holds it. If the node already voted in that step, which after a restart
    /// it may not know until now, it sends that vote again instead: another would be equivocating.
    /// `lock` is the value a precommit locks on, stored in the same record as the precommit.
    async fn vote(&mut self, roster: &[SortedRosterMember], round_i: usize, is_precommit: bool, value_id: ValueId, lock: Option<BlockValue>) -> TMStep {
        let round = self.rounds_data[round_i].round;
        let msg = |value_id| if is_precommit { TMMsgData::Precommit(value_id) } else { TMMsgData::Prevote(value_id) };
        if let Some(signed) = self.own_vote(round, is_precommit) {
            if signed != value_id {
                tracing::debug!(name: "bft.vote_repeated", height = self.height.0, round = self.round, signed = %signed, proposed = %value_id);
            }
            return self.broadcast(roster, round_i, msg(signed));
        }
        let locked = self.locked_value_round.clone();
        if let Some(value) = lock {
            self.locked_value_round = (Some(value), round as i64);
        }
        self.own_msgs.push(WalMsg::Vote { round, is_precommit, value_id });
        if !self.write_wal(roster).await {
            self.own_msgs.pop();
            self.locked_value_round = locked;
            return self.step;
        }
        self.broadcast(roster, round_i, msg(value_id))
    }

    /// Takes in a stored record of the current height: the lock and valid value as they were, the
    /// valid value's prevotes, and every message the node signed, which go out again. Returns the
    /// latest round the record names, which is where the node carries on.
    fn apply_wal(&mut self, roster: &[SortedRosterMember], wal: Wal) -> u32 {
        debug_assert_eq!(wal.height, self.height);
        let roster_n = active_roster_len(roster, self.active_roster_max_n);
        self.locked_value_round = wal.locked;
        self.valid_value_round = wal.valid;
        let mut resume_round = 0;
        for round in [self.locked_value_round.1, self.valid_value_round.1] {
            if let Ok(round) = u32::try_from(round) { resume_round = resume_round.max(round); }
        }
        for msg in &wal.msgs { resume_round = resume_round.max(msg.round()); }
        // The record's votes go through the check that refuses rounds `MAX_ROUNDS_AHEAD` above the
        // node's own, so the node must already be at the round it resumes in.
        self.round = resume_round;
        if let (Some(valid), valid_round) = &self.valid_value_round && let Ok(valid_round) = u32::try_from(*valid_round) {
            let valid_id = valid.id_from_value(&self.hash_keys);
            for &(roster_i, sig) in &wal.valid_prevotes {
                let roster_i = roster_i as usize;
                if roster_i >= roster_n { continue; }
                let signed_data = make_vote_sign_datas(roster[roster_i].pub_key, false, self.height, valid_round, valid_id)[1];
                self.check_and_incorporate_msg(self.height, valid_round, 0, valid_id, -2, roster, roster_i, PACKET_TYPE_PREVOTE_SIGNATURES, &signed_data, sig);
            }
        }
        self.own_msgs = wal.msgs;
        for msg in self.own_msgs.clone() {
            let round = msg.round();
            let round_i = match self.rounds_data.binary_search_by_key(&(self.height, round), |rd| (rd.height, rd.round)) {
                Ok(round_i)  => round_i,
                Err(round_i) => self.insert_round(round_i, round, roster),
            };
            match msg {
                WalMsg::Vote { is_precommit, value_id, .. } => {
                    self.broadcast(roster, round_i, if is_precommit { TMMsgData::Precommit(value_id) } else { TMMsgData::Prevote(value_id) });
                }
                WalMsg::Proposal { valid_round, value, .. } => {
                    self.broadcast(roster, round_i, TMMsgData::Proposal(value, valid_round));
                }
            }
        }
        resume_round
    }

    /// The round to start the current height at: where a stored record of it left off, or 0.
    fn take_wal_for_height(&mut self, roster: &[SortedRosterMember]) -> u32 {
        self.wal_ahead.retain(|wal| wal.height >= self.height);
        self.wal_held.retain(|&height| height >= self.height);
        match self.wal_ahead.iter().position(|wal| wal.height == self.height) {
            Some(i) => { let wal = self.wal_ahead.remove(i); self.apply_wal(roster, wal) }
            None => 0,
        }
    }

    /// Puts a new engine where its node left off: after the decided rounds it is given, in the
    /// state the WAL records it is given, each with the height it was stored at, leave each later
    /// height in. At a height whose record cannot be read, as one written by a newer build, the
    /// node cannot know what it signed, so it signs nothing there and only follows the others.
    pub async fn start(&mut self, roster: &[SortedRosterMember], decided_rounds: Vec<RoundData>, wal_records: &[(BftHeight64, Vec<u8>)], now: Instant) {
        self.height = startup_height(&decided_rounds);
        self.ingest_decided_rounds(decided_rounds);
        self.signed_up_to = wal_records.iter().map(|(height, _)| *height).max().max(self.signing_floor);
        if let Some(highest) = self.signed_up_to.filter(|&highest| highest >= self.height) {
            tracing::warn!(name: "bft.signing_floor", height = highest.0, "Missing WAL records below this height prevent signing");
        }
        for (height, record) in wal_records {
            if *height < self.height { continue; }
            match Wal::decode(record) {
                Some(wal) if wal.height == *height => {
                    self.wal_held.push(*height);
                    self.wal_ahead.push(wal);
                }
                _ => {
                    // Its height still counts toward `signed_up_to`, so `write_wal` refuses it.
                    tracing::error!(name: "bft.wal_unreadable", height = height.0, size_bytes = record.len(), "Signing paused for this height");
                }
            }
        }
        let round = self.take_wal_for_height(roster);
        self.start_round(roster, now, round).await;
    }

    // NOTE: we just add our info to our round data & have it become equivalent to everyone else's...
    fn broadcast(&mut self, roster: &[SortedRosterMember], round_i: usize, msg: TMMsgData) -> TMStep {
        // TODO: can we get away with not signing the step or separately signing the step?
        let mut buf = [0u8; 2048];
        // TODO: send to self
        // TODO: send to (some) others
        let height   = self.rounds_data[round_i].height;
        let round    = self.rounds_data[round_i].round;

        let Some(roster_i) = roster_i_from_pub_key(&roster[..active_roster_len(roster, self.active_roster_max_n)], self.my_pub_key) else {
            tracing::error!(name: "bft.own_key_missing", height = self.height.0, public_key = %self.my_pub_key, "Local validator key is absent from the roster");
            return self.step;
        };
        match msg {
            TMMsgData::Proposal(proposal, valid_round) => {
                let mut hdr = PacketProposalChunkHeader {
                    height, round, chunk_i: 0,
                    proposal_size: proposal.0.len().try_into().unwrap(),
                    proposal_id: /*if proposal.0[1] % 5 == 0 { ValueId([6;32]) } else*/ { proposal.id_from_value(&self.hash_keys) },
                    valid_round,
                };

                for chunk_i in 0..proposal.chunks_n() { // NOTE: excluding packet_type // TODO: check this
                    hdr.chunk_i = chunk_i as u32;
                    let mut o = 0;
                    o += hdr.write_to(&mut buf[0..]);

                    let (chunk_o, chunk_size) = proposal.chunk_o_size(chunk_i);
                    o += proposal.0[chunk_o..chunk_o + chunk_size].write_to(&mut buf[o..]);

                    // NOTE: we *DON'T* want to write it immediately to our proper store because it
                    // will confuse check_and_incorporate_msg
                    let sig = TMSig(sign_with_namespace(&self.my_signing_key, &buf[..o], &self.vote_namespace));
                    tracing::debug!(name: "bft.signed", height = self.height.0, round = self.round, kind = "proposal");

                    // NOTE: we're faulty if we give our pub key for this if it's not our proposal
                    self.check_and_incorporate_msg(
                        height, round, chunk_i, hdr.proposal_id, hdr.valid_round,
                        roster, roster_i, PACKET_TYPE_PROPOSAL_CHUNK, &buf[..o], sig
                    );
                }

                TMStep::Propose
            }

            TMMsgData::Prevote(value_id) | TMMsgData::Precommit(value_id) => {
                let is_precommit: u8 = if let TMMsgData::Precommit(..) = msg { 1 } else { 0 };
                tracing::debug!(name: "bft.vote", height = self.height.0, round = self.round, phase = ["prevote", "precommit"][is_precommit as usize], value = %value_id);
                let packet_type = PACKET_TYPE_PREVOTE_SIGNATURES + is_precommit;
                let signed_data = make_vote_sign_datas(roster[roster_i].pub_key, is_precommit != 0, height, round, value_id)[1];
                let sig         = TMSig(sign_with_namespace(&self.my_signing_key, &signed_data, &self.vote_namespace));
                tracing::debug!(name: "bft.signed", height = self.height.0, round = self.round, kind = ["prevote", "precommit"][is_precommit as usize]);

                self.check_and_incorporate_msg(
                    height, round, 0, value_id, -2,
                    roster, roster_i, packet_type, &signed_data, sig
                );

                [TMStep::Prevote, TMStep::Precommit][is_precommit as usize]
            },
        }
    }

    /// Deterministic weighted round robin (hash & mod total zec on cumulative list)
    fn proposer_from_height_round(hash_keys: &HashKeys, roster: &[SortedRosterMember], active_roster_max_n: usize, height: BftHeight64, round: u32) -> (Option<usize>, PubKeyID) {
        if roster.len() == 0 {
            tracing::error!(name: "bft.empty_roster", "Cannot select a proposer from an empty roster");
            return (None, PubKeyID::NIL); // TODO: is a fixed value here exploitable? Presumably nobody can sign for it?
        }

        // NOTE(azmr): this 32-byte crypto-hashing is almost certainly overkill!
        let hash = hash_keys.proposer.hasher().update(&u64::to_le_bytes(height.0)).update(&u32::to_le_bytes(round)).finalize();

        let mut hash_stake_bytes = [0; 8];
        hash.as_bytes()[..8].write_to(&mut hash_stake_bytes);
        let hash_stake = u64::from_le_bytes(hash_stake_bytes);

        let last_included_i = active_roster_len(roster, active_roster_max_n) - 1;
        let total_included_stake = roster[last_included_i].cumulative_stake;
        if total_included_stake == 0 {
            tracing::error!(name: "bft.zero_stake", "Cannot select a proposer with zero active stake");
            return (None, PubKeyID::NIL); // TODO: is a fixed value here exploitable? Presumably nobody can sign for it?
        }


        let proposer_stake = hash_stake % total_included_stake;

        let roster_i = roster.partition_point(|m| m.cumulative_stake <= proposer_stake);
        // println!("proposer stake hash: {} ==u64=> {:016x} ==%{}=> {} ==i=> {}", hash, hash_stake, total_included_stake, proposer_stake, roster_i);
        (Some(roster_i), roster[roster_i].pub_key)
    }

    fn insert_round(&mut self, insert_i: usize, round: u32, roster: &[SortedRosterMember]) -> usize {
        let roster_n = active_roster_len(roster, self.active_roster_max_n);
        self.rounds_data.insert(insert_i, RoundData {
            height: self.height,
            round,
            msg_val_sigs: vec![[(ValueId::NIL, TMSig::NIL); 2]; roster_n], // TODO: just use ROSTER_MAX_N?
            msg_nil_sigs: vec![[TMSig::NIL; 2]; roster_n],
            msg_other_sigs: vec![[(ValueId::NIL, TMSig::NIL); 2]; roster_n],
            roster: roster.to_vec(),
            vote_namespace: self.vote_namespace,
            strict_quorum: self.strict_quorum,
            active_roster_max_n: self.active_roster_max_n,
            ..RoundData::EMPTY
        });
        insert_i
    }

    fn trim_recent_commit_round_cache(&mut self) {
        let excess = self.recent_commit_round_cache.len().saturating_sub(self.recent_commit_round_cache_limit);
        self.recent_commit_round_cache.drain(..excess);
    }

    fn ingest_decided_rounds(&mut self, mut decided_rounds: Vec<RoundData>) {
        decided_rounds.drain(..decided_rounds.len().saturating_sub(self.recent_commit_round_cache_limit));
        for round_data in &mut decided_rounds {
            round_data.recover_proposal_valid_round(&self.hash_keys, self.active_roster_max_n);
        }
        decided_rounds.shrink_to_fit();
        self.recent_commit_round_cache = decided_rounds;
    }

    // Prepare the old round before the read-only gossip paths borrow the state. A miss is
    // remembered too, so an unavailable database height is not read again on every tick.
    fn fetch_decided_round(&mut self, height: BftHeight64) {
        if height >= self.height || cached_round(self, height).is_some() { return; }
        if self.recent_commit_round_cache.first().is_some_and(|rd| height >= rd.height) { return; }
        if let Some(i) = self.fetched_decided_rounds.iter().position(|entry| entry.0 == height) {
            let (_, round, fetched_at) = &self.fetched_decided_rounds[i];
            if round.is_some() || fetched_at.elapsed() < DECIDED_ROUND_FETCH_RETRY { return; }
            self.fetched_decided_rounds.remove(i);
        }
        let round = (self.fetch_decided_round_closure.0)(height).filter(|rd| rd.height == height).map(|mut rd| {
            rd.recover_proposal_valid_round(&self.hash_keys, self.active_roster_max_n);
            rd
        });
        if self.fetched_decided_rounds.len() == FETCHED_DECIDED_ROUND_MEMO_LIMIT {
            self.fetched_decided_rounds.remove(0);
        }
        self.fetched_decided_rounds.push((height, round, std::time::Instant::now()));
    }

    /// Advances to `tip.height + 1` using the host's next roster, vote namespace and quorum rule.
    ///
    /// `own_round` is the decision this engine submitted, if any. Cache it for sharing with peers
    /// only if its height and entire certificate match the host's tip. Otherwise, clear the recent
    /// cache and load the host's stored round for `tip.height`, if available. Matching the block
    /// hash alone is not enough: our signatures may have been rejected.
    ///
    /// The caller then restores the new height's WAL record and starts its round.
    fn enter_height_after(&mut self, roster: &mut Vec<SortedRosterMember>, tip: &HostTip, own_round: Option<RoundData>) {
        *roster = tip.next_roster.clone();
        self.height = tip.height.next();
        // Vote namespacing: adopt the namespace for the new height (supplied alongside the new
        // roster by the host).
        self.vote_namespace = tip.next_vote_namespace;
        self.strict_quorum = tip.next_strict_quorum;
        match own_round.filter(|round| {
            round.height == tip.height && round_data_to_fat_pointer(round, &round.roster) == tip.certificate
        }) {
            Some(round) => self.recent_commit_round_cache.push(round),
            None => {
                self.recent_commit_round_cache.clear();
                let stored = (self.fetch_decided_round_closure.0)(tip.height).filter(|round| round.height == tip.height);
                if let Some(mut round) = stored {
                    round.recover_proposal_valid_round(&self.hash_keys, self.active_roster_max_n);
                    self.recent_commit_round_cache.push(round);
                }
            }
        }
        self.trim_recent_commit_round_cache();
        // A miss remembered before is of a height the host may have decided since: read it again
        // when a peer next needs it, not after the retry delay.
        self.fetched_decided_rounds.retain(|(_, round, _)| round.is_some());
        self.rounds_data.retain(|r| r.height >= self.height);
        self.locked_value_round = (None, -1);
        self.valid_value_round = (None, -1);
        self.own_msgs.clear();
    }

    /// Takes the host's decided tip as decided here once it has reached this engine's height: the
    /// host stored those heights from peers or an import while this engine was behind, and
    /// deciding them again would take a round of consensus each (#422). The engine goes straight
    /// to the height after the tip and starts a round only there, so it proposes and votes for
    /// nothing it passes.
    async fn take_decided_tip(&mut self, roster: &mut Vec<SortedRosterMember>) {
        let Some(tip) = (self.read_tip_closure.0)(self.height).filter(|tip| tip.height >= self.height) else { return };
        let from = self.height;
        self.enter_height_after(roster, &tip, None);
        tracing::debug!(name: "bft.roster", from_height = from.0, height = self.height.0, members = roster.len());
        let round = self.take_wal_for_height(roster);
        self.start_round(roster, zebra_debug_time::instant_now(), round).await;
    }

    async fn start_round(&mut self, roster: &[SortedRosterMember], now: Instant, round: u32) {
        self.round = round;
        // self.active_proposal_value_round = (None, -1);

        let round_i = match self.rounds_data.binary_search_by_key(&(self.height, round), |el| (el.height, el.round)) {
            Ok(round_i)  => round_i,
            Err(round_i) => self.insert_round(round_i, round, roster)
        };

        if Self::proposer_from_height_round(&self.hash_keys, roster, self.active_roster_max_n, self.height, round).1 == self.my_pub_key {

            let proposal = if let Some(signed) = self.own_proposal(round) {
                Some(signed)
            } else {
                let value = if let Some(valid_value) = self.valid_value_round.0.clone() {
                    Some(valid_value)
                } else {
                    let ret = self.propose_closure.0().await;
                    if ret.is_none() { tracing::debug!(name: "bft.proposal", height = self.height.0, round, "No proposal available"); }
                    ret
                };
                match value {
                    Some(value) => {
                        let valid_round = self.valid_value_round.1;
                        self.own_msgs.push(WalMsg::Proposal { round, valid_round, value: value.clone() });
                        if self.write_wal(roster).await {
                            Some((value, valid_round))
                        } else {
                            self.own_msgs.pop();
                            None
                        }
                    }
                    None => None,
                }
            };
            if let Some((proposal, _)) = &proposal { tracing::debug!(name: "bft.proposal", height = self.height.0, round, proposal_bytes = proposal.0.len()); }

            if let Some((proposal, valid_round)) = proposal {
                self.step = self.broadcast(roster, round_i, TMMsgData::Proposal(proposal, valid_round));
            } else {
                self.step = TMStep::Propose;
            }
        } else {
            self.step = TMStep::Propose;
        }
        self.rounds_data[round_i].active_timeout = Some(Timeout::new(now, self.height, self.round, TMStep::Propose));
    }

    fn f_from_n(n: u64) -> u64 {
        (n - 1) / 3
    }

    fn check_and_incorporate_msg(&mut self, height: BftHeight64, round: u32, chunk_i: usize, value_id: ValueId, valid_round: i64, roster: &[SortedRosterMember], roster_i: usize, packet_type: u8, signed_data: &[u8], sig: TMSig) -> MsgStatus {
        if height != self.height {
            return MsgStatus::Fail;
        }

        // No honest node ever reaches a round with this bit set, and a vote signed for one would
        // count as a vote of the other kind in another round (see `PRECOMMIT_ROUND_BIT`).
        if round & PRECOMMIT_ROUND_BIT != 0 {
            return MsgStatus::Fail;
        }

        if round > self.round.saturating_add(MAX_ROUNDS_AHEAD) {
            return MsgStatus::Fail;
        }

        // check if in (active) roster
        if roster_i >= active_roster_len(roster, self.active_roster_max_n) {
            tracing::warn!(name: "bft.inactive_validator", height = height.0, round, chunk = chunk_i, signer_index = roster_i, kind = packet_name_from_tag(packet_type));
            return MsgStatus::Fail;
        }

        let from_pub_key = roster[roster_i].pub_key;

        // Vote signed data is reconstructed from the signer, step, height, round, and value at every call site.
        // A proposal chunk's signed data is its header plus its bytes, so it only counts as a repeat if both
        // match what was stored; a matching signature alone would let a copied signature skip verification.
        let is_vote = packet_type == PACKET_TYPE_PREVOTE_SIGNATURES || packet_type == PACKET_TYPE_PRECOMMIT_SIGNATURES;
        if (is_vote || packet_type == PACKET_TYPE_PROPOSAL_CHUNK) && sig != TMSig::NIL {
            if let Ok(round_i) = self.rounds_data.binary_search_by_key(&(height, round), |el| (el.height, el.round)) {
                let round_data = &self.rounds_data[round_i];
                if is_vote {
                    let is_precommit = (packet_type == PACKET_TYPE_PRECOMMIT_SIGNATURES) as usize;
                    if value_id == ValueId::NIL {
                        if round_data.msg_nil_sigs[roster_i][is_precommit] == sig { return MsgStatus::Pass; }
                    } else if round_data.msg_val_sigs[roster_i][is_precommit] == (value_id, sig) {
                        return MsgStatus::Pass;
                    }
                } else if chunk_i < round_data.proposal_sigs.len() && round_data.proposal_sigs[chunk_i] == sig &&
                          round_data.proposal_id == value_id && round_data.proposal_valid_round == valid_round {
                    let hdr = PacketProposalChunkHeader {
                        chunk_i: chunk_i as u32, proposal_size: round_data.proposal.0.len() as u32,
                        round, valid_round, height, proposal_id: value_id,
                    };
                    let mut hdr_buf = [0u8; PacketProposalChunkHeader::SERIALIZED_SIZE];
                    hdr.write_to(&mut hdr_buf);
                    let (chunk_o, chunk_size) = round_data.proposal.chunk_o_size(chunk_i);
                    if signed_data.len() == hdr_buf.len() + chunk_size && signed_data[..hdr_buf.len()] == hdr_buf &&
                       signed_data[hdr_buf.len()..] == round_data.proposal.0[chunk_o..chunk_o + chunk_size] {
                        return MsgStatus::Pass;
                    }
                }
            }
        }

        // check if data was signed by pub key. Vote namespacing: mix in this height's
        // namespace (nil -> unchanged). `height == self.height` is guaranteed above, so
        // `self.vote_namespace` is the correct namespace for `signed_data`.
        match sig.verify_with_namespace(from_pub_key, signed_data, &self.vote_namespace) { Ok(())=>{}, Err((err, _str))=> {
            // Signature failures can be the only evidence of roster-divergence
            // bugs -- votes are addressed by roster index, so an order/membership mismatch
            // verifies against the wrong key with no other symptom. Trial-verify against the
            // whole roster to name the actual signer: "verifies as roster_i N" = index shift
            // (roster divergence); "verifies as nobody" = namespace divergence or garbage.
            // Catchup may redeliver a vote. Diagnose each height, round, signer and packet kind once.
            if tracing::enabled!(tracing::Level::DEBUG) && self.sig_fault_printed.insert((height, round, roster_i, packet_type)) {
                // The vote payload embeds the signer's pub key in bytes 0..32, so naming a
                // shifted signer requires rebuilding the payload per candidate key -- swapping
                // only the verification key can never match. Proposal chunk payloads don't
                // embed the key, so for those the raw payload is reused as-is.
                let is_vote      = packet_type == PACKET_TYPE_PREVOTE_SIGNATURES || packet_type == PACKET_TYPE_PRECOMMIT_SIGNATURES;
                let is_precommit = packet_type == PACKET_TYPE_PRECOMMIT_SIGNATURES;
                let variant      = (value_id != ValueId::NIL) as usize;
                let actual = (0..active_roster_len(roster, self.active_roster_max_n)).find(|&i| {
                    if is_vote {
                        let sd = make_vote_sign_datas(roster[i].pub_key, is_precommit, height, round, value_id);
                        sig.verify_with_namespace(roster[i].pub_key, &sd[variant], &self.vote_namespace).is_ok()
                    } else {
                        sig.verify_with_namespace(roster[i].pub_key, signed_data, &self.vote_namespace).is_ok()
                    }
                });
                let nil_ns_ok = self.vote_namespace != VoteNamespace::NIL &&
                    sig.verify_with_namespace(from_pub_key, signed_data, &VoteNamespace::NIL).is_ok();
                match (actual, nil_ns_ok) {
                    (Some(i), _) => tracing::debug!(name: "bft.signature_mismatch", height = height.0, round, signer_index = roster_i, expected_key = %from_pub_key, actual_index = i, actual_key = %roster[i].pub_key, stake = roster[i].stake, reason = "roster_divergence"),
                    (None, true) => tracing::debug!(name: "bft.signature_mismatch", height = height.0, round, signer_index = roster_i, expected_key = %from_pub_key, reason = "unscoped_vote"),
                    (None, false) => tracing::debug!(name: "bft.signature_mismatch", height = height.0, round, signer_index = roster_i, expected_key = %from_pub_key, reason = "unknown_signer", error = %err),
                }
            }
            return MsgStatus::Fail;
        }};

        tracing::debug!(name: "bft.signature_valid", height = height.0, round, signer_index = roster_i, value = %value_id);

        // TODO: other checks
        // - data size check if we're doing network stuff

        let (is_prev_seen_round, round_i) = match self.rounds_data.binary_search_by_key(&(height, round), |el| (el.height, el.round)) {
            Ok(round_i)  => (true,  round_i),
            Err(round_i) => (false, self.insert_round(round_i, round, roster)),
        };
        let round_data = &mut self.rounds_data[round_i];

        // TODO: Keep a dynamic array to solve the "Amnesiac Proposer's Dilemma".
        //       If I propose my block for this height and round, but then my
        //       computer gets unplugged, I've forgotten block history and need to
        //       catch back up to the network's consensus height. However, on the
        //       way there, I'll sometimes propose new values. (This is expected,
        //       arguably, since we never truly know whether we're at the top of
        //       the consensus height.) However, in the process of catching up I
        //       may get my own *different* signed proposal that was already decided!
        //       Normally we would mark that proposer as faulty/adversarial, but we
        //       assume that we are never faulty, and must therefore be "amnesic".
        //       In Byzantine scenarios I may have been unplugged arbitrarily
        //       many times and be receiving arbitrarily many validly signed
        //       proposals of my own making, with even some signed precommits.
        //       We'll observe multiple competing proposals, all signed by us, all
        //       equally valid candidates for the decisive proposal, any of which
        //       may establish consensus. We won't know until we see 2f+1 precommits.
        //       We need to let these precommits *race*, until we observe 2f+1
        //       stake being precommitted to *any* of our proposals, at which
        //       point we accept *that* proposal as decisive. (There will never
        //       be multiple proposals with 2f+1 precommits unless the BFT
        //       network is faulty; we just need to wait and see which one
        //       is the decisive one.)  -Phil 2025-10-20
        // NOTE: @Incomplete: for now, only track the latest proposal.
        let is_my_proposal = (from_pub_key == self.my_pub_key);

        match packet_type {
            PACKET_TYPE_PROPOSAL_CHUNK => {
                let Some(hdr) = PacketProposalChunkHeader::read_from(&mut &signed_data[..])
                else { return MsgStatus::Fail; };

                // The header is the proposer's word for how much to allocate and where this chunk goes.
                let proposal_size = hdr.proposal_size as usize;
                let chunks_n      = proposal_size.div_ceil(PROPOSAL_CHUNK_DATA_SIZE);
                if proposal_size > PROPOSAL_MAX_SIZE || chunk_i >= chunks_n {
                    tracing::warn!(name: "bft.chunk_out_of_bounds", height = height.0, round, chunk = chunk_i, signer_index = roster_i, proposal_bytes = proposal_size, max_bytes = PROPOSAL_MAX_SIZE);
                    return MsgStatus::Fail;
                }

                // A proposal with 2f+1 precommits is decided: it is the round's proposal whatever else
                // its proposer signed, and its bytes are whatever hashes to its id. So nothing sent
                // under its id can condemn it: a chunk that does not fit a partial assembly restarts
                // it, and one that does not fit a whole, hash-checked value is refused.
                let mut certified = round_data.proposal_is_certified(roster);
                if round_data.proposal_id != ValueId::NIL && round_data.proposal_id != value_id &&
                   (certified || round_data.proposal_sigs_n == 0) {
                    return MsgStatus::Fail;
                }

                // "have they previously proposed a different value?"
                if is_prev_seen_round && round_data.proposal_sigs_n > 0 {
                    if certified {
                        if round_data.has_full_proposal() && !round_data.proposal_is_faulty {
                            // Whole, and it hashed to its id when it was completed: these are the bytes.
                            // A chunk that disagrees is not part of the value and must not cost us it.
                            let is_ours = round_data.proposal.0.len() == proposal_size && round_data.proposal_sigs[chunk_i] == sig;
                            return if is_ours { MsgStatus::Pass } else { MsgStatus::Fail };
                        }
                        if round_data.proposal_is_faulty ||
                           round_data.proposal.0.len() != proposal_size || round_data.proposal_valid_round != valid_round ||
                           (round_data.proposal_sigs[chunk_i] != TMSig::NIL && round_data.proposal_sigs[chunk_i] != sig) {
                            tracing::warn!(name: "bft.chunk_conflict", height = height.0, round, chunk = chunk_i, proposal = %round_data.proposal_id, "Restarting assembly of the certified proposal");
                            round_data.restart_proposal_assembly();
                        }
                    } else if is_my_proposal &&
                      (round_data.proposal.0.len() != hdr.proposal_size as usize ||
                       round_data.proposal_id != value_id ||
                       round_data.proposal_valid_round != valid_round) { // Amnesiac Proposer's Dilemma
                        round_data.flush_for_amnesiac_proposer(value_id, valid_round, roster, hdr.proposal_size);
                        tracing::warn!(name: "bft.proposal_restarted", height = height.0, round, chunk = chunk_i);
                    } else {
                        if round_data.proposal.0.len() != hdr.proposal_size as usize {
                            tracing::warn!(name: "bft.proposal_equivocation", height = height.0, round, chunk = chunk_i, signer_index = roster_i, previous_bytes = round_data.proposal.0.len(), received_bytes = hdr.proposal_size);
                            return MsgStatus::Fail;
                        }
                        if round_data.proposal_id != value_id {
                            // TODO: immediately class both as invalid?
                            tracing::warn!(name: "bft.proposal_equivocation", height = height.0, round, chunk = chunk_i, signer_index = roster_i, previous = %round_data.proposal_id, received = %value_id);
                            return MsgStatus::Fail;
                        }
                        if round_data.proposal_valid_round != valid_round {
                            // TODO: immediately class both as invalid
                            tracing::warn!(name: "bft.proposal_equivocation", height = height.0, round, chunk = chunk_i, signer_index = roster_i, previous_valid_round = round_data.proposal_valid_round, received_valid_round = valid_round);
                            return MsgStatus::Fail;
                        }
                    }
                }
                if round_data.proposal_sigs_n == 0 {
                    round_data.proposal.0    = vec![0;          proposal_size];
                    round_data.proposal_sigs = vec![TMSig::NIL; chunks_n];
                }

                // Preliminary checks now finished (although not infallible from here) //////////////////////////

                // TODO: check expected proposer here if not above
                let (chunk_o, chunk_size) = round_data.proposal.chunk_o_size(chunk_i);
                let packet_chunk_o        = PacketProposalChunkHeader::SERIALIZED_SIZE;
                if signed_data.len() < packet_chunk_o + chunk_size { return MsgStatus::Fail; }
                let chunk_data            = &signed_data[packet_chunk_o..packet_chunk_o + chunk_size];

                if round_data.proposal_sigs[chunk_i] == TMSig::NIL { // value chunk not seen before
                    chunk_data.write_to(&mut round_data.proposal.0[chunk_o..chunk_o+chunk_size]);
                    round_data.proposal_sigs[chunk_i] = sig;
                    round_data.proposal_sigs_n       += 1;
                    round_data.proposal_valid_round   = valid_round;
                    if round_data.proposal_id == ValueId::NIL { // first time we've seen any proposal chunks
                        round_data.proposal_id = value_id;

                        // Votes that arrived before the proposal were all tallied as for it. Some may be
                        // for another value; they stay, and stop counting as yes votes.
                        round_data.prefer_votes_for(value_id);
                        round_data.recount(roster);
                        // The precommits may have got here first, and for another value: nothing looked
                        // for a certificate while there was no proposal to compare against.
                        if round_data.adopt_any_certified(roster) {
                            return MsgStatus::Fail; // this chunk was for the value just given up
                        }
                        certified = round_data.proposal_is_certified(roster);
                    }

                    if round_data.proposal_sigs_n == round_data.proposal_sigs.len() {
                        let check_value_id = round_data.proposal.id_from_value(&self.hash_keys);
                        if round_data.proposal_id != check_value_id {
                            tracing::warn!(name: "bft.proposal_hash_mismatch", height = height.0, round, claimed = %round_data.proposal_id, calculated = %check_value_id);
                            if certified {
                                round_data.restart_proposal_assembly();
                            } else {
                                round_data.proposal_is_faulty = true;
                            }
                            return MsgStatus::Fail;
                        }
                    }

                    tracing::debug!(name: "bft.proposal_chunks", height = height.0, round, received = round_data.proposal_sigs_n, total = round_data.proposal_sigs.len(), proposal = %round_data.proposal_id);

                    // TODO: include signed prevote & precommit for self?
                } else if round_data.proposal_sigs[chunk_i] != sig { // TODO: check value/sig conformance
                    if is_my_proposal { // Amnesiac Proposer's Dilemma
                        round_data.flush_for_amnesiac_proposer(value_id, valid_round, roster, hdr.proposal_size);
                        tracing::warn!(name: "bft.proposal_restarted", height = height.0, round, chunk = chunk_i);
                    } else {
                        // TODO: treat this as a failed is_valid & early out before awaiting full proposal
                        round_data.proposal_is_faulty = true;
                        tracing::warn!(name: "bft.proposal_equivocation", height = height.0, round, chunk = chunk_i, signer_index = roster_i, "Conflicting proposer signatures");
                        return MsgStatus::Fail;
                    }
                } else {
                    return MsgStatus::Pass; // already good
                }

                MsgStatus::Pass
            }


            PACKET_TYPE_PREVOTE_SIGNATURES | PACKET_TYPE_PRECOMMIT_SIGNATURES => {
                // TODO: check if this person has previously voted differently; is this covered later?
                let is_precommit = (packet_type - PACKET_TYPE_PREVOTE_SIGNATURES) as usize;

                let status = if value_id == ValueId::NIL { // always legal (except for duplicate checked later)
                    MsgStatus::Pass
                } else if round_data.proposal_sigs_n == 0 {
                    // if we don't have a real proposal yet we can't check for validity
                    MsgStatus::StoredBeforeProposal
                } else {
                    // Including a vote for a value other than the proposal we hold: see ConsensusCounts.
                    MsgStatus::Pass
                };

                // TODO: check if specified valid_round had a different value_id

                // NIL and value votes live in separate slots, so NIL + value from the same
                // finalizer is not a conflict; only two different *value* votes are a fault.
                if value_id == ValueId::NIL {
                    if round_data.msg_nil_sigs[roster_i][is_precommit] != TMSig::NIL {
                        return MsgStatus::Pass; // already have it
                    }
                } else {
                    let old_val_sig = round_data.msg_val_sigs[roster_i][is_precommit];
                    if old_val_sig.1 != TMSig::NIL {
                        if old_val_sig.0 == value_id {
                            return MsgStatus::Pass; // already have it
                        }
                        // The slot holds one value vote. A vote for the proposal we hold takes it from a
                        // vote for any other value: otherwise whichever of a finalizer's two votes arrived
                        // first would decide whether this node can ever count it toward the proposal, and
                        // nodes that heard them in different orders would disagree on a 2f+1 for good.
                        let is_for_held_proposal = round_data.proposal_id != ValueId::NIL && value_id == round_data.proposal_id;
                        let other = round_data.other_vote(roster_i, is_precommit);
                        if other.1 == TMSig::NIL {
                            tracing::warn!(name: "bft.vote_equivocation", height = height.0, round, signer_index = roster_i, previous = %old_val_sig.0, received = %value_id);
                        }
                        if !is_for_held_proposal {
                            // Its second value goes beside the first, the newest replacing any earlier one.
                            if other.0 == value_id && other.1 != TMSig::NIL {
                                return MsgStatus::Pass; // already have it
                            }
                            round_data.set_other_vote(roster_i, is_precommit, (value_id, sig));
                            if is_precommit == 1 { round_data.adopt_if_certified(value_id, roster); }
                            return MsgStatus::Pass;
                        }
                        round_data.set_other_vote(roster_i, is_precommit, old_val_sig);
                    }
                }
                // Checks now finished //////////////////////////

                // Add the signature to the list & update counts
                let old_cs = ConsensusCounts::from(&(round_data.msg_val_sigs[roster_i], round_data.msg_nil_sigs[roster_i], roster[roster_i].stake, round_data.proposal_id));
                if value_id == ValueId::NIL {
                    round_data.msg_nil_sigs[roster_i][is_precommit] = sig;
                } else {
                    round_data.msg_val_sigs[roster_i][is_precommit] = (value_id, sig);
                }
                let new_cs = ConsensusCounts::from(&(round_data.msg_val_sigs[roster_i], round_data.msg_nil_sigs[roster_i], roster[roster_i].stake, round_data.proposal_id));
                let d = new_cs - old_cs; // add 1 to counts that have been updated by this message
                round_data.counts = round_data.counts + d;
                if is_precommit == 1 && value_id != ValueId::NIL { round_data.adopt_if_certified(value_id, roster); }

                if tracing::enabled!(tracing::Level::DEBUG) && (
                    d.anys           |
                    d.prevotes       |
                    d.precommits     |
                    d.yes_prevotes   |
                    d.yes_precommits |
                    d.nil_prevotes) != 0 {
                    tracing::debug!(name: "bft.vote_counts", height = height.0, round, counts = ?round_data.counts, change = ?d);
                }

                #[cfg(debug_assertions)]
                {
                    let mut check_counts = ConsensusCounts::ZERO;
                    for (i, sig) in round_data.msg_val_sigs.iter().enumerate() {
                        check_counts = check_counts + ConsensusCounts::from(&(*sig, round_data.msg_nil_sigs[i], roster[i].stake, round_data.proposal_id));
                    }
                    if check_counts != round_data.counts {
                        tracing::error!(name: "bft.vote_counts_mismatch", height = height.0, round, incremental = ?round_data.counts, calculated = ?check_counts);
                    }
                }

                status
            }


            _ => {
                tracing::error!(name: "bft.unexpected_packet", height = height.0, round, packet_type);
                MsgStatus::Fail
            }
        }
    }

    fn prune_unnecessary_data(&mut self) {
        // TODO (perf): drop 2f+1 nil-voted rounds before n-2
        todo!();
    }

    fn name_str_other(roster: &[SortedRosterMember], bft_key: PubKeyID, address: Option<&STPAddress>) -> String {
        let port = address.map_or(0, |a| a.port);
        format!("{:05}-{:?}-{:?}", port, bft_key, roster_i_from_pub_key(roster, bft_key))
    }

    async fn bft_update(&mut self, roster: &mut Vec<SortedRosterMember>) {
        debug_assert!(self.rounds_data.iter().all(|r| r.height >= self.height));

        let now = zebra_debug_time::instant_now();
        let mut total_active_stake = 0;
        for i in 0..active_roster_len(roster, self.active_roster_max_n) {
            total_active_stake += roster[i].stake;
        }
        let total_active_stake = total_active_stake;
        let f = Self::f_from_n(total_active_stake);
        let big_threshold;
        let small_threshold;
        if f == 0 {
            big_threshold = total_active_stake;
            small_threshold = total_active_stake;
        } else {
            big_threshold = decision_threshold(total_active_stake, self.strict_quorum);
            small_threshold = f+1;
        }


        // NOTE: binary search to {current height, round 0} to avoid looping through data for unneeded decided heights
        let current_height_start_i = self.rounds_data.binary_search_by_key(&(self.height, 0), |el| (el.height, el.round)).unwrap_or(0);

        for i in current_height_start_i..self.rounds_data.len() {
            let on_roster = roster_i_from_pub_key(&roster[..active_roster_len(roster, self.active_roster_max_n)], self.my_pub_key).is_some();
            self.rounds_data[i].forget_unsettled_validity();
            self.rounds_data[i].settle_faulty_if_certified(roster, &self.hash_keys);
            let counts = self.rounds_data[i].counts.clone();
            let has_enough_info_to_determine_validity = self.rounds_data[i].has_enough_info_to_determine_validity();

            // TODO: don't spam "while" messages repeatedly
            let is_current_height_and_round = (self.height, self.round) == (self.rounds_data[i].height, self.rounds_data[i].round);
            // println!("{:#?}", self);
            tracing::debug!(name: "bft.round_state", current = is_current_height_and_round, height = self.rounds_data[i].height.0, round = self.rounds_data[i].round, received_chunks = self.rounds_data[i].proposal_sigs_n, total_chunks = self.rounds_data[i].proposal_sigs.len(), valid_round = self.rounds_data[i].proposal_valid_round);

            // line 11: init proposal period
            // (done elsewhere)

            // line 22: receive first proposal this height: prevote
            // > upon <PROPOSAL, h_p, round_p, v, −1> from proposer(h_p, round_p)
            // > while step_p = propose do
            // TODO: merge conditionals with below, they massively overlap
            if (on_roster &&
                is_current_height_and_round &&
                has_enough_info_to_determine_validity && // we have received the proposal value
                self.rounds_data[i].proposal_valid_round == -1 &&
                self.step == TMStep::Propose)
            {
                // TODO: a Fail that may pass later (a block still missing, see TMStatusReason)
                // prevotes nil at once, as a definite Fail does. The paper would wait for the
                // propose timeout, as for a proposal not received yet; waiting keeps agreement.
                // ALT: send NIL then later override with time-tagged message
                if self.rounds_data[i].proposal_is_valid(self.validate_closure.clone()).await == TMStatus::Pass && (
                    self.locked_value_round.1 == -1 ||
                    self.locked_value_round.0 == Some(self.rounds_data[i].proposal.clone())) // TODO(perf): use (previously-checked) ids for easier comparison?
                {
                    // A proposal the node does not vote for yet stays unanswered: the propose
                    // timeout prevotes nil unless a later pass finds the node voting for it.
                    if self.votes_for(i).await {
                        tracing::debug!(name: "bft.condition", height = self.height.0, round = self.round, condition = "22-0", "receive first proposal this height");
                        self.step = self.vote(roster, i, false, self.rounds_data[i].proposal_id, None).await;
                    }
                } else {
                    tracing::debug!(name: "bft.condition", height = self.height.0, round = self.round, condition = "22-1", "receive first proposal this height");
                    self.step = self.vote(roster, i, false, ValueId::NIL, None).await;
                }
            }

            // line 28: received 2f+1 prevotes: prevote
            // > upon <PROPOSAL, h_p, round_p, v, vr> from proposer(h_p, round_p) AND 2f+1 <PREVOTE, h_p, vr, id(v)>
            // > while step_p = propose && (0 <= vr && vr < round_p)
            if (on_roster &&
                is_current_height_and_round &&
                has_enough_info_to_determine_validity &&
                self.step == TMStep::Propose &&
                0 <= self.rounds_data[i].proposal_valid_round && self.rounds_data[i].proposal_valid_round < self.round as i64 && // we have received the proposal value
                has_prevote_certificate(&self.rounds_data, self.height, self.round, self.rounds_data[i].proposal_valid_round, self.rounds_data[i].proposal_id))
            {
                if self.rounds_data[i].proposal_is_valid(self.validate_closure.clone()).await == TMStatus::Pass && (
                    self.locked_value_round.1 <= self.rounds_data[i].proposal_valid_round ||
                    self.locked_value_round.0 == Some(self.rounds_data[i].proposal.clone()))
                {
                    if self.votes_for(i).await {
                        tracing::debug!(name: "bft.condition", height = self.height.0, round = self.round, condition = "28-0", "received 2f+1 prevotes");
                        self.step = self.vote(roster, i, false, self.rounds_data[i].proposal_id, None).await;
                    }
                } else {
                    tracing::debug!(name: "bft.condition", height = self.height.0, round = self.round, condition = "28-1", "received 2f+1 prevotes");
                    self.step = self.vote(roster, i, false, ValueId::NIL, None).await;
                }
            }

            // line 34: last orders on prevote period
            // > upon 2f+1 <PREVOTE, h_p, round_p, ∗> while step_p = prevote for the first time do
            if (on_roster &&
                is_current_height_and_round &&
                // don't need the proposal itself
                big_threshold <= counts.prevotes &&
                self.step == TMStep::Prevote &&
                !self.rounds_data[i].timeout_triggered[0] && // "for the first time" // ALT: round.timeout_step != TMStep::Prevote
                // The round keeps one timeout. A precommit timeout already scheduled by line 47 ends the
                // round, which the prevote timeout would only delay; replacing it would leave nothing to
                // end the round once the step moves on to precommit.
                !self.rounds_data[i].timeout_triggered[1])
            {
                tracing::debug!(name: "bft.condition", height = self.height.0, round = self.round, condition = "34", "last orders on prevote period");
                self.rounds_data[i].timeout_triggered[0] = true;
                self.rounds_data[i].active_timeout = Some(Timeout::new(now, self.height, self.round, TMStep::Prevote));
            }

            // line 36: seen 2f+1 valid prevotes: lock, valid, precommit
            // > upon <PROPOSAL, h_p, round_p, v, ∗> from proposer(h_p, round_p) AND 2f+1 <PREVOTE, h_p, round_p, id(v)>
            // > while valid(v) && step_p >= prevote for the first time do
            if (on_roster &&
                is_current_height_and_round &&
                has_enough_info_to_determine_validity &&
                big_threshold <= counts.yes_prevotes &&
                self.rounds_data[i].proposal_is_valid(self.validate_closure.clone()).await == TMStatus::Pass &&
                (self.step == TMStep::Prevote || self.step == TMStep::Precommit)) // TODO: "for the first time"
            {
                let proposal = self.rounds_data[i].proposal.clone();
                let valid_moved = self.valid_value_round.1 != self.round as i64 || self.valid_value_round.0.as_ref() != Some(&proposal);
                // The whole rule waits on the node voting for the proposal, the valid value too: a
                // node that takes a value it does not vote for as valid would propose it again.
                // The prevote timeout precommits nil meanwhile. Nothing is asked once the rule has
                // nothing left to do.
                if (self.step == TMStep::Prevote || valid_moved) && self.votes_for(i).await {
                    tracing::debug!(name: "bft.condition", height = self.height.0, round = self.round, condition = "36", "seen 2f+1 valid prevotes");
                    // The valid value is set first so that the record the precommit is stored in holds it.
                    self.valid_value_round = (Some(proposal.clone()), self.round as i64);
                    if self.step == TMStep::Prevote {
                        tracing::debug!(name: "bft.condition", height = self.height.0, round = self.round, condition = "36-0", "seen 2f+1 valid prevotes");
                        self.step = self.vote(roster, i, true, self.rounds_data[i].proposal_id, Some(proposal)).await;
                    } else if valid_moved {
                        self.write_wal(roster).await;
                    }
                }
            }

            // line 44: seen 2f+1 nil prevotes: precommit nil
            // > upon 2f+1 <PREVOTE, h_p, round_p, nil>
            // > while step_p = prevote do
            if (on_roster &&
                is_current_height_and_round &&
                big_threshold <= counts.nil_prevotes &&
                self.step == TMStep::Prevote)
            {
                tracing::debug!(name: "bft.condition", height = self.height.0, round = self.round, condition = "44", "seen 2f+1 nil prevotes");
                self.step = self.vote(roster, i, true, ValueId::NIL, None).await;
            }

            // line 47: last orders on precommit period
            // > upon 2f+1 <PRECOMMIT, h_p, round_p, ∗> for the first time do
            if (on_roster &&
                is_current_height_and_round &&
                big_threshold <= counts.precommits &&
                !self.rounds_data[i].timeout_triggered[1])
            {
                tracing::debug!(name: "bft.condition", height = self.height.0, round = self.round, condition = "47", "last orders on precommit period");
                self.rounds_data[i].timeout_triggered[1] = true;
                self.rounds_data[i].active_timeout = Some(Timeout::new(now, self.height, self.round, TMStep::Precommit));
            }

            // line 49: value decided
            // > upon <PROPOSAL, h_p, r, v, ∗> from proposer(h_p, r) AND 2f+1 <PRECOMMIT, h_p, r, id(v)>
            // > while decision_p[h_p] = nil do
            // @note(judah): observers only care about this
            if (self.height == self.rounds_data[i].height && // any round
                has_enough_info_to_determine_validity &&
                big_threshold <= counts.yes_precommits &&
                self.rounds_data[i].proposal_is_valid(self.validate_closure.clone()).await == TMStatus::Pass)
            {
                tracing::info!(name: "bft.decided", height = self.rounds_data[i].height.0, round = self.rounds_data[i].round, proposal = %self.rounds_data[i].proposal_id, precommit_stake = counts.yes_precommits);
                let decided = &self.rounds_data[i];
                let tip = self.push_block_closure.0(decided.proposal.clone(), round_data_to_fat_pointer(decided, roster)).await;
                tracing::debug!(name: "bft.roster", height = tip.height.0, members = tip.next_roster.len());
                let decided = self.rounds_data[i].clone();
                self.enter_height_after(roster, &tip, Some(decided));
                let round = self.take_wal_for_height(roster);
                self.start_round(roster, now, round).await;
                break;
            }

            // line 55: round catchup
            // > upon f+1 <∗, h_p, round, ∗, ∗> with round > round_p do
            if (on_roster &&
                self.height == self.rounds_data[i].height &&
                self.round    <  self.rounds_data[i].round  &&
                small_threshold <= counts.anys)
            {
                tracing::debug!(name: "bft.condition", height = self.height.0, round = self.round, condition = "55", "round catchup");
                self.start_round(roster, now, self.rounds_data[i].round).await
            }

            // timeouts
            if let Some(timeout) = &self.rounds_data[i].active_timeout &&
                timeout.time <= now &&
                self.height  == timeout.height &&
                self.round   == timeout.round &&
                on_roster
            {
                // TODO(code): can we just use *our* step or is there a possible sequence issue? (from the presence of step checks, probably not)
                match timeout.step {
                    TMStep::Propose => if self.step == TMStep::Propose {
                        tracing::debug!(name: "bft.timeout", height = self.height.0, round = self.round, phase = "propose");
                        self.step = self.vote(roster, i, false, ValueId::NIL, None).await;
                    },
                    TMStep::Prevote => if self.step == TMStep::Prevote {
                        tracing::debug!(name: "bft.timeout", height = self.height.0, round = self.round, phase = "prevote");
                        self.step = self.vote(roster, i, true, ValueId::NIL, None).await;
                    },
                    TMStep::Precommit => {
                        tracing::debug!(name: "bft.timeout", height = self.height.0, round = self.round, phase = "precommit");
                        self.start_round(roster, now, self.round + 1).await
                    },
                }
            }


            // If this value would have been decided, but we can't validate it because we need its PoW block, let's mark this hash as required
            if (self.height == self.rounds_data[i].height &&
                self.rounds_data[i].has_full_proposal() && // has_enough_info_to_determine_validity &&
                big_threshold <= counts.yes_precommits &&
                self.rounds_data[i].proposal_checked_validity.0 == TMStatus::Fail)
            {
                match self.rounds_data[i].proposal_checked_validity.1 {
                    TMStatusReason::NeedsBlock { hash } => {
                        tracing::debug!(name: "bft.block_needed", height = self.height.0, round = self.round, hash = ?hash);
                    },
                    _ => {
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub latest_status_request_height: Option<BftHeight64>,
    pub latest_status: Option<PacketStatus>,
    pub bft_pk: PubKeyID,             // for convenience // @Todo: @Remove! @@@!!! Don't replicate state like this; look it up from canonical unique sources.
    pub stp_address: STPAddress,      // for convenience // @Todo: @Remove! @@@!!! Don't replicate state like this; look it up from canonical unique sources.
    pub stp_handshake_hash: [u8; 64], // for convenience // @Todo: @Remove! @@@!!! Don't replicate state like this; look it up from canonical unique sources.
    pub next_id_hello: Option<std::time::Instant>, // when to re-send ID_HELLO on this session

    // Gossip state; see `gossip_to_peer`.
    have_seq: u64,
    have_height_round: Option<(BftHeight64, u32)>,
    view_height: BftHeight64,
    view: Vec<PeerRoundView>,
    repair_cursor: u32,
    first_tick: Option<u64>,
    have_sent_height: BftHeight64,
    have_sent: Vec<(u32, u64)>,
    have_sent_tick: Option<u64>,
    have_rotate_tick: Option<u64>,
    have_cursor: u32,
}
/// The Peer for a connection's session, when that session is new to us: a key we have no Peer
/// for, or a known key whose STP handshake hash changed. STP replaces a restarted peer's session
/// in place, so its key never leaves the connection list; the old Peer's hash would fail the new
/// session's ID verification, and we would kill it. The returned Peer is fresh, holds the session's
/// address and hash, and still needs our ID_HELLO. `true` alongside it when it replaced an old one.
/// `None` when the session is the one we already have.
fn peer_for_new_session<'a>(
    peers: &'a mut HashMap<ConnectionKey, Peer>,
    stp_address: &STPAddress,
    handshake_hash: [u8; 64],
) -> Option<(&'a mut Peer, bool)> {
    let () = transport::ASSUME_WANTED_OMITS_ONLY_KILLS;
    let mut new = false;
    let peer = peers.entry(stp_address.connection_key()).or_insert_with(|| { new = true; Peer::default() });
    if !new && peer.stp_handshake_hash == handshake_hash {
        return None;
    }
    *peer = Peer { stp_handshake_hash: handshake_hash, stp_address: stp_address.clone(), ..Peer::default() };
    Some((peer, !new))
}

impl Default for Peer {
    fn default() -> Self { Self {
        latest_status_request_height: Default::default(),
        latest_status:                Default::default(),
        bft_pk:                       Default::default(),
        stp_address:                  Default::default(),
        stp_handshake_hash:           [0u8; 64],
        next_id_hello:                None,
        have_seq:                     0,
        have_height_round:            None,
        view_height:                  BftHeight64(0),
        view:                         Vec::new(),
        repair_cursor:                0,
        first_tick:                   None,
        have_sent_height:             BftHeight64(0),
        have_sent:                    Vec::new(),
        have_sent_tick:               None,
        have_rotate_tick:             None,
        have_cursor:                  0,
    } }
}
impl Peer {
    fn info(&self, connected: bool, bft_key: PubKeyID) -> PeerInfo {
        return PeerInfo {
            connected,
            root_public_bft_key: Some(bft_key),
            latest_status_request_height: self.latest_status_request_height.unwrap_or_default(),
        };
    }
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
// A BFT height is 8 bytes LE in every packet, WAL record and signed chunk: written from the u64.
impl SliceWrite for BftHeight64 { fn write_to(&self, buf: &mut [u8]) -> usize { self.0.write_to(buf) } }
impl SliceRead  for BftHeight64 { fn read_from(buf: &mut &[u8]) -> Option<Self> { Some(Self(u64::read_from(buf)?)) } }

#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FinalizerPeerAddress {
    pub bft_pk: PubKeyID,
    pub address: STPAddress,
}

/// Sign `data` for vote namespacing: the 32-byte `namespace` (a cumulative hash of the
/// slashforks in effect at this height) is appended before signing. A nil namespace
/// (`[0; 32]`) appends nothing, so the no-slashfork case signs byte-for-byte as before —
/// backwards compatible. Mirrored by [`TMSig::verify_with_namespace`].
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

// The signed bytes of a vote carry its round with this bit set for a precommit and clear for a
// prevote. So a round that already has the bit set signs the same bytes as some vote of another
// round: a precommit in round 0x8000_0000 + r is a precommit in round r, and, if the bit were
// added rather than or-ed in, a prevote in round r would be a precommit in round 0x8000_0000 + r.
// Rounds that high are refused on receipt (`check_and_incorporate_msg`); otherwise anyone holding
// honest votes could replay them as votes of another kind and round, and the round-catchup rule
// would move every finalizer to a round whose timeouts last decades.
const PRECOMMIT_ROUND_BIT: u32 = 0x8000_0000;

// Each round a vote names costs a node a RoundData until the height ends, so one faulty finalizer
// naming rounds at will could fill memory; votes further ahead than this are refused. Keep it far
// above how many rounds honest finalizers can get apart: a node that refuses its peers' rounds
// cannot jump to them (line 55) and must time out through each round on its own.
const MAX_ROUNDS_AHEAD: u32 = 1000;

fn make_vote_sign_datas(pub_key: PubKeyID, is_precommit: bool, height: BftHeight64, round: u32, value_id: ValueId) -> [[u8; 76]; 2] {
    let mut sign_data_no = [0; 76];
    sign_data_no[0..32].copy_from_slice(&pub_key.0[..]);
    height.write_to(&mut sign_data_no[64..]);
    (round | if is_precommit { PRECOMMIT_ROUND_BIT } else { 0 }).write_to(&mut sign_data_no[72..]);
    let mut sign_data_yes = sign_data_no;
    value_id.0.write_to(&mut sign_data_yes[32..64]);
    [sign_data_no, sign_data_yes]
}

async fn instance(
    my_root_private_key: SigningKey,
    my_stp_keypair: Option<IdentityKeyPair>,
    my_endpoint: Option<STPAddress>,
    roster: Vec<SortedRosterMember>,
    finalizer_peer_addresses: Vec<FinalizerPeerAddress>,
    maybe_seed: Option<u128>,
    decided: Arc<std::sync::atomic::AtomicU64>,
) -> std::io::Result<()> {
    let block_rng = Arc::new(Mutex::new({
        let seed : u128 = maybe_seed.clone().unwrap_or_else(|| {
            let mut seed_rng = rand::rng();
            ((seed_rng.next_u64() as u128) << 64) | seed_rng.next_u64() as u128
        });
        SimRng::new(seed, 0)
    }));

    let should_propose_bad_value_sometimes = false; // my_endpoint.is_some(); // peer 0 only

    let decisions = Arc::new(Mutex::new(Vec::<(BlockValue, FatPointerToTFC)>::new()));
    let decisions2 = Arc::clone(&decisions);

    let roster2 = roster.clone();
    let pub_key = PubKeyID(VerificationKeyBytes::from(&my_root_private_key.clone()).into());

    entry_point(my_root_private_key, None, my_stp_keypair, my_endpoint, roster, zcash_primitives::bft::PROTOTYPE_PARAMETERS.active_roster_max_n, DEFAULT_MAX_BFT_ADDRESSES, finalizer_peer_addresses, maybe_seed,
        ClosureToProposeNewBlock(Arc::new(move || {
            let block_rng = Arc::clone(&block_rng);
            Box::pin(async move {
                let mut buf = vec![0; 6000]; // TODO: replace with real data
                block_rng.lock().unwrap().fill_bytes(&mut buf);
                if should_propose_bad_value_sometimes == false { buf[0] = 0; }
                Some(BlockValue(buf))
            })
        })),
        ClosureToValidateProposedBlock(Arc::new(move |block| {
            Box::pin(async move {
                if block.0.len() == 0 { (TMStatus::Fail, TMStatusReason::None) }
                else                  { (TMStatus::Pass, TMStatusReason::None) }

                // if block.0.len() == 0 { (TMStatus::Fail, TMStatusReason::None) }
                // else if block.0[0] % 2 == 0 { (TMStatus::Pass, TMStatusReason::None) }
                // else { (TMStatus::Fail, TMStatusReason::None) }
            })
        })),
        ClosureToCheckVote(Arc::new(|_| Box::pin(async { true }))),
        ClosureToPushDecidedBlock(Arc::new(move |block, fat_pointer| {
            let decisions = Arc::clone(&decisions);
            let roster2 = roster2.clone();
            let decided = Arc::clone(&decided);
            Box::pin(async move {
                let height = fat_pointer.get_vote_template().height;
                decisions.lock().unwrap().push((block, fat_pointer.clone()));
                decided.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let mut ret = roster2.clone();
                ret.truncate(3 + decisions.lock().unwrap().len() % 2);
                // Sim/test has no slashforks → nil namespace (backwards-compatible no-op).
                HostTip { height, certificate: fat_pointer, next_roster: ret, next_vote_namespace: VoteNamespace::NIL, next_strict_quorum: false }
            })
        })),
        ClosureToUpdatePeers(Arc::new(move |_all_peers| { Box::pin(async move {
        })})),

        ClosureToAccessBft(Arc::new(move |_bft_state, _key_addr_map| { Box::pin(async move {
        })})),

        ClosureToFetchDecidedRound(Arc::new(|_| None)),
        // This runner keeps nothing across a restart.
        ClosureToWriteWal(Arc::new(|_, _| Box::pin(async { true }))),
        ClosureToReadDecidedTip(Arc::new(|_| None)),
        Vec::new(),
        Vec::new(),
        VoteNamespace::NIL, // initial_vote_namespace: no slashforks in the sim
        false,     // initial_strict_quorum
        None,      // signing_floor: nothing is imported
    ).await
}

/// Parses "IP[:port]" (IPv4 or bracketed IPv6 with port) into (16-byte IPv6, port)
pub fn parse_to_ipv6_bytes(s: &str) -> Result<(Ipv6Addr, u16), std::net::AddrParseError> {
    let sa: SocketAddr = s.parse()?;

    let (ip6, port) = match sa {
        SocketAddr::V4(v4) => {
            // Map IPv4 to IPv6-mapped ::ffff:a.b.c.d
            (v4.ip().to_ipv6_mapped(), v4.port())
        }
        SocketAddr::V6(v6) => (*v6.ip(), v6.port()),
    };

    Ok((ip6.octets().into(), port))
}

use std::hash::{Hash, Hasher};
pub fn addr_string_to_stuff(addr: &str) -> (IdentityKeyPair, STPAddress) {
    let mut hasher = DefaultHasher::new();
    hasher.write(addr.as_bytes());
    let seed = hasher.finish();

    let mut other_seed = [0; 32];
    rand_chacha::ChaCha20Rng::seed_from_u64(seed).fill(&mut other_seed);
    let static_keypair = new_keypair_from_connect_magic1_with_seed(CRYPTO_MAGIC, other_seed).unwrap();

    let (ip, port) = match parse_to_ipv6_bytes(addr) {
        Ok(v) => v,
        Err(err) => panic!("failed to parse IPV6 from {addr}"),
    };
    (
        static_keypair.clone(),
        STPAddress {
            ip,
            port,
            magic1: CRYPTO_MAGIC,
            key: static_keypair.public.clone().try_into().unwrap(),
        },
    )
}


// Stopgap budget counted in distinct STP endpoints, shared across all identities.
pub const DEFAULT_MAX_BFT_ADDRESSES: usize = 4096;

#[derive(Debug, Clone)]
pub struct BftAddressMap {
    max_addresses: usize,
    pub by_key:  HashMap<PubKeyID, HashMap<STPAddress, Option<PeerAttestation>>>,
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

    fn insert(&mut self, roster: &HashSet<PubKeyID>, key: &PubKeyID, addr: &STPAddress, attestation: Option<PeerAttestation>) {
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
            let endpoint = routes.keys().next().expect("nonempty route bucket").clone();
            self.remove_route(owner, &endpoint);
        }
        self.by_key.entry(*key).or_default().insert(addr.clone(), attestation);
        self.by_addr.insert(addr.clone(), *key);
    }
    /// Reads `by_addr`. Note that there is a risk that the `addr` entry to will not exist
    /// if it has been pruned. For a connected peer, use `key_of` instead.
    pub fn get_key(&self, addr: &STPAddress) -> Option<&PubKeyID> { self.by_addr.get(addr) }

    /// The key `peer` proved in ID_HELLO. Until it has, the key mapped to `addr`, or NIL.
    pub fn key_of(&self, peer: &Peer, addr: &STPAddress) -> PubKeyID {
        if peer.bft_pk != PubKeyID::NIL {
            peer.bft_pk
        } else {
            self.get_key(addr).copied().unwrap_or(PubKeyID::NIL)
        }
    }

    pub fn get_addrs(&self, key: &PubKeyID) -> impl Iterator<Item = (&STPAddress, &Option<PeerAttestation>)> { self.by_key.get(key).map(|v| v.iter()).unwrap_or_default() }

    pub fn contains_key(&self, key: &PubKeyID) -> bool { self.by_key.contains_key(key) }

    pub fn all_addrs(&self) -> impl Iterator<Item = (&STPAddress, &PubKeyID)> { self.by_addr.iter() }
}

#[test]
fn full_address_map_prioritizes_roster_coverage() {
    let voter = PubKeyID([1; 32]);
    let reserve = PubKeyID([2; 32]);
    let ordinary = PubKeyID([3; 32]);
    let roster = HashSet::from([voter, reserve]);
    let endpoint = |port: usize| STPAddress {
        ip: std::net::Ipv6Addr::LOCALHOST,
        port: port as u16,
        magic1: CRYPTO_MAGIC,
        key: vec![0; 32],
    };
    let mut disabled = BftAddressMap::with_limit(0);
    disabled.insert(&roster, &voter, &endpoint(0), None);
    assert!(disabled.by_addr.is_empty() && disabled.by_key.is_empty());

    let limit = 4;
    let mut map = BftAddressMap::with_limit(limit);
    for port in 0..limit {
        map.insert(&roster, &voter, &endpoint(port), None);
    }
    let extra = endpoint(limit);
    map.insert(&roster, &ordinary, &extra, None);
    assert!(map.get_key(&extra).is_none());
    map.insert(&roster, &reserve, &extra, None);
    assert_eq!(map.get_key(&extra), Some(&reserve));
    assert_eq!(map.get_addrs(&voter).count(), limit - 1);
    map.insert(&roster, &ordinary, &extra, None);
    assert_eq!(map.get_key(&extra), Some(&reserve));

    // Once the host drops the reserve, a newly rostered identity gets its slot.
    let rotated = HashSet::from([voter, ordinary]);
    map.last_packet_utcs.insert(reserve, 1);
    map.insert(&rotated, &ordinary, &endpoint(limit + 1), None);
    assert!(!map.contains_key(&reserve));
    assert!(!map.last_packet_utcs.contains_key(&reserve));
    assert!(map.get_key(&extra).is_none());
    assert_eq!(map.by_addr.len(), limit);
    for (key, routes) in &map.by_key {
        for addr in routes.keys() {
            assert_eq!(map.get_key(addr), Some(key));
        }
    }
}

/// A finalizer played by a test. What it sends the node arrives as from a connected peer, after
/// the transport; what the node sends it comes back here instead of going to a socket.
pub struct SyntheticBftPeer {
    pub address: STPAddress,
    /// The STP handshake hash the node holds for this connection; ID_HELLO signs over it.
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

/// Ticks the engine loop has finished: consensus updated, and what it sent handed out. A test that
/// advances the clock waits for this to move rather than for time to pass.
pub static TICKS_DONE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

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

/// The ID_HELLO a finalizer holding `signing_key` sends first on a connection with
/// `handshake_hash`, header and status included, as the node's own is built.
pub fn id_hello_packet(signing_key: &SigningKey, handshake_hash: &[u8; 64]) -> Vec<u8> {
    let hash_key_for_stp_handshake_hash = HashKey(blake3::Hasher::new_derive_key("Tenderlink ID Hello STP Handshake Hash").finalize().into());
    let keyed_hash_of_stp_handshake_hash = hash_key_for_stp_handshake_hash.hash(&handshake_hash[..]);
    let verification = PacketIdVerification {
        pk: PubKeyID(VerificationKeyBytes::from(signing_key).into()),
        sig: TMSig(signing_key.sign(&keyed_hash_of_stp_handshake_hash[..]).to_bytes()),
    };
    let mut buf = [0u8; 2048];
    let mut o = PacketHeader::new::<PACKET_TYPE_ID_HELLO>().write_to(&mut buf);
    o += verification.write_to(&mut buf[o..]);
    buf[..o].to_vec()
}

/// What the engine held at the end of its last tick. Only kept once a test sets
/// [`PUBLISH_ENGINE_VIEW`], so a node pays one load per tick for it.
#[derive(Debug)]
pub struct EngineView {
    pub height: BftHeight64,
    pub round: u32,
    pub step: TMStep,
    pub vote_namespace: VoteNamespace,
    pub roster: Vec<SortedRosterMember>,
    pub active_roster_max_n: usize,
    pub hash_keys: HashKeys,
}

// By hand: HashKeys lives in zcash_primitives and is not Clone, though every field is Copy.
impl Clone for EngineView {
    fn clone(&self) -> Self {
        let hk = &self.hash_keys;
        EngineView {
            height: self.height,
            round: self.round,
            step: self.step,
            vote_namespace: self.vote_namespace,
            roster: self.roster.clone(),
            active_roster_max_n: self.active_roster_max_n,
            hash_keys: HashKeys { proposer: hk.proposer, value_id: hk.value_id, connect_contention: hk.connect_contention, proposal_sig: hk.proposal_sig },
        }
    }
}

pub static PUBLISH_ENGINE_VIEW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ENGINE_VIEW: Mutex<Option<EngineView>> = Mutex::new(None);

/// Engine-loop passes finished, ticking or not. Three passes after an input arrives, the engine
/// has taken it in, read it and, if a tick was due, acted on it and handed out what it sent.
pub static LOOP_PASSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

// One per process: a process runs one engine. Where a test runs several, each wake gives the
// others a spurious pass, which only takes in and hands out packets.
static ENGINE_WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// The least time from one engine pass's start to the next when a wake ends the idle sleep early,
/// so a stream of wakes (a busy peer set) shares passes instead of spinning the loop.
const WOKEN_PASS_MIN: std::time::Duration = std::time::Duration::from_millis(2);

/// Start the engine loop's next pass now rather than at the end of its idle sleep, for input that
/// reaches it around the transport, such as a synthetic peer's packets. Ticks still follow the
/// clock, so an early pass only takes in and hands out packets sooner. Wakes that arrive together
/// share one pass, and woken passes start at least WOKEN_PASS_MIN apart. Callable from any thread.
pub fn wake_engine() {
    ENGINE_WAKE.notify_one();
}

fn publish_engine_view(bft_state: &TMState, roster: &[SortedRosterMember]) {
    if !PUBLISH_ENGINE_VIEW.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let hk = &bft_state.hash_keys;
    *ENGINE_VIEW.lock().unwrap() = Some(EngineView {
        height: bft_state.height,
        round: bft_state.round,
        step: bft_state.step,
        vote_namespace: bft_state.vote_namespace,
        roster: roster.to_vec(),
        active_roster_max_n: bft_state.active_roster_max_n,
        hash_keys: HashKeys { proposer: hk.proposer, value_id: hk.value_id, connect_contention: hk.connect_contention, proposal_sig: hk.proposal_sig },
    });
}

/// The engine as of its last tick, once [`PUBLISH_ENGINE_VIEW`] is set and it has ticked.
pub fn engine_view() -> Option<EngineView> {
    ENGINE_VIEW.lock().unwrap().clone()
}

/// The roster index of the proposer for `height` and `round`, as the engine picks it.
pub fn proposer_index(hash_keys: &HashKeys, roster: &[SortedRosterMember], active_roster_max_n: usize, height: BftHeight64, round: u32) -> Option<usize> {
    TMState::proposer_from_height_round(hash_keys, roster, active_roster_max_n, height, round).0
}

/// The id a proposal of `value` goes by.
pub fn value_id_of(hash_keys: &HashKeys, value: &[u8]) -> ValueId {
    ValueId(hash_keys.value_id.hash(value))
}

/// A HAVE saying the sender is at `height` and `round` and holds none of its proposal or votes,
/// so the node sends it everything it has for them that it has not sent it lately.
pub fn status_packet_needing_everything(height: BftHeight64, round: u32, roster_n: usize) -> Vec<u8> {
    let mut buf = [0u8; PACKET_HEADER_SIZE + HAVE_FIXED_SIZE];
    let mut o = PacketHeader::new::<PACKET_TYPE_HAVE>().write_to(&mut buf);
    o += write_have_fixed(next_have_seq(), height, round, roster_n.min(VOTE_BITS_MAX), 0, &mut buf[o..]);
    buf[..o].to_vec()
}

/// A prevote or precommit packet carrying one vote, by the finalizer holding `signing_key` at
/// `roster_i`: for `value_id`, or nil when it is `ValueId::NIL`.
pub fn vote_packet(signing_key: &SigningKey, roster_i: u16, is_precommit: bool, height: BftHeight64, round: u32, value_id: ValueId, vote_namespace: &VoteNamespace) -> Vec<u8> {
    let pub_key = PubKeyID(VerificationKeyBytes::from(signing_key).into());
    let is_yes = value_id != ValueId::NIL;
    let sign_data = make_vote_sign_datas(pub_key, is_precommit, height, round, value_id)[is_yes as usize];
    let mut packet = PacketVotes {
        no_votes_n: !is_yes as u8,
        yes_votes_n: is_yes as u8,
        round,
        height,
        value_id,
        ..Default::default()
    };
    packet.votes[0] = PubKeySig { roster_i, sig: TMSig(sign_with_namespace(signing_key, &sign_data, vote_namespace)) };
    let mut buf = [0u8; 2048];
    let mut o = PacketHeader::new_(PACKET_TYPE_PREVOTE_SIGNATURES + is_precommit as u8).write_to(&mut buf);
    o += packet.write_to(&mut buf[o..]);
    buf[..o].to_vec()
}

/// How many chunks a proposal of `value_len` bytes is sent in.
pub fn proposal_chunks_n(value_len: usize) -> usize {
    value_len.div_ceil(PROPOSAL_CHUNK_DATA_SIZE)
}

/// What the proposer signs for chunk `chunk_i` of `value`: the chunk header, then the chunk.
/// `write_signed_proposal_chunk` and the receive path check signatures over these same bytes.
fn proposal_chunk_signed_bytes(value: &BlockValue, value_id: ValueId, height: BftHeight64, round: u32, valid_round: i64, chunk_i: usize) -> Vec<u8> {
    let hdr = PacketProposalChunkHeader {
        chunk_i: chunk_i as u32, proposal_size: value.0.len() as u32, round, valid_round, height, proposal_id: value_id,
    };
    let (chunk_o, chunk_size) = value.chunk_o_size(chunk_i);
    let mut bytes = vec![0u8; PacketProposalChunkHeader::SERIALIZED_SIZE];
    hdr.write_to(&mut bytes);
    bytes.extend_from_slice(&value.0[chunk_o..chunk_o + chunk_size]);
    bytes
}

/// The proposer's signature on each chunk of `value`, in chunk order.
fn proposal_chunk_sigs(signing_key: &SigningKey, value: &[u8], value_id: ValueId, height: BftHeight64, round: u32, valid_round: i64, vote_namespace: &VoteNamespace) -> Vec<TMSig> {
    let value = BlockValue(value.to_vec());
    (0..value.chunks_n()).map(|chunk_i| {
        let signed = proposal_chunk_signed_bytes(&value, value_id, height, round, valid_round, chunk_i);
        TMSig(sign_with_namespace(signing_key, &signed, vote_namespace))
    }).collect()
}

/// The proposal chunk packets for `value`, signed by the proposer holding `signing_key`, each
/// with a status at `height` and `round`. `value_id` is what the chunks claim to be a part of,
/// normally [`value_id_of`] the value.
pub fn proposal_chunk_packets(signing_key: &SigningKey, value: &[u8], value_id: ValueId, height: BftHeight64, round: u32, valid_round: i64, vote_namespace: &VoteNamespace, _roster_n: usize) -> Vec<Vec<u8>> {
    let sigs = proposal_chunk_sigs(signing_key, value, value_id, height, round, valid_round, vote_namespace);
    let value = BlockValue(value.to_vec());
    (0..value.chunks_n()).map(|chunk_i| {
        // Header, status, chunk header, chunk and signature fit the signed packet size by
        // construction: a chunk holds at most PROPOSAL_CHUNK_DATA_SIZE bytes.
        let mut buf = vec![0u8; PROPOSAL_PACKET_SIZE];
        let mut header = PacketHeader::new::<PACKET_TYPE_PROPOSAL_CHUNK>();
        header.tag |= PACKET_TAG_STATUS_FLAG;
        let mut o = header.write_to(&mut buf);
        o += PacketStatus { height, round }.write_to(&mut buf[o..]);
        let signed = proposal_chunk_signed_bytes(&value, value_id, height, round, valid_round, chunk_i);
        buf[o..o + signed.len()].copy_from_slice(&signed);
        o += signed.len();
        buf[o..o + 64].copy_from_slice(&sigs[chunk_i].0);
        o += 64;
        buf.truncate(o);
        buf
    }).collect()
}

/// What one packet a node sent carries, as far as consensus goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SentConsensus {
    /// A vote by the finalizer at `roster_i`; `value_id` is `ValueId::NIL` for nil.
    Vote { is_precommit: bool, height: BftHeight64, round: u32, value_id: ValueId, roster_i: u16 },
    /// One chunk of a proposal, as the proposer of `height` and `round` signed it.
    ProposalChunk { height: BftHeight64, round: u32, valid_round: i64, proposal_id: ValueId, chunk_i: u32 },
}

/// The votes and proposal chunks in a packet a node sent; nothing for any other packet.
pub fn sent_consensus(packet: &[u8]) -> Vec<SentConsensus> {
    let buf = &mut &packet[..];
    let Some(header) = PacketHeader::read_from(buf) else { return Vec::new(); };
    if header.has_status() && PacketStatus::read_from(buf).is_none() {
        return Vec::new();
    }
    let packet_type = header.type_();
    if packet_type == PACKET_TYPE_PROPOSAL_CHUNK {
        let Some(hdr) = PacketProposalChunkHeader::read_from(buf) else { return Vec::new(); };
        return vec![SentConsensus::ProposalChunk { height: hdr.height, round: hdr.round, valid_round: hdr.valid_round, proposal_id: hdr.proposal_id, chunk_i: hdr.chunk_i }];
    }
    if packet_type != PACKET_TYPE_PREVOTE_SIGNATURES && packet_type != PACKET_TYPE_PRECOMMIT_SIGNATURES {
        return Vec::new();
    }
    let Some(votes) = PacketVotes::read_from(buf) else { return Vec::new(); };
    let is_precommit = packet_type == PACKET_TYPE_PRECOMMIT_SIGNATURES;
    (0..(votes.no_votes_n + votes.yes_votes_n) as usize).map(|vote_i| SentConsensus::Vote {
        is_precommit,
        height: votes.height,
        round: votes.round,
        value_id: if vote_i < votes.no_votes_n as usize { ValueId::NIL } else { votes.value_id },
        roster_i: votes.votes[vote_i].roster_i,
    }).collect()
}


/// Serialize the signed application chunk, including restored proposal signatures. The outer
/// packet header/status are not signed and are written by the caller.
fn write_signed_proposal_chunk(round_data: &RoundData, chunk_i: usize,
                               proposer_pub_key: PubKeyID, buf: &mut [u8]) -> Option<usize> {
    let chunk_hdr = PacketProposalChunkHeader {
        height: round_data.height, round: round_data.round,
        chunk_i: chunk_i.try_into().unwrap(),
        proposal_size: round_data.proposal.0.len().try_into().unwrap(),
        proposal_id: round_data.proposal_id,
        valid_round: round_data.proposal_valid_round,
    };
    let mut o = chunk_hdr.write_to(buf);
    let (chunk_o, chunk_size) = round_data.proposal.chunk_o_size(chunk_i);
    o += round_data.proposal.0[chunk_o..chunk_o + chunk_size].write_to(&mut buf[o..]);
    let sig_o = o;
    o += round_data.proposal_sigs[chunk_i].0.write_to(&mut buf[o..]);

    #[cfg(debug_assertions)] // self-check signatures as sanity check
    match round_data.proposal_sigs[chunk_i].verify_with_namespace(proposer_pub_key, &buf[..sig_o], &round_data.vote_namespace) {
        Ok(_) => {}
        Err((err, _)) => {
            tracing::debug!(name: "bft.proposal_signature_invalid",
                height = round_data.height.0, round = round_data.round, chunk = chunk_i,
                proposer = %proposer_pub_key, proposal = %chunk_hdr.proposal_id, error = %err);
            return None;
        }
    }
    Some(o)
}

// Consensus gossip. Tendermint's proofs assume that whatever one correct node sends or receives
// reaches every correct node within a bound once the network is synchronous, so a node passes on
// every proposal chunk and vote it holds for its height, a faulty finalizer's second vote
// included, until each peer says it has it. Each tick a node sends every peer a HAVE: which
// chunks and votes it holds, for the rounds of its height whose holdings changed since it last
// told that peer, plus a slow rotation over all of them in case a HAVE was lost. It then sends a
// peer what the peer's newest HAVE says it lacks, within a byte budget per peer and tick that
// shrinks by what the transport has not yet put on the wire. What it sent is not sent again
// until a retry interval passes without the peer reporting it. TENDERLINK.md has the reasoning.

const GOSSIP_BYTES_PER_PEER_TICK:   usize = 20_000;
/// At least this fraction of a tick's budget goes to the rotation over every round, so the
/// current round's traffic cannot starve the others.
const GOSSIP_REPAIR_SHARE_DIV:      usize = 4;
const GOSSIP_RETRY_MIN_TICKS:       u64   = 4;
const GOSSIP_RETRY_MAX_TICKS:       u64   = 16;
/// How long a new peer has to send its first HAVE before it is served from its status alone.
const GOSSIP_FIRST_HAVE_WAIT_TICKS: u64   = 8;
const HAVE_REFRESH_TICKS:           u64   = 4;
const VOTE_BITS_MAX:                usize = 256;
type VoteBits = [u64; VOTE_BITS_MAX / 64];
const PROPOSAL_CHUNKS_MAX:          usize = PROPOSAL_MAX_SIZE.div_ceil(PROPOSAL_CHUNK_DATA_SIZE);
const PACKET_VOTES_FIXED_SIZE:      usize = 1 + 1 + 4 + 8 + 32;
const PACKET_VOTE_SIZE:             usize = 2 + 64;
/// As many votes as fit one datagram, so losing a datagram loses no more than one packet.
const VOTES_PER_PACKET:             usize = (PROPOSAL_PACKET_SIZE - PACKET_HEADER_SIZE - PACKET_STATUS_SIZE - PACKET_VOTES_FIXED_SIZE) / PACKET_VOTE_SIZE;
const_assert!(VOTES_PER_PACKET <= 18);
const HAVE_FIXED_SIZE:              usize = 8 + 8 + 4 + 2 + 2;
const HAVE_ROUND_MAX_SIZE:          usize = PROPOSAL_PACKET_SIZE - PACKET_HEADER_SIZE - HAVE_FIXED_SIZE;

fn bits_get(bits: &[u64], i: usize) -> bool { bits.get(i / 64).is_some_and(|&word| word >> (i % 64) & 1 != 0) }
fn bits_set(bits: &mut [u64], i: usize) { bits[i / 64] |= 1 << (i % 64); }
fn bits_count(bits: &[u64]) -> usize { bits.iter().map(|word| word.count_ones() as usize).sum() }

fn write_bits(bits: &[u64], n: usize, buf: &mut [u8]) -> usize {
    let bytes_n = n.div_ceil(8);
    for b in 0..bytes_n {
        buf[b] = (bits.get(b / 8).copied().unwrap_or(0) >> (b % 8 * 8)) as u8;
    }
    if n % 8 != 0 {
        buf[bytes_n - 1] &= (1u8 << (n % 8)) - 1;
    }
    bytes_n
}

fn read_bits(buf: &mut &[u8], n: usize, bits: &mut [u64]) -> Option<()> {
    let bytes_n = n.div_ceil(8);
    if buf.len() < bytes_n || bits.len() * 64 < n { return None; }
    for b in 0..bytes_n {
        bits[b / 8] |= (buf[b] as u64) << (b % 8 * 8);
    }
    for (w, word) in bits.iter_mut().enumerate() {
        let lo = w * 64;
        if lo >= n { *word = 0; } else if n - lo < 64 { *word &= (1u64 << (n - lo)) - 1; }
    }
    *buf = &buf[bytes_n..];
    Some(())
}

/// How many of a round's finalizers can have votes in it, as far as gossip tracks them.
fn round_voters_n(rd: &RoundData) -> usize {
    active_roster_len(&rd.roster, rd.active_roster_max_n).min(rd.msg_val_sigs.len()).min(VOTE_BITS_MAX)
}

/// Which chunks and votes of one round a node holds: what a HAVE says of a round, and what a
/// node records of a peer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct HaveRound {
    round: u32,
    proposal_id: ValueId,
    chunks_n: usize,
    chunk_bits: Vec<u64>,
    nil: [VoteBits; 2],
    values: Vec<(ValueId, [VoteBits; 2])>,
}

impl HaveRound {
    fn empty(round: u32) -> Self { HaveRound { round, ..Default::default() } }

    fn of(rd: &RoundData) -> Self {
        let mut have = HaveRound::empty(rd.round);
        have.proposal_id = rd.proposal_id;
        have.chunks_n    = rd.proposal_sigs.len();
        have.chunk_bits  = vec![0; have.chunks_n.div_ceil(64)];
        for (chunk_i, sig) in rd.proposal_sigs.iter().enumerate() {
            if *sig != TMSig::NIL { bits_set(&mut have.chunk_bits, chunk_i); }
        }
        for roster_i in 0..round_voters_n(rd) {
            for is_precommit in 0..2 {
                if rd.msg_nil_sigs.get(roster_i).is_some_and(|sigs| sigs[is_precommit] != TMSig::NIL) {
                    bits_set(&mut have.nil[is_precommit], roster_i);
                }
                for (value_id, sig) in [rd.msg_val_sigs[roster_i][is_precommit], rd.other_vote(roster_i, is_precommit)] {
                    if sig != TMSig::NIL && value_id != ValueId::NIL { have.set_vote(is_precommit, value_id, roster_i); }
                }
            }
        }
        // A HAVE may not fit every value, so the ones that matter most go first.
        let proposal_id = rd.proposal_id;
        have.values.sort_by_key(|(value_id, bits)| (*value_id != proposal_id, std::cmp::Reverse(bits_count(&bits[0]) + bits_count(&bits[1])), *value_id));
        have
    }

    fn set_vote(&mut self, is_precommit: usize, value_id: ValueId, roster_i: usize) {
        if roster_i >= VOTE_BITS_MAX { return; }
        if value_id == ValueId::NIL {
            bits_set(&mut self.nil[is_precommit], roster_i);
            return;
        }
        let i = match self.values.iter().position(|value| value.0 == value_id) {
            Some(i) => i,
            None => { self.values.push((value_id, [VoteBits::default(); 2])); self.values.len() - 1 }
        };
        bits_set(&mut self.values[i].1[is_precommit], roster_i);
    }

    fn has_vote(&self, is_precommit: usize, value_id: ValueId, roster_i: usize) -> bool {
        if value_id == ValueId::NIL { return bits_get(&self.nil[is_precommit], roster_i); }
        self.values.iter().any(|value| value.0 == value_id && bits_get(&value.1[is_precommit], roster_i))
    }

    /// Whether a node holding this would store chunks of `proposal_id`. One holding another
    /// proposal's chunks refuses them, or takes them as proof its proposer signed two values;
    /// either way it stores one proposal per round, and a decided one reaches it by adoption once
    /// it has the decision's precommits.
    fn takes_chunks_of(&self, proposal_id: ValueId) -> bool {
        self.proposal_id == ValueId::NIL || self.proposal_id == proposal_id
    }

    fn has_chunk(&self, proposal_id: ValueId, chunk_i: usize) -> bool {
        self.proposal_id == proposal_id && bits_get(&self.chunk_bits, chunk_i)
    }

    fn set_chunk(&mut self, proposal_id: ValueId, chunks_n: usize, chunk_i: usize) {
        if self.proposal_id != proposal_id || self.chunks_n != chunks_n {
            self.proposal_id = proposal_id;
            self.chunks_n    = chunks_n;
            self.chunk_bits  = vec![0; chunks_n.div_ceil(64)];
        }
        if chunk_i < chunks_n { bits_set(&mut self.chunk_bits, chunk_i); }
    }

    fn items_n(&self) -> usize {
        bits_count(&self.chunk_bits) + bits_count(&self.nil[0]) + bits_count(&self.nil[1]) +
            self.values.iter().map(|(_, bits)| bits_count(&bits[0]) + bits_count(&bits[1])).sum::<usize>()
    }

    fn wire_size(&self, vote_bits_n: usize, values_n: usize) -> usize {
        let have_n = bits_count(&self.chunk_bits);
        let chunk_bitmap = if have_n > 0 && have_n < self.chunks_n { self.chunks_n.div_ceil(8) } else { 0 };
        let b = vote_bits_n.div_ceil(8);
        4 + 32 + 2 + 2 + chunk_bitmap + 2 * b + 1 + values_n * (32 + 2 * b)
    }

    /// Leaves out the last values if the round would not fit one HAVE. A peer then thinks this
    /// node lacks their votes and sends them again, which costs bandwidth and loses nothing.
    fn write_to(&self, vote_bits_n: usize, buf: &mut [u8]) -> usize {
        let have_n = bits_count(&self.chunk_bits);
        let mut values_n = self.values.len().min(u8::MAX as usize);
        while values_n > 0 && self.wire_size(vote_bits_n, values_n) > HAVE_ROUND_MAX_SIZE {
            values_n -= 1;
        }
        let mut o = 0;
        o += self.round.write_to(&mut buf[o..]);
        o += self.proposal_id.0.write_to(&mut buf[o..]);
        o += (self.chunks_n as u16).write_to(&mut buf[o..]);
        o += (have_n as u16).write_to(&mut buf[o..]);
        if have_n > 0 && have_n < self.chunks_n {
            o += write_bits(&self.chunk_bits, self.chunks_n, &mut buf[o..]);
        }
        for is_precommit in 0..2 {
            o += write_bits(&self.nil[is_precommit], vote_bits_n, &mut buf[o..]);
        }
        o += (values_n as u8).write_to(&mut buf[o..]);
        for (value_id, bits) in &self.values[..values_n] {
            o += value_id.0.write_to(&mut buf[o..]);
            for is_precommit in 0..2 {
                o += write_bits(&bits[is_precommit], vote_bits_n, &mut buf[o..]);
            }
        }
        o
    }

    fn read_from(buf: &mut &[u8], vote_bits_n: usize) -> Option<Self> {
        let mut have = HaveRound::empty(u32::read_from(buf)?);
        have.proposal_id = ValueId(SliceRead::read_from(buf)?);
        have.chunks_n    = u16::read_from(buf)? as usize;
        let have_n       = u16::read_from(buf)? as usize;
        if have.chunks_n > PROPOSAL_CHUNKS_MAX || have_n > have.chunks_n { return None; }
        have.chunk_bits = vec![0; have.chunks_n.div_ceil(64)];
        if have_n == have.chunks_n {
            for chunk_i in 0..have_n { bits_set(&mut have.chunk_bits, chunk_i); }
        } else if have_n > 0 {
            read_bits(buf, have.chunks_n, &mut have.chunk_bits)?;
        }
        for is_precommit in 0..2 {
            read_bits(buf, vote_bits_n, &mut have.nil[is_precommit])?;
        }
        let values_n = u8::read_from(buf)?;
        for _ in 0..values_n {
            let value_id = ValueId(SliceRead::read_from(buf)?);
            let mut bits = [VoteBits::default(); 2];
            for is_precommit in 0..2 {
                read_bits(buf, vote_bits_n, &mut bits[is_precommit])?;
            }
            if value_id != ValueId::NIL && !have.values.iter().any(|value| value.0 == value_id) {
                have.values.push((value_id, bits));
            }
        }
        Some(have)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PacketHave {
    seq: u64,
    height: BftHeight64,
    round: u32,
    vote_bits_n: usize,
    rounds: Vec<HaveRound>,
}

impl PacketHave {
    fn read_from(buf: &mut &[u8]) -> Option<Self> {
        let mut have = PacketHave {
            seq:         u64::read_from(buf)?,
            height:      BftHeight64::read_from(buf)?,
            round:       u32::read_from(buf)?,
            vote_bits_n: u16::read_from(buf)? as usize,
            rounds:      Vec::new(),
        };
        let rounds_n = u16::read_from(buf)?;
        if have.vote_bits_n > VOTE_BITS_MAX { return None; }
        for _ in 0..rounds_n {
            have.rounds.push(HaveRound::read_from(buf, have.vote_bits_n)?);
        }
        Some(have)
    }
}

fn write_have_fixed(seq: u64, height: BftHeight64, round: u32, vote_bits_n: usize, rounds_n: usize, buf: &mut [u8]) -> usize {
    let mut o = 0;
    o += seq.write_to(&mut buf[o..]);
    o += height.write_to(&mut buf[o..]);
    o += round.write_to(&mut buf[o..]);
    o += (vote_bits_n as u16).write_to(&mut buf[o..]);
    o += (rounds_n as u16).write_to(&mut buf[o..]);
    o
}

static HAVE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A peer drops a HAVE no newer than the newest it took, and keeps what it took for as long as
/// the session lasts. Starting from the clock keeps the sequence rising if this engine starts
/// again on a session that outlived it.
fn next_have_seq() -> u64 {
    use std::sync::atomic::Ordering;
    let now_us = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64);
    HAVE_SEQ.fetch_max(now_us, Ordering::Relaxed);
    HAVE_SEQ.fetch_add(1, Ordering::Relaxed) + 1
}

/// The header and status every vote and chunk packet goes out with. A HAVE carries its own height
/// and round, so it goes out without a status.
fn write_gossip_header(packet_type: u8, bft_state: &TMState, buf: &mut [u8]) -> usize {
    let mut header = PacketHeader::new_(packet_type);
    header.tag |= PACKET_TAG_STATUS_FLAG;
    trace_packet_tag_send(header);
    let mut o = header.write_to(buf);
    o += PacketStatus { height: bft_state.height, round: bft_state.round }.write_to(&mut buf[o..]);
    o
}

/// What a node knows of one round of a peer's.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PeerRoundView {
    /// As the peer's newest HAVE reports it.
    have: HaveRound,
    /// What was sent to the peer, or received from it, since `sent_tick`.
    sent: HaveRound,
    sent_tick: Option<u64>,
    retry_ticks: u64,
    reported_n_at_retry: usize,
}

impl PeerRoundView {
    fn new(round: u32) -> Self {
        PeerRoundView { have: HaveRound::empty(round), sent: HaveRound::empty(round), sent_tick: None, retry_ticks: GOSSIP_RETRY_MIN_TICKS, reported_n_at_retry: 0 }
    }

    fn knows_vote(&self, is_precommit: usize, value_id: ValueId, roster_i: usize) -> bool {
        self.have.has_vote(is_precommit, value_id, roster_i) || self.sent.has_vote(is_precommit, value_id, roster_i)
    }

    fn knows_chunk(&self, proposal_id: ValueId, chunk_i: usize) -> bool {
        self.have.has_chunk(proposal_id, chunk_i) || self.sent.has_chunk(proposal_id, chunk_i)
    }

    /// Forgets what was sent once the retry interval is up, so whatever the peer still lacks goes
    /// again. The interval doubles each time the peer has reported nothing new since the last.
    fn expire(&mut self, tick: u64) {
        let Some(sent_tick) = self.sent_tick else { return; };
        if tick < sent_tick + self.retry_ticks { return; }
        let reported_n = self.have.items_n();
        if reported_n <= self.reported_n_at_retry {
            self.retry_ticks = (self.retry_ticks * 2).min(GOSSIP_RETRY_MAX_TICKS);
        }
        self.reported_n_at_retry = reported_n;
        self.sent      = HaveRound::empty(self.sent.round);
        self.sent_tick = None;
    }
}

fn peer_round_view(view: &mut Vec<PeerRoundView>, round: u32) -> &mut PeerRoundView {
    let i = match view.binary_search_by_key(&round, |v| v.have.round) {
        Ok(i)  => i,
        Err(i) => { view.insert(i, PeerRoundView::new(round)); i }
    };
    &mut view[i]
}

fn set_peer_view_height(peer: &mut Peer, height: BftHeight64) {
    if peer.view_height != height {
        peer.view.clear();
        peer.view_height   = height;
        peer.repair_cursor = 0;
    }
}

fn cached_round(bft_state: &TMState, height: BftHeight64) -> Option<&RoundData> {
    let base = bft_state.recent_commit_round_cache.first()?.height;
    let offset = usize::try_from(height.0.checked_sub(base.0)?).ok()?;
    bft_state.recent_commit_round_cache.get(offset).filter(|rd| rd.height == height)
}

fn decided_round(bft_state: &TMState, height: BftHeight64) -> Option<&RoundData> {
    cached_round(bft_state, height).or_else(|| {
        bft_state.fetched_decided_rounds.iter().find(|entry| entry.0 == height).and_then(|entry| entry.1.as_ref())
    })
}

fn startup_height(decided_rounds: &[RoundData]) -> BftHeight64 {
    decided_rounds.last().map_or(BftHeight64(0), |rd| rd.height.checked_next().expect("decided BFT height overflow"))
}

/// Whether this node holds anything a peer at `height` could be sent for `round`: a round of its
/// own height, or the round that decided an earlier one.
fn holds_round(bft_state: &TMState, height: BftHeight64, round: u32) -> bool {
    if height == bft_state.height {
        bft_state.rounds_data.binary_search_by_key(&(height, round), |rd| (rd.height, rd.round)).is_ok()
    } else {
        height < bft_state.height && decided_round(bft_state, height).is_some_and(|rd| rd.round == round)
    }
}

struct GossipRound {
    round_i: usize,
    round: u32,
    have: Vec<u8>,
    have_hash: u64,
    value_precommits: bool,
}

/// The rounds of a node's height as its HAVEs describe them, built once per tick for all peers.
struct GossipRounds {
    height: BftHeight64,
    round: u32,
    vote_bits_n: usize,
    rounds: Vec<GossipRound>,
}

static ROSTER_PAST_VOTE_BITS_PRINTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn gossip_rounds_of(bft_state: &TMState) -> GossipRounds {
    let start = bft_state.rounds_data.partition_point(|rd| rd.height < bft_state.height);
    let end   = bft_state.rounds_data.partition_point(|rd| rd.height <= bft_state.height);
    let rds   = &bft_state.rounds_data[start..end];
    if rds.iter().any(|rd| active_roster_len(&rd.roster, rd.active_roster_max_n) > VOTE_BITS_MAX) &&
       !ROSTER_PAST_VOTE_BITS_PRINTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        tracing::error!(name: "bft.roster_capacity_exceeded", max_finalizers = VOTE_BITS_MAX, "Active roster exceeds gossip capacity");
    }
    let vote_bits_n = rds.iter().map(round_voters_n).max().unwrap_or(0);
    let mut buf = [0u8; HAVE_ROUND_MAX_SIZE];
    let rounds = rds.iter().enumerate().map(|(k, rd)| {
        let have = HaveRound::of(rd);
        let n = have.write_to(vote_bits_n, &mut buf);
        let mut hasher = DefaultHasher::new();
        buf[..n].hash(&mut hasher);
        GossipRound {
            round_i: start + k,
            round: rd.round,
            have: buf[..n].to_vec(),
            have_hash: hasher.finish(),
            value_precommits: have.values.iter().any(|(_, bits)| bits[1] != VoteBits::default()),
        }
    }).collect();
    GossipRounds { height: bft_state.height, round: bft_state.round, vote_bits_n, rounds }
}

fn put_have_round(gr: &GossipRound, buf: &mut [u8], o: &mut usize, have_sent: &mut Vec<(u32, u64)>) -> bool {
    if *o + gr.have.len() > PROPOSAL_PACKET_SIZE { return false; }
    buf[*o..*o + gr.have.len()].copy_from_slice(&gr.have);
    *o += gr.have.len();
    match have_sent.binary_search_by_key(&gr.round, |e| e.0) {
        Ok(i)  => have_sent[i].1 = gr.have_hash,
        Err(i) => have_sent.insert(i, (gr.round, gr.have_hash)),
    }
    true
}

/// The HAVE for `peer` this tick, if it is owed one: rounds whose holdings changed since the
/// peer was last told, ours and the peer's current rounds first, then on every refresh as many
/// of the rest as fit, taken in turn. A HAVE that lists no rounds says this node holds none.
fn write_have_for_peer(rounds: &GossipRounds, peer: &mut Peer, tick: u64, buf: &mut [u8]) -> Option<usize> {
    let fresh = peer.have_sent_tick.is_none() || peer.have_sent_height != rounds.height;
    if peer.have_sent_height != rounds.height {
        peer.have_sent.clear();
        peer.have_sent_height = rounds.height;
    }
    let dirty: Vec<bool> = rounds.rounds.iter().map(|gr| {
        peer.have_sent.binary_search_by_key(&gr.round, |e| e.0).ok().map(|i| peer.have_sent[i].1) != Some(gr.have_hash)
    }).collect();
    let rotate = peer.have_rotate_tick.is_none_or(|t| tick >= t + HAVE_REFRESH_TICKS);
    if !fresh && !rotate && !dirty.contains(&true) { return None; }

    let header = PacketHeader::new::<PACKET_TYPE_HAVE>();
    trace_packet_tag_send(header);
    let mut o = header.write_to(buf);
    let fixed_o = o;
    o += HAVE_FIXED_SIZE;
    let mut written = vec![false; rounds.rounds.len()];

    let peer_round = peer.have_height_round.filter(|&(height, _)| height == rounds.height).map(|(_, round)| round);
    let mut order: Vec<usize> = (0..rounds.rounds.len()).collect();
    order.sort_by_key(|&i| {
        let round = rounds.rounds[i].round;
        (round != rounds.round, Some(round) != peer_round, std::cmp::Reverse(round))
    });
    for &i in &order {
        if !dirty[i] { continue; }
        if !put_have_round(&rounds.rounds[i], buf, &mut o, &mut peer.have_sent) { break; }
        written[i] = true;
    }
    if rotate {
        let n = rounds.rounds.len();
        if n > 0 {
            let start = rounds.rounds.partition_point(|gr| gr.round < peer.have_cursor) % n;
            for k in 0..n {
                let i = (start + k) % n;
                if written[i] { continue; }
                if !put_have_round(&rounds.rounds[i], buf, &mut o, &mut peer.have_sent) {
                    peer.have_cursor = rounds.rounds[i].round;
                    break;
                }
                written[i] = true;
            }
        }
        peer.have_rotate_tick = Some(tick);
    }

    let rounds_n = written.iter().filter(|&&w| w).count();
    write_have_fixed(next_have_seq(), rounds.height, rounds.round, rounds.vote_bits_n, rounds_n, &mut buf[fixed_o..]);
    peer.have_sent_tick = Some(tick);
    Some(o)
}

fn take_have(bft_state: &mut TMState, peer: &mut Peer, have: PacketHave) {
    if have.seq <= peer.have_seq { return; }
    bft_state.fetch_decided_round(have.height);
    peer.have_seq = have.seq;
    peer.have_height_round = Some((have.height, have.round));
    peer.latest_status = Some(PacketStatus { height: have.height, round: have.round });
    peer.latest_status_request_height = Some(have.height);
    set_peer_view_height(peer, have.height);
    if have.rounds.is_empty() {
        for view in &mut peer.view { view.have = HaveRound::empty(view.have.round); }
    }
    for round_have in have.rounds {
        let round = round_have.round;
        if holds_round(bft_state, have.height, round) {
            peer_round_view(&mut peer.view, round).have = round_have;
        }
    }
}

/// Records that the peer holds something it just sent, so it is not sent straight back.
fn note_peer_holds(bft_state: &TMState, peer: &mut Peer, tick: u64, height: BftHeight64, round: u32, note: impl FnOnce(&RoundData, &mut HaveRound)) {
    if height != bft_state.height || peer.view_height != height { return; }
    let Ok(round_i) = bft_state.rounds_data.binary_search_by_key(&(height, round), |rd| (rd.height, rd.round)) else { return; };
    let view = peer_round_view(&mut peer.view, round);
    note(&bft_state.rounds_data[round_i], &mut view.sent);
    view.sent_tick.get_or_insert(tick);
}

#[derive(Debug, Default, Clone, Copy)]
struct GossipSent {
    have_bytes: usize,
    data_bytes: usize,
    chunks: usize,
    votes: [usize; 2],
}

struct GossipWriter<'a> {
    bft_state: &'a TMState,
    tick:      u64,
    budget:    usize,
    out:       &'a mut Vec<Vec<u8>>,
    sent:      GossipSent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GossipKind { Prevotes, Precommits, Chunks }

fn send_votes(w: &mut GossipWriter, rd: &RoundData, view: &mut PeerRoundView, is_precommit: usize, value_id: ValueId, no: &[PubKeySig], yes: &[PubKeySig]) -> bool {
    let votes_n = no.len() + yes.len();
    let size = PACKET_HEADER_SIZE + PACKET_STATUS_SIZE + PACKET_VOTES_FIXED_SIZE + votes_n * PACKET_VOTE_SIZE;
    if size > w.budget { return false; }
    let mut packet = PacketVotes {
        no_votes_n: no.len() as u8, yes_votes_n: yes.len() as u8,
        round: rd.round, height: rd.height, value_id,
        votes: [PubKeySig::NIL; 18],
    };
    packet.votes[..no.len()].copy_from_slice(no);
    packet.votes[no.len()..votes_n].copy_from_slice(yes);
    let mut buf = [0u8; PROPOSAL_PACKET_SIZE];
    let mut o = write_gossip_header(PACKET_TYPE_PREVOTE_SIGNATURES + is_precommit as u8, w.bft_state, &mut buf);
    o += packet.write_to(&mut buf[o..]);
    debug_assert_eq!(o, size);
    tracing::debug!(name: "bft.gossip_send", height = rd.height.0, round = rd.round, phase = ["prevote", "precommit"][is_precommit], nil_votes = no.len(), value_votes = yes.len(), value = %value_id);
    w.out.push(buf[..o].to_vec());
    w.budget                     -= size;
    w.sent.data_bytes            += size;
    w.sent.votes[is_precommit]   += votes_n;
    for vote in no  { view.sent.set_vote(is_precommit, ValueId::NIL, vote.roster_i as usize); }
    for vote in yes { view.sent.set_vote(is_precommit, value_id,     vote.roster_i as usize); }
    view.sent_tick.get_or_insert(w.tick);
    true
}

/// Sends every vote of the step that the peer is not known to hold: nil and value votes, and
/// both values of a finalizer that signed two. False when the budget ran out first.
fn gossip_votes(w: &mut GossipWriter, rd: &RoundData, view: &mut PeerRoundView, is_precommit: usize) -> bool {
    let mut nils: Vec<PubKeySig> = Vec::new();
    let mut values: Vec<(ValueId, Vec<PubKeySig>)> = Vec::new();
    for roster_i in 0..round_voters_n(rd) {
        let nil_sig = rd.msg_nil_sigs.get(roster_i).map_or(TMSig::NIL, |sigs| sigs[is_precommit]);
        if nil_sig != TMSig::NIL && !view.knows_vote(is_precommit, ValueId::NIL, roster_i) {
            nils.push(PubKeySig { roster_i: roster_i as u16, sig: nil_sig });
        }
        for (value_id, sig) in [rd.msg_val_sigs[roster_i][is_precommit], rd.other_vote(roster_i, is_precommit)] {
            if sig == TMSig::NIL || value_id == ValueId::NIL || view.knows_vote(is_precommit, value_id, roster_i) { continue; }
            let vote = PubKeySig { roster_i: roster_i as u16, sig };
            match values.iter_mut().find(|value| value.0 == value_id) {
                Some(value) => value.1.push(vote),
                None        => values.push((value_id, vec![vote])),
            }
        }
    }
    values.sort_by_key(|value| (value.0 != rd.proposal_id, value.0));

    let mut nils = &nils[..];
    for (value_id, yes) in &values {
        for yes in yes.chunks(VOTES_PER_PACKET) {
            let top_up = (VOTES_PER_PACKET - yes.len()).min(nils.len());
            if !send_votes(w, rd, view, is_precommit, *value_id, &nils[..top_up], yes) { return false; }
            nils = &nils[top_up..];
        }
    }
    for no in nils.chunks(VOTES_PER_PACKET) {
        if !send_votes(w, rd, view, is_precommit, ValueId::NIL, no, &[]) { return false; }
    }
    true
}

/// Sends every chunk of the round's proposal that the peer is not known to hold, if it would
/// take them. False when the budget ran out first.
fn gossip_chunks(w: &mut GossipWriter, rd: &RoundData, view: &mut PeerRoundView) -> bool {
    if rd.proposal_sigs_n == 0 || !view.have.takes_chunks_of(rd.proposal_id) { return true; }
    let proposer_pub_key = TMState::proposer_from_height_round(&w.bft_state.hash_keys, &rd.roster, rd.active_roster_max_n, rd.height, rd.round).1;
    for chunk_i in 0..rd.proposal_sigs.len() {
        if rd.proposal_sigs[chunk_i] == TMSig::NIL || view.knows_chunk(rd.proposal_id, chunk_i) { continue; }
        let (_, chunk_size) = rd.proposal.chunk_o_size(chunk_i);
        let size = PROPOSAL_PACKET_EXTRA + chunk_size;
        if size > w.budget { return false; }
        let mut buf = [0u8; PROPOSAL_PACKET_SIZE];
        let mut o = write_gossip_header(PACKET_TYPE_PROPOSAL_CHUNK, w.bft_state, &mut buf);
        let Some(n) = write_signed_proposal_chunk(rd, chunk_i, proposer_pub_key, &mut buf[o..]) else { continue; };
        o += n;
        debug_assert_eq!(o, size);
        tracing::debug!(name: "bft.gossip_send", height = rd.height.0, round = rd.round, chunk = chunk_i);
        w.out.push(buf[..o].to_vec());
        w.budget          -= size;
        w.sent.data_bytes += size;
        w.sent.chunks     += 1;
        view.sent.set_chunk(rd.proposal_id, rd.proposal_sigs.len(), chunk_i);
        view.sent_tick.get_or_insert(w.tick);
    }
    true
}

fn gossip_round(w: &mut GossipWriter, rd: &RoundData, peer: &mut Peer, kind: GossipKind) -> bool {
    let view = peer_round_view(&mut peer.view, rd.round);
    match kind {
        GossipKind::Prevotes   => gossip_votes(w, rd, view, 0),
        GossipKind::Precommits => gossip_votes(w, rd, view, 1),
        GossipKind::Chunks     => gossip_chunks(w, rd, view),
    }
}

/// One tick of gossip to one peer: its HAVE if it is owed one, then what it lacks, within the
/// budget less `backlog`, the bytes already queued to it. A peer behind gets the proposal and
/// precommits that decided its height, which are all it needs from that height; a peer ahead
/// gets only HAVEs, from which it catches this node up.
fn gossip_to_peer(bft_state: &mut TMState, roster: &[SortedRosterMember], rounds: &GossipRounds, peer: &mut Peer, peer_bft_key: PubKeyID,
                  tick: u64, backlog: u64, out: &mut Vec<Vec<u8>>) -> GossipSent {
    if let Some(height) = peer.have_height_round.map(|hr| hr.0).or_else(|| peer.latest_status.map(|status| status.height)) {
        bft_state.fetch_decided_round(height);
    }
    let mut buf = [0u8; PROPOSAL_PACKET_SIZE];
    let have_bytes = write_have_for_peer(rounds, peer, tick, &mut buf).unwrap_or(0);
    if have_bytes > 0 { out.push(buf[..have_bytes].to_vec()); }
    let mut w = GossipWriter { bft_state, tick, budget: 0, out, sent: GossipSent { have_bytes, ..Default::default() } };

    let first_tick = *peer.first_tick.get_or_insert(tick);
    let (peer_height, peer_round) = match (peer.have_height_round, peer.latest_status) {
        (Some(height_round), _) => height_round,
        (None, Some(status)) if tick >= first_tick + GOSSIP_FIRST_HAVE_WAIT_TICKS => (status.height, status.round),
        _ => return w.sent,
    };
    let backlog = usize::try_from(backlog).unwrap_or(usize::MAX);
    let allowance = GOSSIP_BYTES_PER_PEER_TICK.saturating_sub(backlog.saturating_add(have_bytes));
    set_peer_view_height(peer, peer_height);
    for view in &mut peer.view { view.expire(tick); }

    if peer_height < bft_state.height {
        let Some(rd) = decided_round(bft_state, peer_height) else { return w.sent; };
        w.budget = allowance;
        let view = peer_round_view(&mut peer.view, rd.round);
        let _ = gossip_votes(&mut w, rd, view, 1) && gossip_chunks(&mut w, rd, view);
        return w.sent;
    }
    if peer_height > bft_state.height { return w.sent; }
    if roster_i_from_pub_key(&roster[..active_roster_len(roster, bft_state.active_roster_max_n)], peer_bft_key).is_none() { return w.sent; }

    let rds = &bft_state.rounds_data;
    let find = |round: u32| rounds.rounds.binary_search_by_key(&round, |gr| gr.round).ok().map(|i| rounds.rounds[i].round_i);
    let focus = [find(bft_state.round), if peer_round != bft_state.round { find(peer_round) } else { None }];
    let mut plan: Vec<(usize, GossipKind)> = Vec::new();
    for gr in rounds.rounds.iter().rev().filter(|gr| gr.value_precommits) {
        plan.push((gr.round_i, GossipKind::Precommits));
    }
    for &round_i in focus.iter().flatten() {
        plan.push((round_i, GossipKind::Precommits));
        plan.push((round_i, GossipKind::Prevotes));
    }
    // Line 28 needs the prevotes of the round a re-proposal cites.
    for &round_i in focus.iter().flatten() {
        if let Some(vr_i) = u32::try_from(rds[round_i].proposal_valid_round).ok().and_then(|vr| find(vr)) {
            plan.push((vr_i, GossipKind::Prevotes));
        }
    }
    for &round_i in focus.iter().flatten() {
        plan.push((round_i, GossipKind::Chunks));
    }
    for gr in rounds.rounds.iter().rev().filter(|gr| gr.value_precommits) {
        plan.push((gr.round_i, GossipKind::Chunks));
    }

    let priority = allowance - allowance / GOSSIP_REPAIR_SHARE_DIV;
    w.budget = priority;
    for &(round_i, kind) in &plan {
        if !gossip_round(&mut w, &rds[round_i], peer, kind) { break; }
    }
    w.budget += allowance - priority;
    let n = rounds.rounds.len();
    let start = rounds.rounds.partition_point(|gr| gr.round < peer.repair_cursor);
    for k in 0..n {
        let gr = &rounds.rounds[(start + k) % n];
        let rd = &rds[gr.round_i];
        if ![GossipKind::Precommits, GossipKind::Prevotes, GossipKind::Chunks].into_iter().all(|kind| gossip_round(&mut w, rd, peer, kind)) {
            peer.repair_cursor = gr.round;
            break;
        }
    }
    w.sent
}

/// Takes in a proposal chunk, vote or HAVE packet from `peer`, `body` being what follows its
/// header and status. False for any other packet type.
fn take_consensus_packet(bft_state: &mut TMState, roster: &[SortedRosterMember], peer: &mut Peer, tick: u64, packet_type: u8, body: &[u8]) -> bool {
    const_assert!(PACKET_TYPE_PREVOTE_SIGNATURES + 1 == PACKET_TYPE_PRECOMMIT_SIGNATURES);
    let my_port = bft_state.my_port;
    match packet_type {
        PACKET_TYPE_PROPOSAL_CHUNK => {
            let Some(hdr) = PacketProposalChunkHeader::read_from(&mut &body[..]) else {
                tracing::debug!(name: "bft.invalid_packet", port = my_port, kind = "proposal_header");
                return true;
            };
            let proposal_size = hdr.proposal_size as usize;
            let chunk_i       = hdr.chunk_i       as usize;
            // Nothing is verified yet: these two fields are whatever the peer wrote.
            let chunks_n = proposal_size.div_ceil(PROPOSAL_CHUNK_DATA_SIZE);
            if proposal_size > PROPOSAL_MAX_SIZE || chunk_i >= chunks_n {
                tracing::debug!(name: "bft.invalid_packet", port = my_port, kind = "proposal_chunk", chunk = chunk_i, proposal_bytes = proposal_size);
                return true;
            }
            let chunk_size = usize::min(PROPOSAL_CHUNK_DATA_SIZE, proposal_size - chunk_i * PROPOSAL_CHUNK_DATA_SIZE);
            let sig_o = PacketProposalChunkHeader::SERIALIZED_SIZE + chunk_size;
            if body.len() != sig_o + 64 {
                tracing::debug!(name: "bft.invalid_packet", port = my_port, kind = "proposal_chunk", size_bytes = body.len());
                return true;
            }
            if let (Some(roster_i), _) = TMState::proposer_from_height_round(&bft_state.hash_keys, roster, bft_state.active_roster_max_n, hdr.height, hdr.round) {
                bft_state.check_and_incorporate_msg(hdr.height, hdr.round, chunk_i, hdr.proposal_id, hdr.valid_round,
                    roster, roster_i, packet_type, &body[..sig_o], TMSig(body[sig_o..sig_o + 64].try_into().unwrap()));
                note_peer_holds(bft_state, peer, tick, hdr.height, hdr.round, |rd, sent| {
                    if rd.proposal_id == hdr.proposal_id && rd.proposal_sigs.len() == chunks_n { sent.set_chunk(hdr.proposal_id, chunks_n, chunk_i); }
                });
            }
            true
        }

        PACKET_TYPE_PREVOTE_SIGNATURES | PACKET_TYPE_PRECOMMIT_SIGNATURES => {
            let Some(packet) = PacketVotes::read_from(&mut &body[..]) else {
                tracing::debug!(name: "bft.invalid_packet", port = my_port, kind = packet_name_from_tag(packet_type));
                return true;
            };
            let is_precommit = packet_type - PACKET_TYPE_PREVOTE_SIGNATURES;
            let value_ids    = [ValueId::NIL, packet.value_id];
            let votes_n      = (packet.no_votes_n + packet.yes_votes_n) as usize;
            for vote_i in 0..votes_n {
                let vote = packet.votes[vote_i];
                let Some(roster_member) = roster.get(vote.roster_i as usize) else { continue; };
                let sign_datas = make_vote_sign_datas(roster_member.pub_key, is_precommit != 0, packet.height, packet.round, packet.value_id);
                let no_yes_i   = (vote_i >= packet.no_votes_n as usize) as usize;
                bft_state.check_and_incorporate_msg(packet.height, packet.round, 0, value_ids[no_yes_i], -2,
                    roster, vote.roster_i as usize, packet_type, &sign_datas[no_yes_i], vote.sig);
            }
            note_peer_holds(bft_state, peer, tick, packet.height, packet.round, |_, sent| {
                for vote_i in 0..votes_n {
                    let no_yes_i = (vote_i >= packet.no_votes_n as usize) as usize;
                    sent.set_vote(is_precommit as usize, value_ids[no_yes_i], packet.votes[vote_i].roster_i as usize);
                }
            });
            true
        }

        PACKET_TYPE_HAVE => {
            match PacketHave::read_from(&mut &body[..]) {
                Some(have) => take_have(bft_state, peer, have),
                None       => tracing::debug!(name: "bft.invalid_packet", port = my_port, kind = "have"),
            }
            true
        }

        _ => false,
    }
}

pub async fn entry_point(my_root_private_key: SigningKey,
                         // The node's transport, shared with its base protocol; `None` makes one
                         // of tenderlink's own (standalone runs and tests). When shared,
                         // `my_stp_keypair` and `my_endpoint` must be the node's.
                         shared_transport: Option<transport::SharedTransport>,
                         my_stp_keypair: Option<IdentityKeyPair>,
                         my_endpoint: Option<STPAddress>,
                         roster: Vec<SortedRosterMember>,
                         // The network's roster cap: only the first this-many members vote.
                         active_roster_max_n: usize,
                         max_bft_addresses: usize,
                         finalizer_peer_addresses: Vec<FinalizerPeerAddress>,
                         maybe_seed: Option<u128>,
                         propose_closure: ClosureToProposeNewBlock,
                         validate_closure: ClosureToValidateProposedBlock,
                         check_vote_closure: ClosureToCheckVote,
                         push_block_closure: ClosureToPushDecidedBlock,
                         peer_cmd_closure: ClosureToUpdatePeers,
                         bft_access_closure: ClosureToAccessBft,
                         fetch_decided_round_closure: ClosureToFetchDecidedRound,
                         write_wal_closure: ClosureToWriteWal,
                         read_tip_closure: ClosureToReadDecidedTip,
                         ingest_startup_data: Vec<RoundData>,
                         // The WAL records `write_wal_closure` stored, each with the height it was
                         // stored at: every one held. Those from the startup height up are resumed;
                         // the highest of all of them, older ones included, sets `signed_up_to`.
                         wal_records: Vec<(BftHeight64, Vec<u8>)>,
                         // Vote-namespacing domain separator for the startup height
                         // (one after the last ingested round, or 0 when none); `[0; 32]` when no slashforks are in effect.
                         initial_vote_namespace: VoteNamespace,
                         // Whether the startup height decides by the strict quorum.
                         initial_strict_quorum: bool,
                         // Up to this height, sign nothing where no WAL record is held: the last
                         // TFC of a chain prefix being imported (`TMState::signing_floor`).
                         signing_floor: Option<BftHeight64>,
                        ) -> std::io::Result<()> {
    hook_fail_on_panic();

    let mut roster = roster.clone();

    let mut base_rng = {
        let seed : u128 = maybe_seed.unwrap_or_else(|| {
            let mut seed_rng = rand::rng();
            ((seed_rng.next_u64() as u128) << 64) | seed_rng.next_u64() as u128
        });
        SimRng::new(seed, 0)
    };

    let my_root_public_bft_key = VerificationKeyBytes::from(&my_root_private_key);
    tracing::info!(name: "bft.identity", public_key = %PubKeyID(<[u8; 32]>::from(my_root_public_bft_key)));

    let my_stp_keypair = my_stp_keypair.unwrap_or(new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap());

    use crate::stp::*;
    use crate::native_sockets::*;
    use crate::transport::{service_connections, Consumer, NetworkThreadPush, SharedTransport};

    let my_port = my_endpoint.map(|e| e.port).unwrap_or(23485); // @Dev: .unwrap_or(0); // @Todo! Get local port after sock creation! @@@
    let shared_transport = shared_transport.unwrap_or_else(|| {
        // small min keeps the send buffer rate-adaptive (clamp(1s * rate, 512KiB, 256MiB)) instead of a flat 256MiB/conn
        SharedTransport::new(vec![my_stp_keypair.clone()], my_port, None, (1_000_000, 512 * 1024, 256 * 1024 * 1024))
    });
    // BFT packets that arrive between passes start the next pass (WOKEN_PASS_MIN apart), rather
    // than waiting out the pass's idle sleep.
    let mut network_thread_handle = shared_transport.attach_with_waker(Consumer::Bft, std::sync::Arc::new(wake_engine));
    let mut current_connections = Vec::<(STPAddress, [u8; 64])>::new();
    let mut initiate_connections = Vec::<STPAddress>::new();
    let mut messages_to_send = Vec::new();

    let mut peers = HashMap::<ConnectionKey, Peer>::new();
    let mut synthetic_bft_peers: Vec<SyntheticBftPeerLink> = Vec::new();
    let mut roster_keys: HashSet<_> = roster.iter().map(|m| m.pub_key).collect();
    let mut bft_address_map = BftAddressMap::with_limit(max_bft_addresses);

    for FinalizerPeerAddress { bft_pk, address } in &finalizer_peer_addresses {
        bft_address_map.insert(&roster_keys, bft_pk, address, None);

        if address.magic1 != CRYPTO_MAGIC {
            // @Dev
            panic!("The magic in the config toml - {} ({}) is different from the crypto magic - {} ({})! Modify one or the other!",
                    stp::b64(&address.magic1.to_le_bytes()[..6]),
                    stp::crypto_string_from_connect_magic1(address.magic1).unwrap_or("<invalid>"),
                    stp::b64(&CRYPTO_MAGIC  .to_le_bytes()[..6]),
                    stp::crypto_string_from_connect_magic1(CRYPTO_MAGIC).unwrap(),
                    );
        }
    }

    tracing::debug!(name: "bft.listening", port = my_port, peer_count = bft_address_map.by_key.len());

    // TODO: only convert private to public in 1 location
    let mut bft_state = TMState::init(
        my_root_private_key,
        PubKeyID(my_root_public_bft_key.into()),
        my_port,
        active_roster_max_n,
        propose_closure,
        validate_closure,
        push_block_closure,
        peer_cmd_closure,
        bft_access_closure,
        fetch_decided_round_closure,
        write_wal_closure,
    ); // TODO: double-check this is the right key
    bft_state.read_tip_closure = read_tip_closure;
    bft_state.check_vote_closure = check_vote_closure;

    bft_state.vote_namespace = initial_vote_namespace;
    bft_state.strict_quorum = initial_strict_quorum;
    bft_state.signing_floor = signing_floor;
    bft_state.start(&roster, ingest_startup_data, &wal_records, zebra_debug_time::instant_now()).await;

    const ONE_SECOND: tokio::time::Duration = tokio::time::Duration::from_secs(1);
    let mut net_stats_window_start = tokio::time::Instant::now();
    let mut net_stats = NetworkStats::default();

    let mut next_peer_gossip  = zebra_debug_time::instant_now();
    let mut next_peer_connect = std::time::Instant::now();
    let mut decide_wait_roster_printed: (BftHeight64, u32) = (BftHeight64(u64::MAX), 0);

    let tick_duration        = zebra_debug_time::real_duration(TICK_DURATION);
    let peer_gossip_duration = zebra_debug_time::real_duration(PEER_GOSSIP_DURATION);

    let mut send_buf1 = [0u8; 2048];
    let mut next_tick_time = zebra_debug_time::instant_now();
    let mut gossip_tick: u64 = 0;
    loop {
        let pass_start = std::time::Instant::now();


        {
            let mut peers = peers.iter().map(|(ck, p)| {
                let mut bft_key = PubKeyID::NIL;
                for (c, _) in &current_connections {
                    if c.connection_key() == *ck {
                        bft_key = bft_address_map.key_of(p, c);
                        break;
                    }
                }
                p.info(true, bft_key)
            }).collect::<Vec<PeerInfo>>();
            bft_state.update_peers_cmd_closure.0(peers).await;
        }

        fn read_header_and_maybe_status(msg: &[u8]) -> Option<(PacketHeader, Option<PacketStatus>, usize)> {
            let buf = &mut &msg[..];
            let header = PacketHeader::read_from(buf)?;

            trace_packet_tag_recv(header);

            let mut status = None;
            if header.has_status() {
                status = Some(PacketStatus::read_from(buf)?);
            }
            let bytes_read = msg.len() - buf.len();
            Some((header, status, bytes_read))
        }

        fn write_header_and_status(header_: PacketHeader, bft_state: &TMState, send_buf1: &mut [u8]) -> usize {
            let mut header = header_;
            header.tag |= PACKET_TAG_STATUS_FLAG;
            let mut o = header.write_to(send_buf1);
            o += PacketStatus { height: bft_state.height, round: bft_state.round }.write_to(&mut send_buf1[o..]);
            o
        }
        fn send_stp_msg(messages_to_send: &mut Vec<(ConnectionKey, Vec<u8>)>,
                        connection_key: &ConnectionKey,
                        msg: &[u8],
                        stats: &mut NetworkStats) {
            stats.packets_sent += 1;
            stats.bytes_sent += msg.len();
            messages_to_send.push((*connection_key, Vec::from(msg)));
        }

        if net_stats_window_start.elapsed() >= 10*ONE_SECOND {
            // Messages retired per second of time spent in the receive loop, not per wall second.
            // During a flood this is the service rate the receive queue has to beat the arrival rate with.
            if net_stats.messages_processed >= 10_000 {
                let secs = net_stats.process_time.as_secs_f64();
                tracing::debug!(name: "bft.receive_loop", port = my_port, messages = net_stats.messages_processed, busy_secs = secs, messages_per_busy_sec = net_stats.messages_processed as f64 / secs.max(1e-9));
            }
            net_stats = NetworkStats::default();
            net_stats_window_start = tokio::time::Instant::now();
        }


        let was_now = zebra_debug_time::instant_now();
        // At or past, not only past: on a supplied clock the first pass reads exactly the instant
        // the loop started at, and a tick due then must not wait for the clock to move again.
        let ticked = was_now >= next_tick_time;
        if ticked {
            {
                // TICK CODE
                peers.retain(|connection_key, peer| {
                    if current_connections.iter().position(|(x, _)| x.connection_key() == *connection_key).is_none() {
                        tracing::debug!(name: "bft.peer_disconnected", port = my_port, peer_ip = %connection_key.ip, peer_port = connection_key.port);
                        false
                    } else {
                        true
                    }
                });

                // Try to reconnect to "seeders"
                for FinalizerPeerAddress { address, .. } in &finalizer_peer_addresses {
                    initiate_connections.push(address.clone());
                }

                bft_state.bft_access_closure.0(&bft_state, &bft_address_map).await;
                let previous_height = bft_state.height;
                bft_state.take_decided_tip(&mut roster).await;

                // BFT CONSENSUS
                // account for the state updates we've accumulated
                bft_state.bft_update(&mut roster).await;
                if previous_height != bft_state.height {
                    roster_keys = roster.iter().map(|m| m.pub_key).collect();
                }

                tracing::debug!(name: "bft.peer_status", peers = ?peers.iter().map(|(ck, p)| {
                    let mut bft_key = PubKeyID::NIL;
                    for (c, _) in &current_connections {
                        if c.connection_key() == *ck {
                            bft_key = bft_address_map.key_of(p, c);
                            break;
                        }
                    }
                    (bft_key, p.latest_status.clone())
                }).collect::<Vec<_>>());

                let gossip_rounds = gossip_rounds_of(&bft_state);
                let mut gossip_out: Vec<Vec<u8>> = Vec::new();
                for (connection_key, peer) in &mut peers {
                    let mut peer_bft_key = PubKeyID::NIL;
                    for (c, _) in &current_connections {
                        if c.connection_key() == *connection_key {
                            peer_bft_key = bft_address_map.key_of(peer, c);
                            break;
                        }
                    }
                    let backlog = network_thread_handle.send_backlog_bytes(*connection_key, transport::Channel::BftLive).unwrap_or(0);
                    let sent = gossip_to_peer(&mut bft_state, &roster, &gossip_rounds, peer, peer_bft_key, gossip_tick, backlog, &mut gossip_out);
                    if sent.data_bytes > 0 {
                        tracing::debug!(name: "bft.gossip_batch", peer = %peer_bft_key, chunks = sent.chunks, prevotes = sent.votes[0], precommits = sent.votes[1], payload_bytes = sent.data_bytes, have_bytes = sent.have_bytes, backlog_bytes = backlog);
                    }
                    for msg in gossip_out.drain(..) {
                        net_stats.packets_sent += 1;
                        net_stats.bytes_sent   += msg.len();
                        messages_to_send.push((*connection_key, msg));
                    }
                }
                gossip_tick += 1;

                // Prune attestations that expire in <60s
                let now: u64 = chrono::Utc::now().timestamp().try_into().expect("should fit in a u64");
                for map in bft_address_map.by_key.values_mut() {
                    map.retain(|stp_address, maybe_peer_attestation| {
                        let Some(peer_attestation) = maybe_peer_attestation else {
                            return true; // keep forever if None. // @Todo: @Incomplete?
                        };

                        judge_attestation_time(peer_attestation.issued, peer_attestation.expiry, now, 120) == AttestationTime::Live
                    });
                }
                bft_address_map.by_key.retain(|bft_pk, map| map.len() > 0);

                bft_address_map.last_packet_utcs.retain(|key, _| bft_address_map.by_key.contains_key(key));

                bft_address_map.by_addr.retain(|stp_address, bft_pk| {
                    let Some(map) = bft_address_map.by_key.get(bft_pk) else {
                        return false; // prune
                    };

                    if !map.contains_key(stp_address) {
                        return false; // prune
                    }

                    return true; // keep
                });

                if zebra_debug_time::instant_now() >= next_peer_gossip {
                    let mut peer_attestations: Vec<&PeerAttestation> = bft_address_map.by_key.values().flat_map(|a| a.values()).filter_map(|o| o.as_ref()).collect();
                    peer_attestations.shuffle(&mut rand::thread_rng());
                    peer_attestations.truncate(1191 / PEER_ATTESTATION_SERIALIZED_SIZE);
                    for (connection_key, peer) in &mut peers {
                        let mut o = 0;
                        let header = PacketHeader::new::<PACKET_TYPE_PEER_ATTESTATIONS>();
                        o += write_header_and_status(header, &bft_state, &mut send_buf1[o..]);

                        for peer_attestation in &peer_attestations {
                            let attestation_len = peer_attestation.write_to(&mut send_buf1[o..]);
                            assert!(attestation_len == PEER_ATTESTATION_SERIALIZED_SIZE);
                            o += attestation_len;
                        }

                        trace_packet_tag_send(header);
                        send_stp_msg(&mut messages_to_send, &connection_key, &send_buf1[..o], &mut net_stats);
                    }

                    next_peer_gossip = zebra_debug_time::instant_now() + peer_gossip_duration;
                }

                use rand::seq::IteratorRandom;
                if std::time::Instant::now() >= next_peer_connect {
                    let mut connection_attempts = 0;

                    let rng = &mut rand::thread_rng();

                    const MAX_PEERS_TO_CONNECT_PER_ATTEMPT: usize = 2;
                    const PEERS_TO_ASK_PUNCH:               usize = 2;

                    let mut all_addresses: Vec<(&PubKeyID, &HashMap<STPAddress, Option<PeerAttestation>>)> = bft_address_map.by_key.iter().collect(); all_addresses.shuffle(rng);
                    for (_, map) in &all_addresses {
                        // Grab a random address associated with this BFT key. @Todo: prioritize by trustworthiness and expiry time.
                        let Some((address, _)) = map.iter().choose(rng) else {
                            continue;
                        };
                        // Don't connect to myself.
                        if address.key == my_stp_keypair.public {
                            continue;
                        }
                        // Don't connect to anyone to whom I am already connected.
                        if current_connections.iter().any(|(addr, _)| address == addr) {
                            continue;
                        }

                        // Coordinate hole punch through connected peers
                        let mut o = 0;
                        let header = PacketHeader::new::<PACKET_TYPE_WANT_HOLE_PUNCH>();
                        o += write_header_and_status(header, &bft_state, &mut send_buf1[o..]);
                        o += address.connection_key().write_to(&mut send_buf1[o..]);

                        for (conn_address, _) in current_connections.iter().choose_multiple(rng, PEERS_TO_ASK_PUNCH) {


                            trace_packet_tag_send(header);
                            send_stp_msg(&mut messages_to_send, &conn_address.connection_key(), &send_buf1[..o], &mut net_stats);
                        }

                        // Initiate direct connection to start hole punch
                        initiate_connections.push(address.clone());
                    }

                    next_peer_connect = std::time::Instant::now() + PEER_CONNECT_DURATION;
                }

                if tracing::enabled!(tracing::Level::DEBUG) {
                    let elapsed = net_stats_window_start.elapsed();
                    let nonzero_elapsed_sec = elapsed.as_secs_f32().max(1.0);

                    let kbps = (std::cmp::max(1, net_stats.bytes_sent)   as f32) / 1000.0 / (nonzero_elapsed_sec);
                    let  pps = (std::cmp::max(1, net_stats.packets_sent) as f32)          / (nonzero_elapsed_sec);
                    let  bpp = (std::cmp::max(1, net_stats.bytes_sent)   as f32)          / (std::cmp::max(1, net_stats.packets_sent) as f32);

                    let kbps = kbps as u32;
                    let  pps =  pps as u32;
                    let  bpp =  bpp as u32;

                    if kbps != 0 {
                        tracing::debug!(name: "bft.network_rate", port = my_port, sent_kb_per_sec = kbps, packets_per_sec = pps, bytes_per_packet = bpp);
                    }
                }

                // Decide-watch: a round holding yes-precommit stake at the current height
                // normally decides within a tick, so at this sampling cadence the line only
                // ever appears when completion is wedged -- cert short of the threshold, or
                // validity unresolved. Shows the exact numbers needed to tell which. Silent
                // in healthy operation. Build the roster detail only for DEBUG subscribers.
                if tracing::enabled!(tracing::Level::DEBUG) {
                    let mut total_active_stake = 0;
                    for i in 0..active_roster_len(&roster, bft_state.active_roster_max_n) { total_active_stake += roster[i].stake; }
                    if total_active_stake > 0 {
                        let f = TMState::f_from_n(total_active_stake);
                        let big_threshold = decision_threshold(total_active_stake, bft_state.strict_quorum);
                        for rd in bft_state.rounds_data.iter().filter(|r| r.height == bft_state.height && r.counts.yes_precommits > 0) {
                            // Per-member vote fill, one char per active roster index:
                            // C yes-precommit (counts toward yc), o precommit for another value, n nil-precommit,
                            // p prevote only, . silent.
                            let n = active_roster_len(&rd.roster, rd.active_roster_max_n).min(rd.msg_val_sigs.len());
                            let fill: String = (0..n).map(|i| {
                                if      rd.msg_val_sigs[i][1].1 != TMSig::NIL {
                                    if rd.proposal_id == ValueId::NIL || rd.msg_val_sigs[i][1].0 == rd.proposal_id { 'C' } else { 'o' }
                                }
                                else if rd.msg_nil_sigs[i][1]   != TMSig::NIL { 'n' }
                                else if rd.msg_val_sigs[i][0].1 != TMSig::NIL ||
                                        rd.msg_nil_sigs[i][0]   != TMSig::NIL { 'p' }
                                else                                          { '.' }
                            }).collect();
                            tracing::debug!(name: "bft.decision_pending",
                                height = rd.height.0, round = rd.round,
                                precommit_stake = rd.counts.yes_precommits, required_stake = big_threshold,
                                prevote_stake = rd.counts.yes_prevotes, total_stake = total_active_stake,
                                tolerated_faulty_stake = f, received_chunks = rd.proposal_sigs_n,
                                total_chunks = rd.proposal_sigs.len(), votes = %fill, validity = ?rd.proposal_checked_validity);
                            // Index -> (key, stake) legend for the fill string, once per wedged round.
                            if decide_wait_roster_printed != (rd.height, rd.round) {
                                decide_wait_roster_printed = (rd.height, rd.round);
                                let members: Vec<String> = rd.roster[..n].iter().enumerate()
                                    .map(|(i, m)| format!("{}:{:?}={}", i, m.pub_key, m.stake)).collect();
                                tracing::debug!(name: "bft.decision_roster", height = rd.height.0, round = rd.round, roster = %members.join(", "));
                            }
                        }
                    }
                }
            }

            let now_now = zebra_debug_time::instant_now();
            if now_now - next_tick_time > tick_duration {
                next_tick_time = now_now + tick_duration;
            } else {
                next_tick_time += tick_duration;
            }
        }

        // Synthetic peers sit on this side of the transport: their packets bypass it both ways,
        // and the transport is never asked to keep a connection to them.
        synthetic_bft_peers.extend(SYNTHETIC_BFT_PEERS_TO_ATTACH.lock().unwrap().drain(..));
        messages_to_send.retain(|(key, packet)| {
            let Some(synthetic) = synthetic_bft_peers.iter().find(|p| p.address.connection_key() == *key) else { return true; };
            let _ = synthetic.outbound.send(packet.clone());
            false
        });
        let wanted_connections = current_connections.iter().filter(|(address, _)| !synthetic_bft_peers.iter().any(|p| p.address == *address)).cloned().collect();
        // `None` (the transport stopped, or this handle was replaced): keep our connection list,
        // as the transport asks. An empty one would be read, on a later answer, as killing them all.
        let resp = service_connections(&mut network_thread_handle, NetworkThreadPush { initiate_connections, wanted_connections, send_unreliable: messages_to_send, ..Default::default() })
            .unwrap_or_else(|| transport::NetworkThreadPull { current_connections: current_connections.clone(), ..Default::default() });
        current_connections = resp.current_connections;
        initiate_connections = Vec::new();
        let mut messages_received = resp.received_unreliable_messages;
        messages_to_send = Vec::new();
        for synthetic in synthetic_bft_peers.iter().filter(|p| p.alive.load(std::sync::atomic::Ordering::Relaxed)) {
            let key = synthetic.address.connection_key();
            current_connections.push((synthetic.address.clone(), synthetic.handshake_hash));
            messages_received.extend(synthetic.inbound.try_iter().map(|packet| (key, packet)));
        }
        if ticked {
            publish_engine_view(&bft_state, &roster);
            TICKS_DONE.fetch_add(1, std::sync::atomic::Ordering::Release);
        }
        LOOP_PASSES.fetch_add(1, std::sync::atomic::Ordering::Release);

        // Ensure a Peer entry exists for every active connection's session
        for &(ref stp_address, handshake_hash) in &current_connections {
            let key = stp_address.connection_key();
            let new_session = peer_for_new_session(&mut peers, stp_address, handshake_hash).map(|(_, replaced)| replaced);
            let peer = peers.get_mut(&key).expect("peer_for_new_session leaves a Peer for the session");
            let now = std::time::Instant::now();
            match new_session {
                Some(true)  => tracing::info!(name: "bft.peer_reconnected", port = my_port, peer_ip = %key.ip, peer_port = key.port),
                Some(false) => {}
                // A live session: its attestations are only renewed by another ID_HELLO.
                None => if !peer.next_id_hello.is_some_and(|due| now >= due) { continue; },
            }
            peer.next_id_hello = Some(now + std::time::Duration::from_secs(ID_HELLO_REFRESH_SECS + rand::rng().next_u64() % ID_HELLO_REFRESH_SECS));

            let verification = { // almost @Duplicate
                let pk_bytes = my_root_public_bft_key.as_ref();
                assert!(pk_bytes.len() == 32);
                let pk = PubKeyID(pk_bytes.try_into().expect("already asserted length of 32"));
                let sig = {
                    // @Duplicate
                    let hash_key_for_stp_handshake_hash = HashKey(blake3::Hasher::new_derive_key("Tenderlink ID Hello STP Handshake Hash").finalize().into());
                    assert!(peer.stp_handshake_hash.len() == 64);
                    let keyed_hash_of_stp_handshake_hash = hash_key_for_stp_handshake_hash.hash(&peer.stp_handshake_hash[..]);

                    TMSig(my_root_private_key.sign(&keyed_hash_of_stp_handshake_hash[..]).to_bytes())
                };

                PacketIdVerification { pk, sig }
            };

            let mut o = 0;

            // send hello to start verifying identity
            let header = PacketHeader::new::<PACKET_TYPE_ID_HELLO>();
            o += write_header_and_status(header, &bft_state, &mut send_buf1[o..]);
            o += verification.write_to(&mut send_buf1[o..]);

            trace_packet_tag_send(header);
            send_stp_msg(&mut messages_to_send, &key, &send_buf1[..o], &mut net_stats);
        }

        // Remove peer entries for dropped connections
        peers.retain(|key, _| current_connections.iter().position(|(x, _)| x.connection_key() == *key).is_some());

        let mut connection_keys_to_disconnect = Vec::new();

        // READ
        let read_start = std::time::Instant::now();
        net_stats.messages_processed += messages_received.len();
        'process_packets: while let Some((key, packet)) = messages_received.pop_front() {
            let (connection_key, mut peer, msg) = {
                let Some(peer) = peers.get_mut(&key)
                else {
                    continue;
                };
                (key, peer, packet)
            };

            let msg: &[u8] = &msg[..];
            if msg.len() == 0 {
                continue;
            }
            let Some((header, status, read_o)) = read_header_and_maybe_status(&msg[..])
            else {
                continue;
            };
            let packet_type = header.type_();


            if let Some(status) = status {
                peer.latest_status_request_height = Some(status.height);
                peer.latest_status = Some(status);
            }

            if take_consensus_packet(&mut bft_state, &roster, peer, gossip_tick, packet_type, &msg[read_o..]) {}

            else if packet_type == PACKET_TYPE_PEER_ATTESTATIONS {
                let chunks = msg[read_o..].chunks(PEER_ATTESTATION_SERIALIZED_SIZE);
                for chunk in chunks {
                    let Some(peer_attestation) = PeerAttestation::read_from(&mut &chunk[..]) else {
                        tracing::warn!(name: "bft.attestation_invalid", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Peer sent invalid peer attestation: Failed to read peer attestation");
                        connection_keys_to_disconnect.push(connection_key);
                        continue 'process_packets;
                    };

                    // @Todo: prune attestees to only BFT PKs on a current or imminently upcoming roster
                    // @Todo: prune attesters to only BFT PKs on a current or imminently upcoming roster

                    let now: u64 = chrono::Utc::now().timestamp().try_into().expect("should fit in a u64");
                    // Senders keep gossiping an attestation until 120 s past its expiry.
                    match judge_attestation_time(peer_attestation.issued, peer_attestation.expiry, now, 0) {
                        AttestationTime::Live => {}
                        AttestationTime::Stale => {
                            tracing::debug!(name: "bft.attestation_expired", peer_ip = %connection_key.ip, peer_port = connection_key.port, now, expiry = peer_attestation.expiry);
                            continue;
                        }
                        AttestationTime::Malformed => {
                            tracing::warn!(name: "bft.attestation_invalid", peer_ip = %connection_key.ip, peer_port = connection_key.port, issued = peer_attestation.issued, expiry = peer_attestation.expiry, "Attestation validity period is too short");
                            connection_keys_to_disconnect.push(connection_key);
                            continue;
                        }
                    }

                    let keyed_hash_of_one_party_signed_attestation = {
                        // @Duplicate
                        {
                            let hash_key_for_attestation = HashKey(blake3::Hasher::new_derive_key("Tenderlink One Party Signed Peer Attestation").finalize().into());

                            let mut hasher = hash_key_for_attestation.hasher();
                            hasher.update(&peer_attestation.issued.to_le_bytes()[..]);
                            hasher.update(&peer_attestation.expiry.to_le_bytes()[..]);
                            hasher.update(&peer_attestation.stp_address.ip.octets()[..]);
                            hasher.update(&peer_attestation.stp_address.port.to_le_bytes()[..]);
                            hasher.update(&peer_attestation.stp_address.magic1.to_le_bytes()[..]);
                            hasher.update(&peer_attestation.stp_address.key[..]);
                            hasher.update(&peer_attestation.attestee_bft_pk.0[..]);
                            hasher.update(&peer_attestation.attester_bft_pk.0[..]);
                            let keyed_hash_of_one_party_signed_attestation = hasher.finalize();

                            match peer_attestation.attester_sig.verify(peer_attestation.attester_bft_pk, &keyed_hash_of_one_party_signed_attestation.as_bytes()[..]) { Ok(()) => {}, Err((err, str)) => {
                                tracing::warn!(name: "bft.attestation_invalid", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Peer sent invalid peer attestation: Attester signature invalid");
                                connection_keys_to_disconnect.push(connection_key);
                                continue 'process_packets;
                            } };

                            keyed_hash_of_one_party_signed_attestation
                        }
                    };
                    {
                        let hash_key_for_attestation = HashKey(blake3::Hasher::new_derive_key("Tenderlink Two Party Signed Peer Attestation").finalize().into());
                        let keyed_hash_of_two_party_signed_attestation = hash_key_for_attestation.hash(&peer_attestation.attester_sig.0[..]);
                        match peer_attestation.attestee_sig.verify(peer_attestation.attestee_bft_pk, &keyed_hash_of_two_party_signed_attestation[..]) { Ok(()) => {}, Err((err, str)) => {
                            tracing::warn!(name: "bft.attestation_invalid", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Peer sent invalid peer attestation: Attestee signature invalid");
                            connection_keys_to_disconnect.push(connection_key);
                            continue 'process_packets;
                        } };
                    }

                    bft_address_map.insert(&roster_keys, &peer_attestation.attestee_bft_pk.clone(), &peer_attestation.stp_address.clone(), Some(peer_attestation));
                }
            }

            else if packet_type == PACKET_TYPE_ID_HELLO {

                let Some(their_verification) = PacketIdVerification::read_from(&mut &msg[read_o..]) else {
                    tracing::warn!(name: "bft.handshake_invalid", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Peer failed ID verification: Failed to read ID Hello packet");
                    connection_keys_to_disconnect.push(connection_key);
                    continue;
                };
                {
                    // @Duplicate
                    let hash_key_for_stp_handshake_hash = HashKey(blake3::Hasher::new_derive_key("Tenderlink ID Hello STP Handshake Hash").finalize().into());
                    assert!(peer.stp_handshake_hash.len() == 64);
                    let keyed_hash_of_stp_handshake_hash = hash_key_for_stp_handshake_hash.hash(&peer.stp_handshake_hash[..]);

                    match their_verification.sig.verify(their_verification.pk, &keyed_hash_of_stp_handshake_hash[..]) { Ok(()) => {}, Err((err, str)) => {
                        tracing::warn!(name: "bft.handshake_invalid", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Peer failed ID verification: Handshake hash signature invalid");

                        connection_keys_to_disconnect.push(connection_key);
                        continue;
                    } };
                }

                // Not on a refresh: `None` never expires.
                if peer.bft_pk != their_verification.pk {
                    bft_address_map.insert(&roster_keys, &their_verification.pk, &peer.stp_address, None);
                }
                peer.bft_pk = their_verification.pk;

                let my_verification = { // almost @Duplicate
                    let pk_bytes = my_root_public_bft_key.as_ref();
                    assert!(pk_bytes.len() == 32);
                    let pk = PubKeyID(pk_bytes.try_into().expect("already asserted length of 32"));
                    let sig = {
                        // @Duplicate
                        let hash_key_for_stp_handshake_hash = HashKey(blake3::Hasher::new_derive_key("Tenderlink ID Hello-Ack STP Handshake Hash").finalize().into());
                        assert!(peer.stp_handshake_hash.len() == 64);
                        let keyed_hash_of_stp_handshake_hash = hash_key_for_stp_handshake_hash.hash(&peer.stp_handshake_hash[..]);

                        TMSig(my_root_private_key.sign(&keyed_hash_of_stp_handshake_hash[..]).to_bytes())
                    };

                    PacketIdVerification { pk, sig }
                };

                let attestation = { // @Duplicate
                    let addr = peer.stp_address.clone();
                    let issued: u64 = chrono::Utc::now().timestamp().try_into().expect("should fit in a u64");
                    let expiry = {
                        let seconds_per_minute = 60;
                        let minutes_per_hour   = 60;
                        let hours_per_day      = 24;
                        let days_expiry        =  1;

                        issued + (seconds_per_minute * minutes_per_hour * hours_per_day * days_expiry)
                    };
                    let sig = {
                        let hash_key_for_attestation = HashKey(blake3::Hasher::new_derive_key("Tenderlink One Party Signed Peer Attestation").finalize().into());

                        let mut hasher = hash_key_for_attestation.hasher();
                        hasher.update(&issued.to_le_bytes()[..]);
                        hasher.update(&expiry.to_le_bytes()[..]);
                        hasher.update(&addr.ip.octets()[..]);
                        hasher.update(&addr.port.to_le_bytes()[..]);
                        hasher.update(&addr.magic1.to_le_bytes()[..]);
                        hasher.update(&addr.key[..]);
                        hasher.update(&peer.bft_pk.0[..]);
                        hasher.update(&my_root_public_bft_key.as_ref()[..]);
                        let keyed_hash_of_one_party_signed_attestation = hasher.finalize();

                        TMSig(my_root_private_key.sign(&keyed_hash_of_one_party_signed_attestation.as_bytes()[..]).to_bytes())
                    };

                    PacketIdAttestation { issued, expiry, addr, sig }
                };

                let mut o = 0;

                // send hello to start verifying identity
                let header = PacketHeader::new::<PACKET_TYPE_ID_HELLO_ACK>();
                o += write_header_and_status(header, &bft_state, &mut send_buf1[o..]);
                o += my_verification.write_to(&mut send_buf1[o..]);
                o += attestation    .write_to(&mut send_buf1[o..]);

                trace_packet_tag_send(header);
                send_stp_msg(&mut messages_to_send, &connection_key, &send_buf1[..o], &mut net_stats);
            }
            else if packet_type == PACKET_TYPE_ID_HELLO_ACK {

                let msg = &mut &msg[read_o..];

                let Some(their_verification) = PacketIdVerification::read_from(msg) else {
                    tracing::warn!(name: "bft.handshake_invalid", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Peer failed ID verification: Failed to read ID Hello Ack packet: Failed to read verification");
                    connection_keys_to_disconnect.push(connection_key);
                    continue;
                };
                {
                    // @Duplicate
                    let hash_key_for_stp_handshake_hash = HashKey(blake3::Hasher::new_derive_key("Tenderlink ID Hello-Ack STP Handshake Hash").finalize().into());
                    assert!(peer.stp_handshake_hash.len() == 64);
                    let keyed_hash_of_stp_handshake_hash = hash_key_for_stp_handshake_hash.hash(&peer.stp_handshake_hash[..]);

                    match their_verification.sig.verify(their_verification.pk, &keyed_hash_of_stp_handshake_hash[..]) { Ok(()) => {}, Err((err, str)) => {
                        tracing::warn!(name: "bft.handshake_invalid", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Peer failed ID verification: Handshake hash signature invalid");
                        connection_keys_to_disconnect.push(connection_key);
                        continue;
                    } };
                }

                // Not on a refresh: `None` never expires.
                if peer.bft_pk != their_verification.pk {
                    bft_address_map.insert(&roster_keys, &their_verification.pk, &peer.stp_address, None);
                }
                peer.bft_pk = their_verification.pk;

                let Some(attestation) = PacketIdAttestation::read_from(msg) else {
                    tracing::warn!(name: "bft.attestation_invalid", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Peer failed ID verification: Failed to read ID Hello Ack packet: Failed to read attestation");
                    connection_keys_to_disconnect.push(connection_key);
                    continue;
                };

                // @Todo: list of multiple listen keypairs
                if attestation.addr.magic1 != my_stp_keypair.magic1 ||
                   attestation.addr.key    != my_stp_keypair.public {
                    tracing::warn!(name: "bft.attestation_invalid", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Peer failed ID attestation: STP address is not my address");
                    connection_keys_to_disconnect.push(connection_key);
                    continue;
                }
                let now: u64 = chrono::Utc::now().timestamp().try_into().expect("should fit in a u64");
                match judge_attestation_time(attestation.issued, attestation.expiry, now, 0) {
                    AttestationTime::Live => {}
                    AttestationTime::Stale => {
                        tracing::debug!(name: "bft.attestation_expired", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Ignoring ID attestation that has already expired by our clock");
                        continue;
                    }
                    AttestationTime::Malformed => {
                        tracing::warn!(name: "bft.attestation_invalid", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Peer failed ID attestation: Expires less than 60 seconds after issued");
                        connection_keys_to_disconnect.push(connection_key);
                        continue;
                    }
                }
                let keyed_hash_of_one_party_signed_attestation = {
                    // @Duplicate
                    let addr = attestation.addr.clone();
                    let issued = attestation.issued;
                    let expiry = attestation.expiry;
                    {
                        let hash_key_for_attestation = HashKey(blake3::Hasher::new_derive_key("Tenderlink One Party Signed Peer Attestation").finalize().into());

                        let mut hasher = hash_key_for_attestation.hasher();
                        hasher.update(&issued.to_le_bytes()[..]);
                        hasher.update(&expiry.to_le_bytes()[..]);
                        hasher.update(&addr.ip.octets()[..]);
                        hasher.update(&addr.port.to_le_bytes()[..]);
                        hasher.update(&addr.magic1.to_le_bytes()[..]);
                        hasher.update(&addr.key[..]);
                        hasher.update(&my_root_public_bft_key.as_ref()[..]);
                        hasher.update(&peer.bft_pk.0[..]);
                        let keyed_hash_of_one_party_signed_attestation = hasher.finalize();

                        match attestation.sig.verify(their_verification.pk, &keyed_hash_of_one_party_signed_attestation.as_bytes()[..]) { Ok(()) => {}, Err((err, str)) => {
                            tracing::warn!(name: "bft.attestation_invalid", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Peer failed ID attestation: Attestation signature invalid");
                            connection_keys_to_disconnect.push(connection_key);
                            continue;
                        } };

                        keyed_hash_of_one_party_signed_attestation
                    }
                };

                // Sign their signed attestation with my signature
                let sig = {
                    let hash_key_for_attestation = HashKey(blake3::Hasher::new_derive_key("Tenderlink Two Party Signed Peer Attestation").finalize().into());
                    assert!(attestation.sig.0.len() == 64);
                    let keyed_hash_of_two_party_signed_attestation = hash_key_for_attestation.hash(&attestation.sig.0[..]);
                    TMSig(my_root_private_key.sign(&keyed_hash_of_two_party_signed_attestation[..]).to_bytes())
                };

                let peer_attestation = PeerAttestation {
                    stp_address:        attestation.addr,
                    issued:             attestation.issued,
                    expiry:             attestation.expiry,
                    attester_bft_pk:    peer.bft_pk,
                    attestee_bft_pk:    PubKeyID(my_root_public_bft_key.as_ref().try_into().expect("VerificationKeyBytes should be 32 bytes")),
                    attester_sig:       attestation.sig,
                    attestee_sig:       sig,
                };
                bft_address_map.insert(&roster_keys, &peer_attestation.attestee_bft_pk, &peer_attestation.stp_address, Some(peer_attestation.clone()));

                // @Todo: Decide if @Temporary?
                // if false
                {
                    let mut o = 0;
                    let header = PacketHeader::new::<PACKET_TYPE_PEER_ATTESTATIONS>();
                    o += write_header_and_status(header, &bft_state, &mut send_buf1[o..]);
                    let attestation_len = peer_attestation.write_to(&mut send_buf1[o..]);
                    assert!(attestation_len == PEER_ATTESTATION_SERIALIZED_SIZE);
                    o += attestation_len;
                    trace_packet_tag_send(header);
                    send_stp_msg(&mut messages_to_send, &connection_key, &send_buf1[..o], &mut net_stats);
                }
            }

            else if packet_type == PACKET_TYPE_WANT_HOLE_PUNCH {
                // @Todo: rate limit consumption

                let msg = &mut &msg[read_o..];

                let Some(relay_to_connection_key) = ConnectionKey::read_from(msg) else {
                    tracing::warn!(name: "bft.peer_protocol_error", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Disconnecting from peer: Connection key read failed"); // @Todo: better error message.
                    connection_keys_to_disconnect.push(connection_key);
                    continue 'process_packets;
                };

                if current_connections.iter().any(|(addr, _)| addr.connection_key() == relay_to_connection_key) {
                    let mut o = 0;
                    let header = PacketHeader::new::<PACKET_TYPE_TRY_HOLE_PUNCH>();
                    o += write_header_and_status(header, &bft_state, &mut send_buf1[o..]);
                    o += peer.stp_address.write_to(&mut send_buf1[o..]);

                    tracing::debug!(name: "bft.hole_punch", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Relaying hole punch request from {:?} to {:?}...", peer.stp_address, relay_to_connection_key);
                    trace_packet_tag_send(header);
                    send_stp_msg(&mut messages_to_send, &relay_to_connection_key, &send_buf1[..o], &mut net_stats);
                }

            } else if packet_type == PACKET_TYPE_TRY_HOLE_PUNCH {
                // @Todo: rate limit consumption

                let msg = &mut &msg[read_o..];

                let Some(address_to_punch_to) = STPAddress::read_from(msg) else {
                    tracing::warn!(name: "bft.peer_protocol_error", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Disconnecting from peer: Address read failed"); // @Todo: better error message.
                    connection_keys_to_disconnect.push(connection_key);
                    continue 'process_packets;
                };

                if !current_connections.iter().any(|(addr, _)| *addr == address_to_punch_to) {
                    tracing::debug!(name: "bft.hole_punch", peer_ip = %connection_key.ip, peer_port = connection_key.port, "Attempting hole punch to {:?}, requested by {:?}...", address_to_punch_to, peer.stp_address);
                    initiate_connections.push(address_to_punch_to);
                }
            }

            else {
            }

            let pk = bft_address_map.key_of(peer, &peer.stp_address);
            if pk != PubKeyID::NIL && bft_address_map.contains_key(&pk) {
                bft_address_map.last_packet_utcs.insert(pk, chrono::Utc::now().timestamp());
            }
        }

        net_stats.process_time += read_start.elapsed();

        // Leaving them out of the next wanted list is how the shared transport hears of the kill.
        let () = transport::ASSUME_WANTED_OMITS_ONLY_KILLS;
        current_connections.retain(|(address, _)| !connection_keys_to_disconnect.contains(&address.connection_key()));
        for synthetic in synthetic_bft_peers.iter().filter(|p| connection_keys_to_disconnect.contains(&p.address.connection_key())) {
            synthetic.alive.store(false, std::sync::atomic::Ordering::Relaxed);
        }

        // @Todo(Phillip): How long should this be?
        // An await, not a thread sleep: this loop is a tokio task, and when no tick is due every
        // other await in it completes at once, so a thread sleep here never hands its worker back.
        // A task woken onto that worker's next-task slot, which other workers cannot steal, then
        // waits forever; that is how a test whose clock stood still hung with nothing blocked.
        // wake_engine() ends it early, though no sooner than WOKEN_PASS_MIN after this pass began.
        let woken = tokio::time::timeout(std::time::Duration::from_millis(100), ENGINE_WAKE.notified()).await.is_ok();
        if woken {
            if let Some(rest) = WOKEN_PASS_MIN.checked_sub(pass_start.elapsed()) {
                tokio::time::sleep(rest).await;
            }
        }
    }
}

// networking

// ID verification - BFT pk + BFT sig of noise handshake hash
// ID attestation  - my view of your ip:port + BFT sig of {your ip,your port,our magic1,your key,your BFT pk, my BFT pk}

const PACKET_TYPE_EMPTY:            u8 = 0;

// ID hello         - ID verification
// ID hello ack     - ID verification + ID attestation
// ID hello ack ack -                   ID attestation

const PACKET_TYPE_ID_HELLO:         u8 = 1;
const PACKET_TYPE_ID_HELLO_ACK:     u8 = 2;
const PACKET_TYPE_ID_HELLO_ACK_ACK: u8 = 3;

const PACKET_TYPE_PEER_ATTESTATIONS: u8 = 4;
const PACKET_TYPE_WANT_HOLE_PUNCH:   u8 = 5;
const PACKET_TYPE_TRY_HOLE_PUNCH:    u8 = 6;

// consensus
const PACKET_TYPE_PROPOSAL_CHUNK:       u8 =  7;
const PACKET_TYPE_PREVOTE_SIGNATURES:   u8 =  8;
const PACKET_TYPE_PRECOMMIT_SIGNATURES: u8 =  9;
const PACKET_TYPE_HAVE:                 u8 = 10;

// misc
const PACKET_TYPE_COUNT:                u8 = 11;


// A tag is the BFT family bit (see `transport::MESSAGE_FAMILY_BFT`), the status flag, then the type.
const PACKET_TYPE_BITS:                 u8 =  6;
const PACKET_TYPE_MASK:                 u8 = (1 << PACKET_TYPE_BITS) - 1;
const_assert!(PACKET_TYPE_COUNT <= PACKET_TYPE_MASK + 1);

const PACKET_TAG_STATUS_SHIFT:          u8 = PACKET_TYPE_BITS;
const PACKET_TAG_STATUS_FLAG:           u8 = 1 << PACKET_TAG_STATUS_SHIFT;
const_assert!(PACKET_TAG_STATUS_FLAG & transport::MESSAGE_FAMILY_MASK == 0);

const PACKET_TAG_BITS:                  u8 = 8;
const PACKET_TAG_MASK:                  u8 = ((1 << PACKET_TAG_BITS as u64) - 1) as u8;


const PACKET_TYPE_NAMES: [[&str; 2]; PACKET_TYPE_COUNT as usize] = {
    let mut names = [["<MISSING>", "STATUS+<MISSING>"]; PACKET_TYPE_COUNT as usize];
    names[PACKET_TYPE_EMPTY                as usize] = ["EMPTY",                    "STATUS+EMPTY"];

    names[PACKET_TYPE_ID_HELLO             as usize] = ["ID_HELLO",                 "STATUS+ID_HELLO"];
    names[PACKET_TYPE_ID_HELLO_ACK         as usize] = ["ID_HELLO_ACK",             "STATUS+ID_HELLO_ACK"];
    names[PACKET_TYPE_ID_HELLO_ACK_ACK     as usize] = ["ID_HELLO_ACK_ACK",         "STATUS+ID_HELLO_ACK_ACK"];

    names[PACKET_TYPE_PEER_ATTESTATIONS    as usize] = ["PEER_ATTESTATIONS",        "STATUS+PEER_ATTESTATIONS"];
    names[PACKET_TYPE_WANT_HOLE_PUNCH      as usize] = ["WANT_HOLE_PUNCH",          "STATUS+WANT_HOLE_PUNCH"];
    names[PACKET_TYPE_TRY_HOLE_PUNCH       as usize] = ["TRY_HOLE_PUNCH",           "STATUS+TRY_HOLE_PUNCH"];

    names[PACKET_TYPE_PROPOSAL_CHUNK       as usize] = ["PROPOSAL_CHUNK",           "STATUS+PROPOSAL_CHUNK"];
    names[PACKET_TYPE_PREVOTE_SIGNATURES   as usize] = ["PREVOTE_SIGNATURES",       "STATUS+PREVOTE_SIGNATURES"];
    names[PACKET_TYPE_PRECOMMIT_SIGNATURES as usize] = ["PRECOMMIT_SIGNATURES",     "STATUS+PRECOMMIT_SIGNATURES"];
    names[PACKET_TYPE_HAVE                 as usize] = ["HAVE",                     "STATUS+HAVE"];
    const_assert!(PACKET_TYPE_COUNT == 11); // keep names array updated when adding other tags
    names
};
fn packet_name_from_tag(packet_tag: u8) -> &'static str {
    PACKET_TYPE_NAMES.get((packet_tag & PACKET_TYPE_MASK) as usize).unwrap_or(&["<UNKNOWN>", "STATUS+<UNKNOWN>"])[(packet_tag >> PACKET_TAG_STATUS_SHIFT & 1) as usize]
}
fn trace_packet_tag_send(header: PacketHeader) {
    tracing::debug!(name: "bft.packet_tag", direction = "send", kind = packet_name_from_tag(header.tag()), tag = header.tag());
}
fn trace_packet_tag_recv(header: PacketHeader) {
    tracing::debug!(name: "bft.packet_tag", direction = "receive", kind = packet_name_from_tag(header.tag()), tag = header.tag());
}

// NOTE(azmr): could add packet sizes so we can check all sizes in 1 location

/// The sender's height and round.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PacketStatus {
    height: BftHeight64,
    round:  u32,
}
impl PacketStatus {
    pub fn write_to(&self, buf: &mut[u8]) -> usize {
        let mut o = 0;
        o += self.height.write_to(&mut buf[o..]);
        o += self.round .write_to(&mut buf[o..]);
        o
    }

    pub fn read_from(buf: &mut &[u8]) -> Option<Self> {
        Some(PacketStatus {
            height: BftHeight64::read_from(buf)?,
            round:  u32::read_from(buf)?,
        })
    }
}

const PACKET_HEADER_SIZE: usize = 1;
const PACKET_STATUS_SIZE: usize = 8 /*height*/ + 4 /*round*/;
#[derive(Debug, Clone, Copy)]
pub struct PacketHeader {
    tag: u8,
}
impl PacketHeader {
    const fn assert_valid_tag<const TAG: u8>() {
        assert!((TAG & ! PACKET_TYPE_MASK) == 0);
    }

    pub fn new<const TAG: u8>() -> PacketHeader {
        Self::assert_valid_tag::<TAG>();
        Self::new_(TAG)
    }
    pub fn new_(tag: u8) -> PacketHeader {
        PacketHeader { tag: transport::MESSAGE_FAMILY_BFT | tag }
    }

    pub fn has_status(&self) -> bool { self.tag & PACKET_TAG_STATUS_FLAG != 0 }
    pub fn type_     (&self) -> u8   { self.tag & PACKET_TYPE_MASK            }
    pub fn tag       (&self) -> u8   { self.tag & PACKET_TAG_MASK             }

    pub fn write_to(&self, buf: &mut [u8]) -> usize {
        self.tag.write_to(buf)
    }

    pub fn read_from(buf: &mut &[u8]) -> Option<Self> {
        let tag = u8::read_from(buf)?;
        // Not a BFT message (a base-family message, or an older node's).
        if transport::message_family(tag) != transport::MESSAGE_FAMILY_BFT { return None; }
        Some(Self { tag })
    }
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PubKeySig { roster_i: u16, sig: TMSig, }
impl PubKeySig { const NIL: Self = Self{ roster_i: u16::MAX, sig: TMSig::NIL }; }

// ALT: common consensus packet header: { packet header, height, round, value_id }

// agnostic to prevote/precommit - communicated elsewhere
// NOTE: all votes for the same value_id (or nil)
// #[repr(C)]
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PacketVotes {
    // header
    no_votes_n:  u8,
    yes_votes_n: u8,
    // pad_:     u16, // TODO: useful?
    round:      u32,
    height:     BftHeight64,
    value_id:   ValueId,
    // TODO: use u16 roster_idxs instead of pub_keys
    votes:    [PubKeySig; 18],
}
const_assert!(size_of::<PacketVotes>() == 1240); // TODO(azmr): exactly how much space is left
                                                 // after noise/nonce/ECC/...?
                                                 // TODO(phil): figure out the padding here

impl PacketVotes {
    fn write_to(&self, buf: &mut [u8]) -> usize {
        let mut o = 0;
        o += self.no_votes_n .write_to(&mut buf[o..]);
        o += self.yes_votes_n.write_to(&mut buf[o..]);
        o += self.round      .write_to(&mut buf[o..]);
        o += self.height     .write_to(&mut buf[o..]);
        o += self.value_id.0 .write_to(&mut buf[o..]);
        // NOTE(azmr): slight saving of bytes-on-wire if unused? i.e. initial few times each
        for i in 0..(self.no_votes_n + self.yes_votes_n) as usize {
            o += &self.votes[i].roster_i.write_to(&mut buf[o..]);
            o += &self.votes[i].sig   .0.write_to(&mut buf[o..]);
        }
        o
    }

    pub fn read_from(buf: &mut &[u8]) -> Option<Self> {
        let mut packet = PacketVotes {
            no_votes_n:   u8::read_from(buf)?,
            yes_votes_n:  u8::read_from(buf)?,
            round:       u32::read_from(buf)?,
            height:      BftHeight64::read_from(buf)?,
            value_id:    ValueId(SliceRead::read_from(buf)?),
            ..Default::default()
        };
        let votes_n = packet.no_votes_n as usize + packet.yes_votes_n as usize;
        if votes_n > packet.votes.len() {
            return None;
        }
        for i in 0..votes_n {
            packet.votes[i].roster_i = u16::read_from(buf)?;
            packet.votes[i].sig.0    = SliceRead::read_from(buf)?;
        }
        Some(packet)
    }
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PacketIdVerification {
    pub pk:  PubKeyID,
    pub sig: TMSig,
}
impl SliceWrite for PacketIdVerification {
    fn write_to(&self, buf: &mut [u8]) -> usize {
        let mut o = 0;
        o += self.pk .0.write_to(&mut buf[o..]);
        o += self.sig.0.write_to(&mut buf[o..]);
        o
    }
}
impl SliceRead for PacketIdVerification {
    fn read_from(buf: &mut &[u8]) -> Option<Self> {
        Some(Self {
            pk:  SliceRead::read_from(buf)?,
            sig: SliceRead::read_from(buf)?,
        })
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PacketIdAttestation {
    pub issued: u64, // Unix timestamp
    pub expiry: u64, // Unix timestamp
    pub addr:   STPAddress,
    pub sig:    TMSig,
}
impl SliceWrite for PacketIdAttestation {
    fn write_to(&self, buf: &mut [u8]) -> usize {
        let mut o = 0;
        o += self.addr  .write_to(&mut buf[o..]);
        o += self.issued.write_to(&mut buf[o..]);
        o += self.expiry.write_to(&mut buf[o..]);
        o += self.sig.0 .write_to(&mut buf[o..]);
        o
    }
}
impl SliceRead for PacketIdAttestation {
    fn read_from(buf: &mut &[u8]) -> Option<Self> {
        Some(Self {
            addr:   SliceRead::read_from(buf)?,
            issued: SliceRead::read_from(buf)?,
            expiry: SliceRead::read_from(buf)?,
            sig:    SliceRead::read_from(buf)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttestationTime { Live, Stale, Malformed }

/// Judges an attestation's `issued` and `expiry` (Unix seconds, as its attester signed them) at
/// `now` by our clock, which may be skewed from the attester's. An attestation is stale from
/// `grace` seconds past its expiry: ignored, never its sender's fault (#272). One that lives less
/// than 60 s is malformed, since no honest attester signs one. Both timestamps come off the wire,
/// so the sums are checked: an overflowing `issued + 60` is malformed, an overflowing
/// `expiry + grace` is not stale.
pub fn judge_attestation_time(issued: u64, expiry: u64, now: u64, grace: u64) -> AttestationTime {
    if expiry.checked_add(grace).is_some_and(|end| end <= now) {
        AttestationTime::Stale
    } else if issued.checked_add(60).is_none_or(|earliest| earliest > expiry) {
        AttestationTime::Malformed
    } else {
        AttestationTime::Live
    }
}

#[derive(Debug, Default,       Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PeerAttestation {
    pub stp_address:     STPAddress,
    pub issued:          u64,
    pub expiry:          u64,
    pub attester_bft_pk: PubKeyID,
    pub attestee_bft_pk: PubKeyID,
    pub attester_sig:    TMSig,
    pub attestee_sig:    TMSig,
}
impl SliceWrite for PeerAttestation {
    fn write_to(&self, buf: &mut [u8]) -> usize {
        let mut o = 0;
        o += self.stp_address      .write_to(&mut buf[o..]);
        o += self.issued           .write_to(&mut buf[o..]);
        o += self.expiry           .write_to(&mut buf[o..]);
        o += self.attester_bft_pk.0.write_to(&mut buf[o..]);
        o += self.attestee_bft_pk.0.write_to(&mut buf[o..]);
        o += self.attester_sig   .0.write_to(&mut buf[o..]);
        o += self.attestee_sig   .0.write_to(&mut buf[o..]);
        o
    }
}
impl SliceRead for PeerAttestation {
    fn read_from(buf: &mut &[u8]) -> Option<Self> {
        Some(Self {
            stp_address:     SliceRead::read_from(buf)?,
            issued:          SliceRead::read_from(buf)?,
            expiry:          SliceRead::read_from(buf)?,
            attester_bft_pk: SliceRead::read_from(buf)?,
            attestee_bft_pk: SliceRead::read_from(buf)?,
            attester_sig:    SliceRead::read_from(buf)?,
            attestee_sig:    SliceRead::read_from(buf)?,
        })
    }
}

pub const PEER_ATTESTATION_SERIALIZED_SIZE: usize = // @Volatile.
    STP_ADDRESS_SERIALIZED_SIZE /* stp_address */ +
    8 /* issued */ +
    8 /* expiry */ +
    32 /* attester_bft_pk */ +
    32 /* attestee_bft_pk */ +
    64 /* attester_sig */ +
    64 /* attestee_sig */ +
    0;


pub const PROPOSAL_PACKET_EXTRA:    usize = (PACKET_HEADER_SIZE + PACKET_STATUS_SIZE + 56 + 64);
// Decided heights store one proposer signature per chunk of this size (zebra-state's bft_sync
// checks their count against it), so changing it voids every stored one. It was the room a packet
// left when the header took 16 bytes and the status 28; chunk packets now end 31 bytes short.
pub const PROPOSAL_CHUNK_DATA_SIZE: usize = 990;
const_assert!(PROPOSAL_PACKET_EXTRA + PROPOSAL_CHUNK_DATA_SIZE <= PROPOSAL_PACKET_SIZE);
/// The largest value a proposer may propose. A node allocates the size the first chunk's header
/// names before it has any of the bytes, so the header must not be able to name an arbitrary one.
pub const PROPOSAL_MAX_SIZE:        usize = 1 << 20;

// NOTE(azmr): this is:
// - conservative in terms of max chunks, value_id, & arrival order
// - assuming a fixed total proposal size
#[derive(Debug)]
pub struct PacketProposalChunkHeader {
    // header
    chunk_i:       u32,
    proposal_size: u32,
    round:         u32,
    valid_round:   i64, // serialized as u32 with 0xff.ff for -1
    height:        BftHeight64,
    proposal_id:   ValueId, // for the total proposal, not just this chunk
    // data:        [u8; PROPOSAL_CHUNK_DATA_SIZE],
    // proposer_signature: TMSig,
}
impl PacketProposalChunkHeader {
    const SERIALIZED_SIZE: usize = 4 * 4 + 8 + 32; // 56

    fn write_to(&self, buf: &mut [u8]) -> usize {
        let valid_round: u32 = if self.valid_round >= 0 { self.valid_round.try_into().unwrap() } else { u32::MAX };

        let mut o = 0;
        o        += self.chunk_i      .write_to(&mut buf[o..]);
        o        += self.proposal_size.write_to(&mut buf[o..]);
        o        += self.round        .write_to(&mut buf[o..]);
        o        += valid_round       .write_to(&mut buf[o..]);
        o        += self.height       .write_to(&mut buf[o..]);
        o        += self.proposal_id.0.write_to(&mut buf[o..]);
        // self.data                .write_to(&mut buf[48..]);
        // self.proposer_signature.0.write_to(&mut buf[1135..]);
        o
    }

    pub fn read_from(buf: &mut &[u8]) -> Option<Self> {
        Some(PacketProposalChunkHeader {
            chunk_i:       u32::read_from(buf)?,
            proposal_size: u32::read_from(buf)?,
            round:         u32::read_from(buf)?,
            valid_round:   { let v = u32::read_from(buf)?; if v != u32::MAX { v.into() } else { -1 } },
            height:        BftHeight64::read_from(buf)?,
            proposal_id:   ValueId(SliceRead::read_from(buf)?),
        })
    }
}

use std::collections::{HashMap, HashSet};


fn hook_fail_on_panic() {
    // The hook is process-wide and aborts. In the unit-test binary a test that
    // starts a node would install it for every other test, turning any later
    // failing assertion (even one under catch_unwind) into a SIGABRT of the
    // whole binary instead of a failed test.
    if cfg!(test) {
        return;
    }
    std::panic::set_hook(Box::new(|panic_info| {
        let trace = std::backtrace::Backtrace::force_capture();
        let _ = zebra_logging::write_diagnostic(
            std::io::stderr(), tracing::Level::ERROR, "bft.panic", &format!("{panic_info}\n{trace}"),
        );
        std::process::abort();
    }));
}

/// Run instance `i` of a local network of `N` finalizers, or all of them when `i` is `usize::MAX`,
/// until the process is stopped. An `i` from `N` up runs a non-finalizer observer.
pub fn run_instances(i: usize) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    spawn_instances(&rt, i);
    rt.block_on(std::future::pending::<()>())
}

/// The local network's first port: finalizer `j` listens on `LOCAL_NETWORK_BASE_PORT + j`.
const LOCAL_NETWORK_BASE_PORT: u16 = 3030;

/// Spawn the instances [`run_instances`] runs onto `rt`, and return each one's count of decided
/// blocks. Each finalizer has its own STP key and port, so any of them can share a process or a
/// host: an instance given no endpoint binds tenderlink's default port, which only one can hold.
fn spawn_instances(rt: &tokio::runtime::Runtime, i: usize) -> Vec<Arc<std::sync::atomic::AtomicU64>> {

    let seed: u64 = {
        const RNG_SEED_FOR_MULTIPROCESS: u64 = 0xdeadbeef12345;
        RNG_SEED_FOR_MULTIPROCESS
    };

    const N: usize = 4;

    let mut crypto_rng = ChaCha20Rng::seed_from_u64(seed);
    let bft_kps : Vec<_> = (0..N).map(|_| {
        // NOTE: doing this manually to avoid CryptoRng incompatibilities between different rand_core versions
        let mut secret_key = [0u8; 32];
        crypto_rng.fill_bytes(&mut secret_key);
        SigningKey::from(secret_key)
    }).collect();
    let bft_pks : Vec<_> = bft_kps.iter().map(|sk| PubKeyID(sk.verification_key().into())).collect();
    let mut cumulative_stake = 0;
    let roster : Vec<SortedRosterMember> = bft_pks.iter().enumerate().map(|(i, pk)| {
        let stake = 2000 * (N - 1 - i) as u64;
        cumulative_stake += stake;
        SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(pk.0), key_version: 0, pub_key: *pk, stake, cumulative_stake }
    }).collect();
    assert!(roster.is_sorted_by(|a,b| a.stake >= b.stake)); // descending

    tracing::debug!(name: "bft.roster", ?roster);

    let stp_keys: Vec<_> = (0..N).map(|_| {
        let mut seed = [0u8; 32];
        crypto_rng.fill_bytes(&mut seed);
        new_keypair_from_connect_magic1_with_seed(CRYPTO_MAGIC, seed).unwrap()
    }).collect();

    let endpoints: Vec<_> = stp_keys.iter().enumerate().map(|(j, stp_key)| {
        let port = LOCAL_NETWORK_BASE_PORT + j as u16;
        // let ip = "::1".parse::<std::net::Ipv6Addr>().unwrap();
        let ip = "127.0.0.1".parse::<std::net::Ipv4Addr>().unwrap().to_ipv6_mapped();
        STPAddress::from(ip, port, stp_key)
    }).collect();

    let finalizer_peer_addresses = vec![FinalizerPeerAddress { bft_pk: PubKeyID(bft_kps[0].verification_key().into()), address: endpoints[0].clone() }];

    let mut decided = Vec::new();
    let mut spawn = |key: SigningKey, stp_key: Option<IdentityKeyPair>, endpoint: Option<STPAddress>| {
        let count = Arc::new(std::sync::atomic::AtomicU64::new(0));
        rt.spawn(instance(key, stp_key, endpoint, roster.clone(), finalizer_peer_addresses.clone(), None, Arc::clone(&count)));
        decided.push(count);
    };
    let finalizers = if i == usize::MAX { 0..N } else if i == 999 { 0..N - 1 } else if i < N { i..i + 1 } else { 0..0 };
    for j in finalizers {
        spawn(bft_kps[j], Some(stp_keys[j].clone()), Some(endpoints[j].clone()));
    }
    if i >= N && i != usize::MAX && i != 999 {
        let mut secret_key = [0u8; 32];
        crypto_rng.fill_bytes(&mut secret_key);
        spawn(SigningKey::from(secret_key), None, None);
    }
    decided
}

pub use shielded_transport_pigeon::{stp, native_sockets};
pub mod transport;
/// Deterministic bounded-memory weighted consensus reference core.
pub mod d28;
pub mod helpers;

use helpers::*;

#[cfg(test)]
mod tests {
    use super::*;

    /// The roster cap these tests run under: the prototype's, as every network uses unless it says
    /// otherwise.
    const ROSTER_MAX_N: usize = zcash_primitives::bft::PROTOTYPE_PARAMETERS.active_roster_max_n;

    /// A known key whose STP session hash changes (STP replacing a restarted peer's session in
    /// place) gets a fresh Peer, verified again; the same session gets nothing. Regression: the
    /// Peer kept the dead session's hash, failed the new session's ID verification and killed it,
    /// so a restarted node never rejoined.
    #[test]
    fn a_new_stp_session_on_a_known_key_starts_the_peer_over() {
        let key = crate::stp::new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
        let address = STPAddress::from(std::net::Ipv6Addr::LOCALHOST, 13001, &key);
        let mut peers = HashMap::new();

        let (peer, replaced) = peer_for_new_session(&mut peers, &address, [1; 64]).expect("a new key is a new session");
        assert!(!replaced);
        assert_eq!(peer.stp_handshake_hash, [1; 64]);
        peer.have_seq = 7;
        peer.latest_status_request_height = Some(BftHeight64(3));

        assert!(peer_for_new_session(&mut peers, &address, [1; 64]).is_none(), "the same session is left alone");
        assert_eq!(peers[&address.connection_key()].have_seq, 7);

        let (peer, replaced) = peer_for_new_session(&mut peers, &address, [2; 64]).expect("a new hash is a new session");
        assert!(replaced);
        assert_eq!(peer.stp_handshake_hash, [2; 64]);
        assert_eq!((peer.have_seq, peer.latest_status_request_height), (0, None), "nothing kept from the old session");
        assert_eq!(peers.len(), 1);
    }

    /// Restored signatures are over the legacy application format, not the active STP MTU.
    /// Exercise the production sender serializer and receiver authentication through real Pumps.
    #[test]
    fn restored_legacy_proposal_chunks_cross_stp1_and_authenticate() {
        use crate::transport::{NetworkThreadHandle, NetworkThreadPush, TransportLimits};
        use crate::stp::new_keypair_from_connect_magic1;
        let (mut receiver, roster) = dup_state();
        let namespace = VoteNamespace([0x42; 32]);
        receiver.vote_namespace = namespace;
        let bytes: Vec<u8> = (0..6 * 990 + 400).map(|i| (i % 251) as u8).collect();
        let value_id = BlockValue(bytes.clone()).id_from_value(&receiver.hash_keys);
        let mut stored_sigs = Vec::new();
        // Intentionally independent of PROPOSAL_CHUNK_DATA_SIZE and chunk_o_size: this
        // is the persisted 0.2 format (1154-byte packets, 990 signed data bytes per chunk).
        for (chunk_i, chunk) in bytes.chunks(990).enumerate() {
            let hdr = PacketProposalChunkHeader {
                height: BftHeight64(0), round: 0, chunk_i: chunk_i.try_into().unwrap(),
                proposal_size: bytes.len().try_into().unwrap(), proposal_id: value_id, valid_round: -1,
            };
            let mut signed = [0; 2048];
            let mut o = hdr.write_to(&mut signed);
            o += chunk.write_to(&mut signed[o..]);
            stored_sigs.push(TMSig(sign_with_namespace(&receiver.my_signing_key, &signed[..o], &namespace)));
        }
        // Restore the same fields as new_network::bft::decided_round_data, without re-signing.
        let mut restored = RoundData::EMPTY;
        restored.proposal = BlockValue(bytes.clone());
        restored.proposal_id = value_id;
        restored.proposal_valid_round = -1;
        restored.proposal_sigs_n = stored_sigs.len();
        restored.proposal_sigs = stored_sigs;
        restored.vote_namespace = namespace;

        let free_port = || {
            let socket = std::net::UdpSocket::bind("[::1]:0").unwrap();
            socket.local_addr().unwrap().port()
        };
        let a_key = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
        let b_key = new_keypair_from_connect_magic1(CRYPTO_MAGIC).unwrap();
        let (a_port, b_port) = (free_port(), free_port());
        let b_addr = STPAddress::from(Ipv6Addr::LOCALHOST, b_port, &b_key);
        let mut a = NetworkThreadHandle::new(vec![a_key], a_port, None,
            (1_000_000, 512 * 1024, 32 << 20), TransportLimits::default());
        let mut b = NetworkThreadHandle::new(vec![b_key], b_port, None,
            (1_000_000, 512 * 1024, 32 << 20), TransportLimits::default());
        let to_b = b_addr.connection_key();
        let mut push = NetworkThreadPush { initiate_connections: vec![b_addr], ..Default::default() };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !a.is_connected(to_b) {
            let pull = a.service(std::mem::take(&mut push));
            push.wanted_connections = pull.current_connections;
            b.service(NetworkThreadPush::default());
            assert!(std::time::Instant::now() < deadline, "connect timed out");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        for chunk_i in 0..restored.proposal_sigs.len() {
            let mut packet = [0; 2048];
            let mut header = PacketHeader::new::<PACKET_TYPE_PROPOSAL_CHUNK>();
            header.tag |= PACKET_TAG_STATUS_FLAG;
            let mut o = header.write_to(&mut packet);
            o += PacketStatus::default().write_to(&mut packet[o..]);
            if let Some(n) = write_signed_proposal_chunk(&restored, chunk_i, roster[0].pub_key, &mut packet[o..]) {
                o += n;
                push.send_unreliable.push((to_b, packet[..o].to_vec()));
            }
        }
        let sent = push.send_unreliable.len();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut received = 0;
        while received < 7 && std::time::Instant::now() < deadline {
            let pull = a.service(std::mem::take(&mut push));
            push.wanted_connections = pull.current_connections;
            for (_, packet) in b.service(NetworkThreadPush::default()).received_unreliable_messages {
                let mut input = &packet[..];
                let header = PacketHeader::read_from(&mut input).unwrap();
                assert_eq!(header.type_(), PACKET_TYPE_PROPOSAL_CHUNK);
                assert!(header.has_status());
                PacketStatus::read_from(&mut input).unwrap();
                let signed_data = input;
                let hdr = PacketProposalChunkHeader::read_from(&mut input).unwrap();
                let chunk_size = input.len() - 64;
                let sig = TMSig(input[chunk_size..].try_into().unwrap());
                // Authenticate exactly the serialized header+chunk, as the receive path does.
                assert_eq!(receiver.check_and_incorporate_msg(hdr.height, hdr.round,
                    hdr.chunk_i as usize, hdr.proposal_id, hdr.valid_round, &roster, 0,
                    PACKET_TYPE_PROPOSAL_CHUNK, &signed_data[..signed_data.len() - 64], sig), MsgStatus::Pass);
                received += 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!((sent, received), (7, 7), "restored signatures must not be silently skipped");
        assert_eq!(receiver.rounds_data[0].proposal_sigs_n, 7);
        assert_eq!(receiver.rounds_data[0].proposal.0, bytes);
        assert_eq!(PROPOSAL_CHUNK_DATA_SIZE, 990);
        assert!(PROPOSAL_PACKET_SIZE <= max_single_datagram_message_size(CRYPTO_MAGIC).unwrap());
        assert_eq!(a.stats().outbox_dropped_messages, 0);
    }

    fn dup_state() -> (TMState, [SortedRosterMember; 1]) {
        let key = SigningKey::from([7u8; 32]);
        let pub_key = PubKeyID(VerificationKeyBytes::from(&key).into());
        let roster = [SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(pub_key.0), key_version: 0, pub_key, stake: 1, cumulative_stake: 1 }];
        let mut state = TMState::init(
            key, pub_key, 0, ROSTER_MAX_N,
            ClosureToProposeNewBlock(Arc::new(|| Box::pin(async { None }))),
            ClosureToValidateProposedBlock(Arc::new(|_| Box::pin(async { (TMStatus::Pass, TMStatusReason::None) }))),
            ClosureToPushDecidedBlock::echo(Vec::new(), VoteNamespace::NIL, false),
            ClosureToUpdatePeers(Arc::new(|_| Box::pin(async {}))),
            ClosureToAccessBft(Arc::new(|_, _| Box::pin(async {}))),
            ClosureToFetchDecidedRound(Arc::new(|_| None)),
            ClosureToWriteWal(Arc::new(|_, _| Box::pin(async { true }))),
        );
        state.insert_round(0, 0, &roster);
        (state, roster)
    }

    #[test]
    fn vote_packet_with_more_votes_than_slots_is_refused() {
        let read = |no_votes_n: u8, yes_votes_n: u8| {
            let mut buf = vec![no_votes_n, yes_votes_n];
            buf.resize(2 + 4 + 8 + 32 + 510 * (2 + 64), 0);
            PacketVotes::read_from(&mut &buf[..])
        };
        assert!(read(18, 0).is_some());
        assert!(read(9, 9).is_some());
        assert!(read(0, 19).is_none());
        assert!(read(10, 10).is_none());
        assert!(read(255, 255).is_none());
    }

    #[test]
    fn votes_in_a_round_with_the_precommit_bit_are_refused() {
        let (mut state, roster) = dup_state();
        let value_id = ValueId([1; 32]);
        let replay_round = PRECOMMIT_ROUND_BIT;

        let precommit = make_vote_sign_datas(roster[0].pub_key, true, BftHeight64(0), 0, value_id)[1];
        let replayed  = make_vote_sign_datas(roster[0].pub_key, true, BftHeight64(0), replay_round, value_id)[1];
        assert_eq!(precommit, replayed, "the replay this guards against: same signed bytes, other round");
        let sig = TMSig(sign_with_namespace(&state.my_signing_key, &precommit, &state.vote_namespace));
        assert_eq!(state.check_and_incorporate_msg(BftHeight64(0), replay_round, 0, value_id, -2, &roster, 0,
            PACKET_TYPE_PRECOMMIT_SIGNATURES, &replayed, sig), MsgStatus::Fail);

        let prevote = make_vote_sign_datas(roster[0].pub_key, false, BftHeight64(0), replay_round | 5, value_id)[1];
        let prevote_sig = TMSig(sign_with_namespace(&state.my_signing_key, &prevote, &state.vote_namespace));
        assert_eq!(state.check_and_incorporate_msg(BftHeight64(0), replay_round | 5, 0, value_id, -2, &roster, 0,
            PACKET_TYPE_PREVOTE_SIGNATURES, &prevote, prevote_sig), MsgStatus::Fail);

        assert!(state.rounds_data.iter().all(|r| r.round & PRECOMMIT_ROUND_BIT == 0));
        assert_eq!(state.check_and_incorporate_msg(BftHeight64(0), 0, 0, value_id, -2, &roster, 0,
            PACKET_TYPE_PRECOMMIT_SIGNATURES, &precommit, sig), MsgStatus::StoredBeforeProposal);
    }

    #[test]
    fn dup_vote_preserves_counts() {
        let (mut state, roster) = dup_state();
        let value_id = ValueId([1; 32]);
        let signed_data = make_vote_sign_datas(roster[0].pub_key, false, BftHeight64(0), 0, value_id)[1];
        let sig = TMSig(sign_with_namespace(&state.my_signing_key, &signed_data, &state.vote_namespace));
        assert_eq!(state.check_and_incorporate_msg(BftHeight64(0), 0, 0, value_id, -2, &roster, 0,
            PACKET_TYPE_PREVOTE_SIGNATURES, &signed_data, sig), MsgStatus::StoredBeforeProposal);
        let counts = state.rounds_data[0].counts;
        assert_eq!(state.check_and_incorporate_msg(BftHeight64(0), 0, 0, value_id, -2, &roster, 0,
            PACKET_TYPE_PREVOTE_SIGNATURES, &signed_data, sig), MsgStatus::Pass);
        assert!(state.rounds_data[0].counts == counts);
    }

    #[test]
    fn dup_different_value_is_kept_beside_the_first() {
        let (mut state, roster) = dup_state();
        for (value_id, expected) in [(ValueId([1; 32]), MsgStatus::StoredBeforeProposal),
                                     (ValueId([2; 32]), MsgStatus::Pass)] {
            let signed_data = make_vote_sign_datas(roster[0].pub_key, false, BftHeight64(0), 0, value_id)[1];
            let sig = TMSig(sign_with_namespace(&state.my_signing_key, &signed_data, &state.vote_namespace));
            assert_eq!(state.check_and_incorporate_msg(BftHeight64(0), 0, 0, value_id, -2, &roster, 0,
                PACKET_TYPE_PREVOTE_SIGNATURES, &signed_data, sig), expected);
        }
        assert!(state.sig_fault_printed.is_empty());
        assert_eq!(state.rounds_data[0].msg_val_sigs[0][0].0, ValueId([1; 32]));
        assert_eq!(state.rounds_data[0].other_vote(0, 0).0, ValueId([2; 32]));
        assert_eq!(state.rounds_data[0].counts.prevotes, 1, "one finalizer, counted once");
    }

    fn chunk_msg(key: &SigningKey, namespace: &VoteNamespace, proposal: &BlockValue, proposal_id: ValueId, round: u32, valid_round: i64, chunk_i: usize) -> (Vec<u8>, TMSig) {
        let hdr = PacketProposalChunkHeader {
            chunk_i: chunk_i as u32, proposal_size: proposal.0.len() as u32, round, valid_round, height: BftHeight64(0), proposal_id,
        };
        let mut data = vec![0u8; PacketProposalChunkHeader::SERIALIZED_SIZE];
        hdr.write_to(&mut data);
        let (chunk_o, chunk_size) = proposal.chunk_o_size(chunk_i);
        data.extend_from_slice(&proposal.0[chunk_o..chunk_o + chunk_size]);
        let sig = TMSig(sign_with_namespace(key, &data, namespace));
        (data, sig)
    }

    fn dup_chunk_state() -> (TMState, [SortedRosterMember; 1], BlockValue, ValueId) {
        let (state, roster) = dup_state();
        let proposal = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| i as u8).collect());
        let proposal_id = proposal.id_from_value(&state.hash_keys);
        (state, roster, proposal, proposal_id)
    }

    #[test]
    fn dup_chunk_preserves_state() {
        let (mut state, roster, proposal, proposal_id) = dup_chunk_state();
        let (data, sig) = chunk_msg(&state.my_signing_key, &state.vote_namespace, &proposal, proposal_id, 0, -1, 1);
        assert_ne!(state.check_and_incorporate_msg(BftHeight64(0), 0, 1, proposal_id, -1, &roster, 0, PACKET_TYPE_PROPOSAL_CHUNK, &data, sig), MsgStatus::Fail);
        let stored = state.rounds_data[0].proposal.0.clone();
        assert_eq!(state.check_and_incorporate_msg(BftHeight64(0), 0, 1, proposal_id, -1, &roster, 0, PACKET_TYPE_PROPOSAL_CHUNK, &data, sig), MsgStatus::Pass);
        assert_eq!(state.rounds_data[0].proposal_sigs_n, 1);
        assert!(state.rounds_data[0].proposal.0 == stored);
    }

    #[test]
    fn dup_chunk_copied_sig_on_other_bytes_is_verified() {
        let (mut state, roster, proposal, proposal_id) = dup_chunk_state();
        let (data, sig) = chunk_msg(&state.my_signing_key, &state.vote_namespace, &proposal, proposal_id, 0, -1, 0);
        assert_ne!(state.check_and_incorporate_msg(BftHeight64(0), 0, 0, proposal_id, -1, &roster, 0, PACKET_TYPE_PROPOSAL_CHUNK, &data, sig), MsgStatus::Fail);
        let stored = state.rounds_data[0].proposal.0.clone();

        let mut other = data.clone();
        *other.last_mut().unwrap() ^= 1;
        assert_eq!(state.check_and_incorporate_msg(BftHeight64(0), 0, 0, proposal_id, -1, &roster, 0, PACKET_TYPE_PROPOSAL_CHUNK, &other, sig), MsgStatus::Fail);

        let mut other = data.clone();
        other.push(0);
        assert_eq!(state.check_and_incorporate_msg(BftHeight64(0), 0, 0, proposal_id, -1, &roster, 0, PACKET_TYPE_PROPOSAL_CHUNK, &other, sig), MsgStatus::Fail);

        assert!(state.rounds_data[0].proposal.0 == stored);
        assert_eq!(state.rounds_data[0].proposal_sigs[0], sig);
        assert_eq!(state.rounds_data[0].proposal_sigs_n, 1);
    }

    #[test]
    fn dup_chunk_other_header_is_not_shortcut() {
        let (mut state, roster, proposal, proposal_id) = dup_chunk_state();
        let (data, sig) = chunk_msg(&state.my_signing_key, &state.vote_namespace, &proposal, proposal_id, 0, -1, 0);
        assert_ne!(state.check_and_incorporate_msg(BftHeight64(0), 0, 0, proposal_id, -1, &roster, 0, PACKET_TYPE_PROPOSAL_CHUNK, &data, sig), MsgStatus::Fail);

        let mut other = data.clone();
        PacketProposalChunkHeader { chunk_i: 0, proposal_size: proposal.0.len() as u32, round: 0, valid_round: 0, height: BftHeight64(0), proposal_id }.write_to(&mut other);
        assert_eq!(state.check_and_incorporate_msg(BftHeight64(0), 0, 0, proposal_id, 0, &roster, 0, PACKET_TYPE_PROPOSAL_CHUNK, &other, sig), MsgStatus::Fail);
        assert_eq!(state.rounds_data[0].proposal_valid_round, -1);
    }

    #[ignore]
    #[test]
    #[allow(non_snake_case)]
    #[cfg(target_arch = "x86_64")] // times with rdtsc
    fn dup_vote_bench() {
        use std::hint::black_box;
        use core::arch::x86_64::{_rdtsc, _mm_lfence};
        use rand::seq::SliceRandom;

        fn env_or(name: &str, default: usize) -> usize { std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default) }
        let ROSTER_N = env_or("BENCH_ROSTER", 100);
        let ROUNDS_N = env_or("BENCH_ROUNDS", 4) as u32;
        let TRIALS   = env_or("BENCH_TRIALS", 31);
        let CHUNKS_N = env_or("BENCH_CHUNKS", 5);
        const COLD_N: usize = 300;

        struct Msg { r: u32, i: usize, chunk_i: usize, pt: u8, v: ValueId, valid_round: i64, data: Vec<u8>, sig: TMSig }

        fn q(v: &[f64], p: f64) -> f64 {
            let mut v = v.to_vec();
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            v[((v.len() - 1) as f64 * p).round() as usize]
        }
        fn summary(name: &str, v: &[f64]) {
            println!("  {name:<28} median {:>9.1}  p10 {:>9.1}  p90 {:>9.1}  min {:>9.1}  max {:>9.1}", q(v, 0.5), q(v, 0.1), q(v, 0.9), q(v, 0.0), q(v, 1.0));
        }
        fn ticks() -> u64 { unsafe { _mm_lfence(); let t = _rdtsc(); _mm_lfence(); t } }

        let t0 = std::time::Instant::now();
        let c0 = ticks();
        while t0.elapsed().as_millis() < 200 {}
        let ns_per_tick = t0.elapsed().as_nanos() as f64 / (ticks() - c0) as f64;

        let mut evict = vec![0u8; 128 << 20];
        let mut evict_sum = 0u64;

        let namespace = VoteNamespace([9; 32]);
        let keys: Vec<SigningKey> = (0..ROSTER_N).map(|i| { let mut b = [0u8; 32]; b[..8].copy_from_slice(&(i as u64 + 1).to_le_bytes()); SigningKey::from(b) }).collect();
        let roster: Vec<SortedRosterMember> = keys.iter().enumerate().map(|(i, k)| SortedRosterMember {
            hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID(VerificationKeyBytes::from(k).into()).0),
            key_version: 0,
            pub_key: PubKeyID(VerificationKeyBytes::from(k).into()), stake: 1, cumulative_stake: i as u64 + 1 }).collect();
        let me = ROSTER_N / 2;
        let mut state = TMState::init(
            keys[me].clone(), roster[me].pub_key, 0, ROSTER_MAX_N,
            ClosureToProposeNewBlock(Arc::new(|| Box::pin(async { None }))),
            ClosureToValidateProposedBlock(Arc::new(|_| Box::pin(async { (TMStatus::Pass, TMStatusReason::None) }))),
            ClosureToPushDecidedBlock::echo(Vec::new(), VoteNamespace::NIL, false),
            ClosureToUpdatePeers(Arc::new(|_| Box::pin(async {}))),
            ClosureToAccessBft(Arc::new(|_, _| Box::pin(async {}))),
            ClosureToFetchDecidedRound(Arc::new(|_| None)),
            ClosureToWriteWal(Arc::new(|_, _| Box::pin(async { true }))),
        );
        state.vote_namespace = namespace;
        for r in 0..ROUNDS_N { state.insert_round(r as usize, r, &roster); }

        let (mut votes, mut chunks) = (Vec::new(), Vec::new());
        for r in 0..ROUNDS_N {
            let proposer = (r as usize * 7 + 1) % ROSTER_N;
            let proposal = BlockValue((0..CHUNKS_N * PROPOSAL_CHUNK_DATA_SIZE).map(|j| (j as u32 ^ r) as u8).collect());
            let proposal_id = proposal.id_from_value(&state.hash_keys);
            for chunk_i in 0..CHUNKS_N {
                let (data, sig) = chunk_msg(&keys[proposer], &namespace, &proposal, proposal_id, r, -1, chunk_i);
                assert_ne!(state.check_and_incorporate_msg(BftHeight64(0), r, chunk_i, proposal_id, -1, &roster, proposer, PACKET_TYPE_PROPOSAL_CHUNK, &data, sig), MsgStatus::Fail);
                chunks.push(Msg { r, i: proposer, chunk_i, pt: PACKET_TYPE_PROPOSAL_CHUNK, v: proposal_id, valid_round: -1, data, sig });
            }
            for i in 0..ROSTER_N {
                for is_precommit in [false, true] {
                    let v = if (i + is_precommit as usize + r as usize) % 2 == 0 { proposal_id } else { ValueId::NIL };
                    let data = make_vote_sign_datas(roster[i].pub_key, is_precommit, BftHeight64(0), r, v)[(v != ValueId::NIL) as usize].to_vec();
                    let sig = TMSig(sign_with_namespace(&keys[i], &data, &namespace));
                    let pt = if is_precommit { PACKET_TYPE_PRECOMMIT_SIGNATURES } else { PACKET_TYPE_PREVOTE_SIGNATURES };
                    assert_ne!(state.check_and_incorporate_msg(BftHeight64(0), r, 0, v, -2, &roster, i, pt, &data, sig), MsgStatus::Fail);
                    votes.push(Msg { r, i, chunk_i: 0, pt, v, valid_round: -2, data, sig });
                }
            }
        }
        votes.shuffle(&mut ChaCha20Rng::seed_from_u64(1));
        chunks.shuffle(&mut ChaCha20Rng::seed_from_u64(2));
        let counts: Vec<_> = state.rounds_data.iter().map(|rd| (rd.counts, rd.proposal_sigs_n)).collect();

        for (kind, msgs) in [("votes", &votes), ("proposal chunks", &chunks)] {
            let call = |state: &mut TMState, m: &Msg| -> MsgStatus {
                black_box(state).check_and_incorporate_msg(BftHeight64(0), m.r, m.chunk_i, m.v, m.valid_round, &roster, m.i, m.pt, black_box(&m.data[..]), black_box(m.sig))
            };
            let verify = |m: &Msg| -> bool {
                black_box(m.sig).verify_with_namespace(roster[m.i].pub_key, black_box(&m.data[..]), &namespace).is_ok()
            };
            let run = |state: &mut TMState, shortcut: bool| -> f64 {
                let t = ticks();
                for m in msgs.iter() {
                    if shortcut { assert_eq!(call(state, m), MsgStatus::Pass); } else { assert!(verify(m)); }
                }
                (ticks() - t) as f64 * ns_per_tick / msgs.len() as f64
            };

            let (mut on, mut off, mut ratio) = (Vec::new(), Vec::new(), Vec::new());
            run(&mut state, true); run(&mut state, false);
            for trial in 0..TRIALS {
                let (a, b) = if trial % 2 == 0 { let a = run(&mut state, true); (a, run(&mut state, false)) }
                             else               { let b = run(&mut state, false); (run(&mut state, true), b) };
                on.push(a); off.push(b); ratio.push(b / a);
            }

            let (mut cold_on, mut cold_off) = (Vec::new(), Vec::new());
            for k in 0..2 * COLD_N {
                let shortcut = k % 2 == 0;
                for j in (0..evict.len()).step_by(64) { evict[j] = evict[j].wrapping_add(1); evict_sum += evict[j] as u64; }
                let m = &msgs[(k / 2 * 7) % msgs.len()];
                let t = ticks();
                let ok = if shortcut { call(&mut state, m) == MsgStatus::Pass } else { verify(m) };
                let dt = (ticks() - t) as f64 * ns_per_tick;
                assert!(ok);
                if shortcut { cold_on.push(dt) } else { cold_off.push(dt) }
            }
            let mut empty = Vec::new();
            for _ in 0..1000 { let t = ticks(); empty.push((ticks() - t) as f64 * ns_per_tick); }

            println!("{kind}: {} distinct duplicates, {ROSTER_N} validators, {ROUNDS_N} rounds, {CHUNKS_N} chunks per proposal, {TRIALS} paired trials (ns per call)", msgs.len());
            summary("warm, shortcut", &on);
            summary("warm, bare verify", &off);
            summary("warm, paired ratio", &ratio);
            summary("cold, shortcut", &cold_on);
            summary("cold, bare verify", &cold_off);
            summary("timer overhead", &empty);
            println!("  cold ratio of medians (timer overhead subtracted): {:.0}x",
                     (q(&cold_off, 0.5) - q(&empty, 0.5)) / (q(&cold_on, 0.5) - q(&empty, 0.5)));
        }
        assert!(state.rounds_data.iter().map(|rd| (rd.counts, rd.proposal_sigs_n)).zip(&counts).all(|(a, b)| a == *b));
        black_box(evict_sum);
    }

    #[test]
    fn dup_zero_signature_does_not_match_empty_slot() {
        let (mut state, roster) = dup_state();
        let signed_data = make_vote_sign_datas(roster[0].pub_key, false, BftHeight64(0), 0, ValueId::NIL)[0];
        assert_eq!(state.check_and_incorporate_msg(BftHeight64(0), 0, 0, ValueId::NIL, -2, &roster, 0,
            PACKET_TYPE_PREVOTE_SIGNATURES, &signed_data, TMSig::NIL), MsgStatus::Fail);
        assert_eq!(state.rounds_data[0].msg_nil_sigs[0][0], TMSig::NIL);
    }

    const LINE28_V: ValueId = ValueId([1; 32]);
    const LINE28_W: ValueId = ValueId([2; 32]);
    const LINE28_SIG: TMSig = TMSig([1; 64]);

    fn line28_round(round: u32, stakes: &[u64]) -> RoundData {
        let roster: Vec<SortedRosterMember> = stakes.iter().enumerate().map(|(i, &stake)| SortedRosterMember {
            hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID([i as u8 + 1; 32]).0),
            key_version: 0,
            pub_key: PubKeyID([i as u8 + 1; 32]), stake, cumulative_stake: stakes[..=i].iter().sum() }).collect();
        let roster_n = active_roster_len(&roster, ROSTER_MAX_N);
        RoundData {
            height: BftHeight64(0), round,
            msg_val_sigs: vec![[(ValueId::NIL, TMSig::NIL); 2]; roster_n],
            msg_nil_sigs: vec![[TMSig::NIL; 2]; roster_n],
            roster,
            active_roster_max_n: ROSTER_MAX_N,
            ..RoundData::EMPTY
        }
    }

    fn line28_prevote(rd: &mut RoundData, voters: &[usize], value_id: ValueId) {
        for &i in voters { rd.msg_val_sigs[i][0] = (value_id, LINE28_SIG); }
    }

    // Four equal stakes: f = 1, so the threshold is 3.
    fn line28_rounds(cited_voters: &[usize], current_voters: &[usize]) -> Vec<RoundData> {
        let mut cited   = line28_round(1, &[1, 1, 1, 1]);
        let mut current = line28_round(2, &[1, 1, 1, 1]);
        line28_prevote(&mut cited,   cited_voters,   LINE28_V);
        line28_prevote(&mut current, current_voters, LINE28_V);
        vec![line28_round(0, &[1, 1, 1, 1]), cited, current]
    }

    #[test]
    fn line28_certificate_with_no_current_round_prevotes() {
        assert!( has_prevote_certificate(&line28_rounds(&[0, 1, 2], &[]), BftHeight64(0), 2, 1, LINE28_V));
        assert!(!has_prevote_certificate(&line28_rounds(&[0, 1],    &[]), BftHeight64(0), 2, 1, LINE28_V));
    }

    #[test]
    fn line28_current_round_quorum_is_not_a_certificate() {
        assert!(!has_prevote_certificate(&line28_rounds(&[], &[0, 1, 2, 3]), BftHeight64(0), 2, 1, LINE28_V));
    }

    #[test]
    fn line28_missing_cited_round() {
        let rounds = line28_rounds(&[0, 1, 2], &[]);
        let without_cited = [rounds[0].clone(), rounds[2].clone()];
        assert!(!has_prevote_certificate(&without_cited, BftHeight64(0), 2, 1, LINE28_V));
        assert!(!has_prevote_certificate(&rounds, BftHeight64(1), 2, 1, LINE28_V));
    }

    #[test]
    fn line28_out_of_range_vr() {
        let rounds = line28_rounds(&[0, 1, 2], &[0, 1, 2]);
        for vr in [-1, -2, 2, 3, u32::MAX as i64, u32::MAX as i64 + 2, i64::MIN, i64::MAX] {
            assert!(!has_prevote_certificate(&rounds, BftHeight64(0), 2, vr, LINE28_V), "vr {vr}");
        }
        assert!(has_prevote_certificate(&rounds, BftHeight64(0), 3, 2, LINE28_V));
    }

    #[test]
    fn line28_certificate_for_other_value() {
        let mut rounds = line28_rounds(&[], &[]);
        line28_prevote(&mut rounds[1], &[0, 1, 2], LINE28_W);
        assert!(!has_prevote_certificate(&rounds, BftHeight64(0), 2, 1, LINE28_V));
        assert!( has_prevote_certificate(&rounds, BftHeight64(0), 2, 1, LINE28_W));

        line28_prevote(&mut rounds[1], &[3], LINE28_V);
        assert!(!has_prevote_certificate(&rounds, BftHeight64(0), 2, 1, LINE28_V));
    }

    #[test]
    fn line28_precommits_are_not_prevotes() {
        let mut rounds = line28_rounds(&[], &[]);
        for i in 0..4 { rounds[1].msg_val_sigs[i][1] = (LINE28_V, LINE28_SIG); }
        assert!(!has_prevote_certificate(&rounds, BftHeight64(0), 2, 1, LINE28_V));
    }

    #[test]
    fn line28_unequal_weights() {
        // Total 8: f = 2, so the threshold is 5.
        let mut rounds = vec![line28_round(0, &[5, 1, 1, 1]), line28_round(1, &[5, 1, 1, 1])];
        line28_prevote(&mut rounds[1], &[1, 2, 3], LINE28_V);
        assert!(!has_prevote_certificate(&rounds, BftHeight64(0), 2, 1, LINE28_V));
        line28_prevote(&mut rounds[1], &[0], LINE28_V);
        assert!( has_prevote_certificate(&rounds, BftHeight64(0), 2, 1, LINE28_V));

        let mut rounds = vec![line28_round(1, &[4, 1, 1, 1, 1])];
        line28_prevote(&mut rounds[0], &[0], LINE28_V);
        assert!(!has_prevote_certificate(&rounds, BftHeight64(0), 2, 1, LINE28_V));
        line28_prevote(&mut rounds[0], &[1], LINE28_V);
        assert!( has_prevote_certificate(&rounds, BftHeight64(0), 2, 1, LINE28_V));
    }

    #[test]
    fn line28_nil_and_value_from_one_signer_count_once() {
        let mut rounds = line28_rounds(&[0, 1], &[]);
        for i in 0..3 { rounds[1].msg_nil_sigs[i][0] = LINE28_SIG; }
        assert!(!has_prevote_certificate(&rounds, BftHeight64(0), 2, 1, LINE28_V));
        line28_prevote(&mut rounds[1], &[2], LINE28_V);
        assert!( has_prevote_certificate(&rounds, BftHeight64(0), 2, 1, LINE28_V));
    }

    #[test]
    fn line28_inactive_roster_members_ignored() {
        // The first ROSTER_MAX_N members are active with stake 1 each; one more, inactive, carries
        // enough stake to outvote them all and has a vote slot anyway. One active vote short of the
        // quorum is no certificate, the quorum is one, whatever the cap and the round's quorum rule.
        let mut stakes = vec![1u64; ROSTER_MAX_N];
        stakes.push(1000);
        let mut rounds = vec![line28_round(1, &stakes)];
        rounds[0].msg_val_sigs.push([(LINE28_V, LINE28_SIG), (ValueId::NIL, TMSig::NIL)]);
        let active_stake = u64::try_from(ROSTER_MAX_N).expect("a roster cap fits in a u64");
        let quorum = usize::try_from(decision_threshold(active_stake, rounds[0].strict_quorum)).expect("a quorum of seats fits in a usize");
        let voters: Vec<usize> = (0..quorum - 1).collect();
        line28_prevote(&mut rounds[0], &voters, LINE28_V);
        assert!(!has_prevote_certificate(&rounds, BftHeight64(0), 2, 1, LINE28_V));
        line28_prevote(&mut rounds[0], &[quorum - 1], LINE28_V);
        assert!( has_prevote_certificate(&rounds, BftHeight64(0), 2, 1, LINE28_V));
    }

    // Wiring: a node at round 2 holding a re-proposal that cites round 1 prevotes for it through line 28,
    // using round 1's prevotes delivered without round 1's proposal, and with no current-round prevotes.
    fn line28_bft_update_prevote(cited_voters: &[usize]) -> (TMStep, (ValueId, TMSig)) {
        let keys: Vec<SigningKey> = (0..4).map(|i| SigningKey::from([i as u8 + 1; 32])).collect();
        let mut roster: Vec<SortedRosterMember> = keys.iter().enumerate().map(|(i, k)| SortedRosterMember {
            hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID(VerificationKeyBytes::from(k).into()).0),
            key_version: 0,
            pub_key: PubKeyID(VerificationKeyBytes::from(k).into()), stake: 1, cumulative_stake: i as u64 + 1 }).collect();
        let mut state = TMState::init(
            keys[0].clone(), roster[0].pub_key, 0, ROSTER_MAX_N,
            ClosureToProposeNewBlock(Arc::new(|| Box::pin(async { None }))),
            ClosureToValidateProposedBlock(Arc::new(|_| Box::pin(async { (TMStatus::Pass, TMStatusReason::None) }))),
            ClosureToPushDecidedBlock::echo(Vec::new(), VoteNamespace::NIL, false),
            ClosureToUpdatePeers(Arc::new(|_| Box::pin(async {}))),
            ClosureToAccessBft(Arc::new(|_, _| Box::pin(async {}))),
            ClosureToFetchDecidedRound(Arc::new(|_| None)),
            ClosureToWriteWal(Arc::new(|_, _| Box::pin(async { true }))),
        );
        state.round = 2;

        let proposal = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| i as u8).collect());
        let proposal_id = proposal.id_from_value(&state.hash_keys);
        for &i in cited_voters {
            let data = make_vote_sign_datas(roster[i].pub_key, false, BftHeight64(0), 1, proposal_id)[1];
            let sig = TMSig(sign_with_namespace(&keys[i], &data, &state.vote_namespace));
            assert_eq!(state.check_and_incorporate_msg(BftHeight64(0), 1, 0, proposal_id, -2, &roster, i,
                PACKET_TYPE_PREVOTE_SIGNATURES, &data, sig), MsgStatus::StoredBeforeProposal);
        }
        for chunk_i in 0..proposal.chunks_n() {
            let (data, sig) = chunk_msg(&keys[1], &state.vote_namespace, &proposal, proposal_id, 2, 1, chunk_i);
            assert_eq!(state.check_and_incorporate_msg(BftHeight64(0), 2, chunk_i, proposal_id, 1, &roster, 1,
                PACKET_TYPE_PROPOSAL_CHUNK, &data, sig), MsgStatus::Pass);
        }

        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(state.bft_update(&mut roster));
        let round_i = state.rounds_data.binary_search_by_key(&(BftHeight64(0), 2), |el| (el.height, el.round)).unwrap();
        (state.step, state.rounds_data[round_i].msg_val_sigs[0][0])
    }

    #[test]
    fn line28_bft_update_prevotes_cited_value() {
        let (step, (value_id, sig)) = line28_bft_update_prevote(&[1, 2, 3]);
        assert_eq!(step, TMStep::Prevote);
        assert!(value_id != ValueId::NIL && sig != TMSig::NIL);
    }

    #[test]
    fn line28_bft_update_without_certificate_waits() {
        let (step, (_, sig)) = line28_bft_update_prevote(&[1, 2]);
        assert_eq!(step, TMStep::Propose);
        assert_eq!(sig, TMSig::NIL);
    }

    // A network of four engines with equal stake (f = 1, threshold 3) and no sockets. Each engine is the
    // real state machine with its own key; `split_gossip` stands in for the send loop, handing one node
    // what another would send it for round 0 of height 0 and no more: the proposal chunks it holds, its
    // nil votes, and the value votes for one value, its proposal's or else the first it saw, because a
    // vote packet carries one value. A node that has decided the height serves the round from its cache,
    // chunks and precommits, as it does to a peer that is behind. Delivery is immediate and in a fixed
    // order, which the real loop is not.
    fn split_engine(keys: &[SigningKey], roster: &[SortedRosterMember], i: usize, proposes: Option<BlockValue>) -> TMState {
        let decided_roster = roster.to_vec();
        TMState::init(
            keys[i].clone(), roster[i].pub_key, 0, ROSTER_MAX_N,
            ClosureToProposeNewBlock(Arc::new(move || { let value = proposes.clone(); Box::pin(async move { value }) })),
            ClosureToValidateProposedBlock(Arc::new(|_| Box::pin(async { (TMStatus::Pass, TMStatusReason::None) }))),
            ClosureToPushDecidedBlock::echo(decided_roster.clone(), VoteNamespace::NIL, false),
            ClosureToUpdatePeers(Arc::new(|_| Box::pin(async {}))),
            ClosureToAccessBft(Arc::new(|_, _| Box::pin(async {}))),
            ClosureToFetchDecidedRound(Arc::new(|_| None)),
            ClosureToWriteWal(Arc::new(|_, _| Box::pin(async { true }))),
        )
    }

    // Keys and roster of the four finalizers, the round-0 proposer of height 0, and the other three.
    fn split_finalizers() -> (Vec<SigningKey>, Vec<SortedRosterMember>, usize, [usize; 3]) {
        let keys: Vec<SigningKey> = (0..4).map(|i| SigningKey::from([i as u8 + 1; 32])).collect();
        let roster: Vec<SortedRosterMember> = keys.iter().enumerate().map(|(i, k)| SortedRosterMember {
            hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID(VerificationKeyBytes::from(k).into()).0),
            key_version: 0,
            pub_key: PubKeyID(VerificationKeyBytes::from(k).into()), stake: 1, cumulative_stake: i as u64 + 1 }).collect();
        let proposer = TMState::proposer_from_height_round(&HashKeys::default(), &roster, ROSTER_MAX_N, BftHeight64(0), 0).0.unwrap();
        (keys, roster, proposer, [(proposer + 1) % 4, (proposer + 2) % 4, (proposer + 3) % 4])
    }

    fn split_gossip(nodes: &mut [TMState], roster: &[SortedRosterMember], from: usize, to: usize) {
        let is_round = |rd: &&RoundData| (rd.height, rd.round) == (BftHeight64(0), 0);
        let live = nodes[from].rounds_data.iter().find(is_round).cloned();
        let from_cache = live.is_none();
        let Some(rd) = live.or_else(|| nodes[from].recent_commit_round_cache.iter().find(is_round).cloned()) else { return; };
        let proposer = TMState::proposer_from_height_round(&nodes[from].hash_keys, roster, ROSTER_MAX_N, BftHeight64(0), 0).0.unwrap();

        for chunk_i in 0..rd.proposal_sigs.len() {
            if rd.proposal_sigs[chunk_i] == TMSig::NIL { continue; }
            let hdr = PacketProposalChunkHeader {
                chunk_i: chunk_i as u32, proposal_size: rd.proposal.0.len() as u32, round: 0,
                valid_round: rd.proposal_valid_round, height: BftHeight64(0), proposal_id: rd.proposal_id,
            };
            let mut data = vec![0u8; PacketProposalChunkHeader::SERIALIZED_SIZE];
            hdr.write_to(&mut data);
            let (chunk_o, chunk_size) = rd.proposal.chunk_o_size(chunk_i);
            data.extend_from_slice(&rd.proposal.0[chunk_o..chunk_o + chunk_size]);
            nodes[to].check_and_incorporate_msg(BftHeight64(0), 0, chunk_i, rd.proposal_id, rd.proposal_valid_round, roster, proposer,
                PACKET_TYPE_PROPOSAL_CHUNK, &data, rd.proposal_sigs[chunk_i]);
        }
        for is_precommit in 0..2 {
            if from_cache && is_precommit == 0 { continue; }
            let packet_value_id = if rd.proposal_id != ValueId::NIL { rd.proposal_id } else {
                rd.msg_val_sigs.iter().map(|votes| votes[is_precommit]).find(|vote| vote.1 != TMSig::NIL).map_or(ValueId::NIL, |vote| vote.0)
            };
            for voter in 0..rd.msg_val_sigs.len() {
                let (value_id, sig) = rd.msg_val_sigs[voter][is_precommit];
                let nil_sig         = rd.msg_nil_sigs[voter][is_precommit];
                for (value_id, sig) in [(value_id, sig), (ValueId::NIL, nil_sig)] {
                    if sig == TMSig::NIL || (value_id != ValueId::NIL && value_id != packet_value_id) { continue; }
                    let data = make_vote_sign_datas(roster[voter].pub_key, is_precommit != 0, BftHeight64(0), 0, value_id)[1];
                    nodes[to].check_and_incorporate_msg(BftHeight64(0), 0, 0, value_id, -2, roster, voter,
                        PACKET_TYPE_PREVOTE_SIGNATURES + is_precommit as u8, &data, sig);
                }
            }
        }
    }

    // How the round-0 proposer of height 0 comes to have signed two values, A and B.
    enum Split {
        None,
        // It sends A, which reaches two nodes, then restarts. Nothing of a round is kept across a
        // restart, so it comes back as a fresh engine with the same key and proposes B, which reaches
        // the third node first. Two nodes hold A and two hold B.
        ProposerRestarts,
        // It sends A to two nodes and B to the third, and otherwise takes part for A. Three hold A.
        ProposerGivesOneNodeAnotherValue,
    }

    // Runs the network from the start of height 0 and returns, per node, its height, round, step and
    // whether its round-0 prevote timeout started.
    //
    // After the split is set up every node hears everything, many times over. Nothing sleeps and no
    // clock is advanced. The timers are real, so a node may or may not have timed a step out by the end;
    // the tests assert only what holds either way.
    fn split_network(split: Split) -> Vec<(BftHeight64, u32, TMStep, bool)> {
        let (keys, roster, proposer, others) = split_finalizers();

        let value_a = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| i as u8).collect());
        let value_b = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| (i as u8).wrapping_add(1)).collect());

        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let mut rosters: Vec<Vec<SortedRosterMember>> = vec![roster.clone(); 4];
        let mut nodes: Vec<TMState> = (0..4).map(|i| {
            let mut node = split_engine(&keys, &roster, i, if i == proposer { Some(value_a.clone()) } else { None });
            rt.block_on(node.start_round(&roster, Instant::now(), 0));
            node
        }).collect();

        match split {
            Split::None => {}
            Split::ProposerRestarts => {
                split_gossip(&mut nodes, &roster, proposer, others[0]);
                split_gossip(&mut nodes, &roster, proposer, others[1]);
                nodes[proposer] = split_engine(&keys, &roster, proposer, Some(value_b.clone()));
                rt.block_on(nodes[proposer].start_round(&roster, Instant::now(), 0));
                split_gossip(&mut nodes, &roster, proposer, others[2]);
            }
            Split::ProposerGivesOneNodeAnotherValue => {
                split_gossip(&mut nodes, &roster, proposer, others[0]);
                split_gossip(&mut nodes, &roster, proposer, others[1]);
                let id_b = value_b.id_from_value(&nodes[proposer].hash_keys);
                for chunk_i in 0..value_b.chunks_n() {
                    let (data, sig) = chunk_msg(&keys[proposer], &nodes[proposer].vote_namespace, &value_b, id_b, 0, -1, chunk_i);
                    assert_eq!(nodes[others[2]].check_and_incorporate_msg(BftHeight64(0), 0, chunk_i, id_b, -1, &roster, proposer,
                        PACKET_TYPE_PROPOSAL_CHUNK, &data, sig), MsgStatus::Pass);
                }
            }
        }

        // A proposer that set out to split the network does not listen to its own second value. Its
        // engine would: handed B back, it drops A and its own votes with it.
        let deaf = match split { Split::ProposerGivesOneNodeAnotherValue => Some((others[2], proposer)), _ => None };

        for _ in 0..16 {
            for i in 0..4 { rt.block_on(nodes[i].bft_update(&mut rosters[i])); }
            for from in 0..4 { for to in 0..4 {
                if from != to && Some((from, to)) != deaf { split_gossip(&mut nodes, &roster, from, to); }
            } }
        }

        nodes.iter().map(|node| {
            let prevote_timeout_started = node.rounds_data.iter()
                .find(|rd| (rd.height, rd.round) == (BftHeight64(0), 0)).is_some_and(|rd| rd.timeout_triggered[0]);
            (node.height, node.round, node.step, prevote_timeout_started)
        }).collect()
    }

    #[test]
    fn split_network_with_one_proposal_decides() {
        for (i, (height, ..)) in split_network(Split::None).into_iter().enumerate() {
            assert_eq!(height, BftHeight64(1), "node {i} did not decide height 0");
        }
    }

    // Line 34 is "2f+1 PREVOTE for anything". A node that drops prevotes for a value it did not accept
    // never counts that many when the finalizers split two and two over two values from one proposer.
    // With no prevote timeout nothing moves a node out of the prevote step, so the height never ends.
    //
    // The restarted proposer is left out. Peers hand it both of its own values in turn and it drops what
    // it holds, votes included, each time, so it never keeps 2f+1 in view; the other three time out and
    // it follows them into the next round by line 47 or 55.
    #[test]
    fn line34_two_and_two_over_a_restarted_proposers_values_starts_the_prevote_timeout() {
        let (_, _, proposer, _) = split_finalizers();
        let nodes = split_network(Split::ProposerRestarts);
        for (i, &(height, round, step, prevote_timeout_started)) in nodes.iter().enumerate() {
            if i == proposer { continue; }
            assert!(height > BftHeight64(0) || round > 0 || prevote_timeout_started,
                "node {i} is at height {height} round {round} in {step:?} with no prevote timeout, so nothing will move it; all nodes: {nodes:?}");
        }
    }

    // A finalizer can sign two prevotes in a round, by restarting or on purpose. A node holding the
    // proposal counts that finalizer for it in whatever order the two arrive, and whether or not the
    // first came before the proposal: nodes that heard them in different orders must agree on a 2f+1,
    // or one locks a value the others can never prevote.
    #[test]
    fn line36_vote_for_the_held_proposal_counts_whatever_else_its_signer_voted() {
        let (keys, roster, proposer, others) = split_finalizers();
        let (me, with_me, twice) = (others[2], others[1], others[0]);
        let value = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| i as u8).collect());
        let other_id = ValueId([9; 32]);

        for (other_first, other_before_proposal) in [(false, false), (true, false), (true, true)] {
            let mut node = split_engine(&keys, &roster, me, None);
            node.insert_round(0, 0, &roster);
            let id = value.id_from_value(&node.hash_keys);
            let prevote = |node: &mut TMState, i: usize, value_id: ValueId| {
                let data = make_vote_sign_datas(roster[i].pub_key, false, BftHeight64(0), 0, value_id)[1];
                let sig = TMSig(sign_with_namespace(&keys[i], &data, &node.vote_namespace));
                node.check_and_incorporate_msg(BftHeight64(0), 0, 0, value_id, -2, &roster, i, PACKET_TYPE_PREVOTE_SIGNATURES, &data, sig);
            };

            if other_first && other_before_proposal { prevote(&mut node, twice, other_id); }
            for chunk_i in 0..value.chunks_n() {
                let (data, sig) = chunk_msg(&keys[proposer], &node.vote_namespace, &value, id, 0, -1, chunk_i);
                node.check_and_incorporate_msg(BftHeight64(0), 0, chunk_i, id, -1, &roster, proposer, PACKET_TYPE_PROPOSAL_CHUNK, &data, sig);
            }
            if other_first && !other_before_proposal { prevote(&mut node, twice, other_id); }
            prevote(&mut node, twice, id);
            if !other_first { prevote(&mut node, twice, other_id); }
            prevote(&mut node, with_me, id);
            tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(node.bft_update(&mut roster.clone()));

            let rd = &node.rounds_data[0];
            let case = format!("other vote first: {other_first}, before the proposal: {other_before_proposal}");
            assert_eq!(rd.msg_val_sigs[twice][0].0, id, "{case}");
            assert_eq!(rd.other_vote(twice, 0).0, other_id, "its other vote is kept beside it; {case}");
            assert_eq!(rd.stake_voting_for(0, other_id), 1, "{case}");
            assert_eq!((rd.counts.yes_prevotes, rd.counts.prevotes), (3, 3), "{case}");
        }
    }

    // Line 49 decides on the proposal plus 2f+1 precommits for it. A proposer can give 2f+1 finalizers,
    // itself among them, one value and the rest another. The 2f+1 decide. A node that holds the other
    // value and refuses the decided one as a second proposal can never decide that height, from the
    // round or from catch-up, and the proposer then only has to stop voting for the remaining 2f to be
    // short of a quorum for good.
    #[test]
    fn line49_node_given_another_value_decides_what_the_rest_decided() {
        let nodes = split_network(Split::ProposerGivesOneNodeAnotherValue);
        for (i, &(height, ..)) in nodes.iter().enumerate() {
            assert_eq!(height, BftHeight64(1), "node {i} did not decide height 0; all nodes: {nodes:?}");
        }
    }

    fn split_vote(node: &mut TMState, keys: &[SigningKey], roster: &[SortedRosterMember], i: usize, is_precommit: bool, value_id: ValueId) -> MsgStatus {
        let data = make_vote_sign_datas(roster[i].pub_key, is_precommit, BftHeight64(0), 0, value_id)[1];
        let sig = TMSig(sign_with_namespace(&keys[i], &data, &node.vote_namespace));
        node.check_and_incorporate_msg(BftHeight64(0), 0, 0, value_id, -2, roster, i, PACKET_TYPE_PREVOTE_SIGNATURES + is_precommit as u8, &data, sig)
    }

    // Hands `node` every chunk of `value` as the round-0 proposer signed it, under the id `as_id`.
    fn split_chunks(node: &mut TMState, keys: &[SigningKey], roster: &[SortedRosterMember], proposer: usize, value: &BlockValue, as_id: ValueId, only: Option<usize>) {
        for chunk_i in 0..value.chunks_n() {
            if only.is_some_and(|only| only != chunk_i) { continue; }
            let (data, sig) = chunk_msg(&keys[proposer], &node.vote_namespace, value, as_id, 0, -1, chunk_i);
            node.check_and_incorporate_msg(BftHeight64(0), 0, chunk_i, as_id, -1, roster, proposer, PACKET_TYPE_PROPOSAL_CHUNK, &data, sig);
        }
    }

    // The decision of the other three used a precommit from a finalizer that also precommitted the value
    // this node holds, and that one reached this node first. It still counts toward what was decided.
    #[test]
    fn line49_decided_value_counts_a_finalizer_that_also_precommitted_ours() {
        let (keys, roster, proposer, others) = split_finalizers();
        let me = others[2];
        let value_a = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| i as u8).collect());
        let value_b = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| (i as u8).wrapping_add(1)).collect());

        let mut node = split_engine(&keys, &roster, me, None);
        node.insert_round(0, 0, &roster);
        let (id_a, id_b) = (value_a.id_from_value(&node.hash_keys), value_b.id_from_value(&node.hash_keys));
        split_chunks(&mut node, &keys, &roster, proposer, &value_b, id_b, None);

        split_vote(&mut node, &keys, &roster, proposer, true, id_b);
        split_vote(&mut node, &keys, &roster, proposer, true, id_a);
        split_vote(&mut node, &keys, &roster, others[0], true, id_a);
        assert_eq!(node.rounds_data[0].proposal_id, id_b);
        split_vote(&mut node, &keys, &roster, others[1], true, id_a);
        assert_eq!(node.rounds_data[0].proposal_id, id_a, "three of four precommitted A");
        assert_eq!(node.rounds_data[0].counts.yes_precommits, 3);

        // B is no longer taken, nor is a third value with fewer precommits.
        split_chunks(&mut node, &keys, &roster, proposer, &value_b, id_b, None);
        split_vote(&mut node, &keys, &roster, others[0], true, ValueId([9; 32]));
        assert_eq!(node.rounds_data[0].proposal_id, id_a);

        split_chunks(&mut node, &keys, &roster, proposer, &value_a, id_a, None);
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(node.bft_update(&mut roster.clone()));
        assert_eq!(node.height, BftHeight64(1));
    }

    // The precommits for the decided value can reach a node before any proposal does, a node that was
    // behind for one. Being handed the other value next must not leave it holding that.
    #[test]
    fn line49_precommits_that_came_before_any_proposal_still_decide() {
        let (keys, roster, proposer, others) = split_finalizers();
        let value_a = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| i as u8).collect());
        let value_b = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| (i as u8).wrapping_add(1)).collect());

        let mut node = split_engine(&keys, &roster, others[2], None);
        node.insert_round(0, 0, &roster);
        let (id_a, id_b) = (value_a.id_from_value(&node.hash_keys), value_b.id_from_value(&node.hash_keys));
        for i in [proposer, others[0], others[1]] { split_vote(&mut node, &keys, &roster, i, true, id_a); }
        split_chunks(&mut node, &keys, &roster, proposer, &value_b, id_b, Some(0));
        assert_eq!(node.rounds_data[0].proposal_id, id_a);

        split_chunks(&mut node, &keys, &roster, proposer, &value_a, id_a, None);
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(node.bft_update(&mut roster.clone()));
        assert_eq!(node.height, BftHeight64(1));
    }

    const MISSING_BLOCK: zcash_primitives::block::BlockHash = zcash_primitives::block::BlockHash([7; 32]);

    // An engine of `split_finalizers` whose validation fails for want of `MISSING_BLOCK` until
    // `has_block` is set, then passes. `asks` counts the times it is asked.
    fn split_engine_missing_block(keys: &[SigningKey], roster: &[SortedRosterMember], i: usize)
        -> (TMState, Arc<std::sync::atomic::AtomicBool>, Arc<std::sync::atomic::AtomicUsize>)
    {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let (has_block, asks) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
        let (has, n) = (has_block.clone(), asks.clone());
        let mut node = split_engine(keys, roster, i, None);
        node.validate_closure = ClosureToValidateProposedBlock(Arc::new(move |_| {
            n.fetch_add(1, Ordering::SeqCst);
            let answer = if has.load(Ordering::SeqCst) { (TMStatus::Pass, TMStatusReason::None) }
                         else { (TMStatus::Fail, TMStatusReason::NeedsBlock { hash: MISSING_BLOCK }) };
            Box::pin(async move { answer })
        }));
        node.insert_round(0, 0, &roster);
        (node, has_block, asks)
    }

    // Line 49: a node holding the proposal and 2f+1 precommits for it, but not a block validation
    // reads, does not decide. Its Fail is not final: it asks again on every pass, once a pass, and
    // decides on the first pass after the block arrives.
    #[test]
    fn line49_a_fail_for_a_missing_block_decides_once_the_block_arrives() {
        use std::sync::atomic::Ordering;
        let (keys, roster, proposer, others) = split_finalizers();
        let value = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| i as u8).collect());
        let (mut node, has_block, asks) = split_engine_missing_block(&keys, &roster, others[2]);
        let id = value.id_from_value(&node.hash_keys);
        split_chunks(&mut node, &keys, &roster, proposer, &value, id, None);
        for i in [proposer, others[0], others[1]] { split_vote(&mut node, &keys, &roster, i, true, id); }
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();

        for pass in 1..=3 {
            rt.block_on(node.bft_update(&mut roster.clone()));
            assert_eq!(node.height, BftHeight64(0), "pass {pass}");
            assert_eq!(node.rounds_data[0].proposal_checked_validity,
                       (TMStatus::Fail, TMStatusReason::NeedsBlock { hash: MISSING_BLOCK }), "pass {pass}");
            assert_eq!(asks.load(Ordering::SeqCst), pass, "asked once on each pass");
        }

        has_block.store(true, Ordering::SeqCst);
        rt.block_on(node.bft_update(&mut roster.clone()));
        assert_eq!(node.height, BftHeight64(1));
    }

    // Line 36: a node that prevoted nil for want of a block, and is still in the prevote step, locks
    // and precommits the value once the block arrives and the value has 2f+1 prevotes.
    #[test]
    fn line36_a_node_that_prevoted_nil_for_a_missing_block_precommits_once_it_arrives() {
        use std::sync::atomic::Ordering;
        let (keys, roster, proposer, others) = split_finalizers();
        let me = others[2];
        let value = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| i as u8).collect());
        let (mut node, has_block, asks) = split_engine_missing_block(&keys, &roster, me);
        let id = value.id_from_value(&node.hash_keys);
        split_chunks(&mut node, &keys, &roster, proposer, &value, id, None);
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();

        // Line 22 prevotes nil at once: no waiting for the propose timeout.
        assert_eq!(node.step, TMStep::Propose);
        rt.block_on(node.bft_update(&mut roster.clone()));
        assert_eq!(node.step, TMStep::Prevote);
        assert_ne!(node.rounds_data[0].msg_nil_sigs[me][0], TMSig::NIL, "prevoted nil");
        assert_eq!(asks.load(Ordering::SeqCst), 1);

        for i in [proposer, others[0], others[1]] { split_vote(&mut node, &keys, &roster, i, false, id); }
        rt.block_on(node.bft_update(&mut roster.clone()));
        assert_eq!(node.step, TMStep::Prevote, "line 36 needs Pass");
        assert_eq!(node.rounds_data[0].msg_val_sigs[me][1].1, TMSig::NIL);
        assert_eq!(asks.load(Ordering::SeqCst), 2);

        has_block.store(true, Ordering::SeqCst);
        rt.block_on(node.bft_update(&mut roster.clone()));
        assert_eq!(node.step, TMStep::Precommit);
        assert_eq!(node.rounds_data[0].msg_val_sigs[me][1].0, id, "precommitted the value");
        assert_eq!(node.locked_value_round, (Some(value.clone()), 0), "locked it");
        assert_eq!(node.valid_value_round, (Some(value), 0));
        assert_eq!(asks.load(Ordering::SeqCst), 3);

        // Pass is final: later passes do not ask again.
        rt.block_on(node.bft_update(&mut roster.clone()));
        assert_eq!(asks.load(Ordering::SeqCst), 3);
    }

    // A node that has the whole decided value keeps it: a chunk the proposer signed with other bytes
    // under the same id is not part of the value.
    #[test]
    fn line49_a_conflicting_chunk_does_not_cost_a_node_the_decided_value_it_has() {
        let (keys, roster, proposer, others) = split_finalizers();
        let value   = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| i as u8).collect());
        let garbage = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| (i as u8).wrapping_mul(3)).collect());

        let mut node = split_engine(&keys, &roster, others[2], None);
        node.insert_round(0, 0, &roster);
        let id = value.id_from_value(&node.hash_keys);
        split_chunks(&mut node, &keys, &roster, proposer, &value, id, None);
        for i in [proposer, others[0], others[1]] { split_vote(&mut node, &keys, &roster, i, true, id); }
        split_chunks(&mut node, &keys, &roster, proposer, &garbage, id, Some(1));
        assert!(node.rounds_data[0].has_full_proposal());

        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(node.bft_update(&mut roster.clone()));
        assert_eq!(node.height, BftHeight64(1));
    }

    // The proposer can sign wrong bytes under the id of the value that was decided. Whether they arrive
    // before or after the precommits, they cost a retry and no more: the bytes of a decided value are
    // whatever hashes to its id.
    #[test]
    fn line49_wrong_bytes_under_a_decided_id_do_not_condemn_it() {
        let (keys, roster, proposer, others) = split_finalizers();
        let me = others[2];
        let value   = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| i as u8).collect());
        let garbage = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| (i as u8).wrapping_mul(3)).collect());

        for garbage_completes_first in [false, true] {
            let mut node = split_engine(&keys, &roster, me, None);
            node.insert_round(0, 0, &roster);
            let id = value.id_from_value(&node.hash_keys);

            split_chunks(&mut node, &keys, &roster, proposer, &garbage, id, Some(1));
            if garbage_completes_first {
                // The whole thing arrives and does not hash to its id, before anyone has precommitted.
                split_chunks(&mut node, &keys, &roster, proposer, &value, id, Some(0));
                assert!(node.rounds_data[0].proposal_is_faulty);
            }
            for i in [proposer, others[0], others[1]] { split_vote(&mut node, &keys, &roster, i, true, id); }

            // Peers keep sending the real value; two rounds of it are enough.
            split_chunks(&mut node, &keys, &roster, proposer, &value, id, None);
            split_chunks(&mut node, &keys, &roster, proposer, &value, id, None);
            tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(node.bft_update(&mut roster.clone()));
            assert_eq!(node.height, BftHeight64(1), "garbage completes first: {garbage_completes_first}");
        }
    }

    // The other order: the real bytes are whole and stored, then the conflicting chunk flags them, then
    // the precommits come. Every real chunk after that is a repeat, so nothing on the chunk path can
    // clear the flag; the node still decides the value it holds.
    #[test]
    fn line49_wrong_bytes_before_the_certificate_do_not_condemn_correct_bytes() {
        let (keys, roster, proposer, others) = split_finalizers();
        let me = others[2];
        let value   = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| i as u8).collect());
        let garbage = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| (i as u8).wrapping_mul(3)).collect());

        let mut node = split_engine(&keys, &roster, me, None);
        node.insert_round(0, 0, &roster);
        let id = value.id_from_value(&node.hash_keys);

        split_chunks(&mut node, &keys, &roster, proposer, &value, id, None);
        split_chunks(&mut node, &keys, &roster, proposer, &garbage, id, Some(1));
        assert!(node.rounds_data[0].has_full_proposal() && node.rounds_data[0].proposal_is_faulty);
        for i in [proposer, others[0], others[1]] { split_vote(&mut node, &keys, &roster, i, true, id); }

        split_chunks(&mut node, &keys, &roster, proposer, &value, id, None);
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(node.bft_update(&mut roster.clone()));
        assert_eq!(node.height, BftHeight64(1));
    }

    // A chunk's header says how big the value is and which chunk this is. Neither is believed past the
    // limit: the size is allocated on sight.
    #[test]
    fn proposal_chunk_header_cannot_name_an_arbitrary_size_or_index() {
        let (keys, roster, proposer, others) = split_finalizers();
        let mut node = split_engine(&keys, &roster, others[2], None);
        node.insert_round(0, 0, &roster);
        let id = ValueId([7; 32]);

        for (proposal_size, chunk_i) in [(PROPOSAL_MAX_SIZE as u32 + 1, 0), (u32::MAX, 0), (0, 0), (PROPOSAL_CHUNK_DATA_SIZE as u32, 1)] {
            let hdr = PacketProposalChunkHeader { chunk_i, proposal_size, round: 0, valid_round: -1, height: BftHeight64(0), proposal_id: id };
            let mut data = vec![0u8; PacketProposalChunkHeader::SERIALIZED_SIZE];
            hdr.write_to(&mut data);
            data.extend_from_slice(&[0u8; PROPOSAL_CHUNK_DATA_SIZE]);
            let sig = TMSig(sign_with_namespace(&keys[proposer], &data, &node.vote_namespace));
            assert_eq!(node.check_and_incorporate_msg(BftHeight64(0), 0, chunk_i as usize, id, -1, &roster, proposer,
                PACKET_TYPE_PROPOSAL_CHUNK, &data, sig), MsgStatus::Fail, "size {proposal_size}, chunk {chunk_i}");
            assert!(node.rounds_data[0].proposal.0.is_empty(), "size {proposal_size}, chunk {chunk_i}");
        }
    }

    // The signed bytes of a vote are the ones `zcash_primitives::bft::Vote` lays out, the round's top
    // bit marking a precommit, for any round a peer can write.
    #[test]
    fn vote_sign_data_matches_the_canonical_vote_encoding() {
        let pub_key  = PubKeyID([4; 32]);
        let value_id = ValueId([6; 32]);
        for round in [0u32, 7, 0x7fff_ffff, 0x8000_0007, u32::MAX] {
            let canonical = zcash_primitives::bft::Vote {
                validator_address: pub_key,
                value:             zcash_primitives::bft::TFCHash::from(value_id),
                height:            BftHeight64(11),
                typ:               true,
                // Same 32 bits; `to_bytes` keeps the low 31 and sets the top one for a precommit.
                round:             round as i32,
            };
            assert_eq!(make_vote_sign_datas(pub_key, true, BftHeight64(11), round, value_id)[1], canonical.to_bytes(), "precommit round {round:#x}");
            if round < 0x8000_0000 {
                let canonical = zcash_primitives::bft::Vote { typ: false, ..canonical };
                assert_eq!(make_vote_sign_datas(pub_key, false, BftHeight64(11), round, value_id)[1], canonical.to_bytes(), "prevote round {round:#x}");
            }
        }
    }

    // The strict quorum is above two thirds of the stake for every roster size, and is the least
    // stake that is. 2f+1 is not, whenever the stake is not 3f+1.
    #[test]
    fn strict_quorum_is_the_least_stake_above_two_thirds_and_2f_plus_1_is_not() {
        for n in 1..=200u64 {
            let strict = decision_threshold(n, true);
            assert!(3 * strict > 2 * n, "n = {n}: {strict} is not above two thirds");
            assert!(3 * (strict - 1) <= 2 * n, "n = {n}: {strict} is not the least stake above two thirds");
            assert!(strict <= n, "n = {n}: {strict} is more than the whole stake");
            if n % 3 == 1 {
                assert_eq!(decision_threshold(n, false), strict, "n = {n} = 3f+1, where the two agree");
            }
        }
        for n in [5u64, 6, 8, 9, 11, 12] {
            let old = decision_threshold(n, false);
            assert!(3 * old <= 2 * n, "n = {n}: 2f+1 = {old} was expected to be at or below two thirds");
        }
        assert_eq!((decision_threshold(12, false), decision_threshold(12, true)), (7, 9), "the twelve equal seats");
        assert_eq!(decision_threshold(u64::MAX, true), u64::MAX / 3 * 2 + 1, "no overflow");
        assert_eq!(decision_threshold(0, true), 0);
    }

    // Five finalizers of equal stake. The round-0 proposer signs two values, A and B, and precommits
    // both; two of the others precommit A and two precommit B, each pair having seen only its own
    // value. Returns what the node holding A and the node holding B each decided, if anything.
    fn equivocation_decisions(strict_quorum: bool) -> [Option<ValueId>; 2] {
        let keys: Vec<SigningKey> = (0..5).map(|i| SigningKey::from([i as u8 + 1; 32])).collect();
        let roster: Vec<SortedRosterMember> = keys.iter().enumerate().map(|(i, k)| SortedRosterMember {
            hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID(VerificationKeyBytes::from(k).into()).0),
            key_version: 0,
            pub_key: PubKeyID(VerificationKeyBytes::from(k).into()), stake: 1, cumulative_stake: i as u64 + 1 }).collect();
        let proposer = TMState::proposer_from_height_round(&HashKeys::default(), &roster, ROSTER_MAX_N, BftHeight64(0), 0).0.unwrap();
        let others: Vec<usize> = (1..5).map(|o| (proposer + o) % 5).collect();
        let value_a = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| i as u8).collect());
        let value_b = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| (i as u8).wrapping_add(1)).collect());

        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        [(&value_a, [others[0], others[1]]), (&value_b, [others[2], others[3]])].map(|(value, side)| {
            let mut node = split_engine(&keys, &roster, side[0], None);
            node.strict_quorum = strict_quorum;
            node.insert_round(0, 0, &roster);
            let id = value.id_from_value(&node.hash_keys);
            split_chunks(&mut node, &keys, &roster, proposer, value, id, None);
            for i in [proposer, side[0], side[1]] { split_vote(&mut node, &keys, &roster, i, true, id); }
            rt.block_on(node.bft_update(&mut roster.clone()));
            if node.height == BftHeight64(1) { node.recent_commit_round_cache.last().map(|rd| rd.proposal_id) } else { None }
        })
    }

    // With five equal stakes 2f+1 is 3, so one equivocating finalizer and two honest ones on each
    // side certify both values: two nodes decide different blocks at one height. The strict quorum
    // is 4, which no value reaches without an honest finalizer from the other side.
    #[test]
    fn one_equivocator_of_five_cannot_certify_two_values_under_the_strict_quorum() {
        let [a, b] = equivocation_decisions(false);
        assert!(a.is_some() && b.is_some() && a != b, "2f+1 lets both values be decided: {a:?} and {b:?}");

        let decided = equivocation_decisions(true);
        let mut values: Vec<ValueId> = decided.iter().flatten().copied().collect();
        values.dedup();
        assert!(values.len() <= 1, "the strict quorum certified two values: {decided:?}");
        assert_eq!(decided, [None, None], "three of five is not a strict quorum");
    }

    // Two engines at the first height after the vote namespace flips, one upgraded and one not. Four
    // finalizers of equal stake precommit the same value, two signing under each namespace. Each
    // engine counts only the two signed under its own, so neither decides on a quorum that mixes the
    // two; with all four under the upgraded namespace the upgraded engine decides.
    #[test]
    fn engines_either_side_of_the_namespace_flip_do_not_count_each_others_votes() {
        let (keys, roster, proposer, others) = split_finalizers();
        let value = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| i as u8).collect());
        let (old_namespace, new_namespace) = (VoteNamespace::NIL, VoteNamespace([0x46; 32]));
        let upgraded = [proposer, others[0]];

        // The height the engine reaches, and the precommit stake it counted at height 0.
        let run = |namespace: VoteNamespace, strict_quorum: bool, signers: &[(VoteNamespace, usize)]| -> (u64, u64) {
            let mut node = split_engine(&keys, &roster, others[2], None);
            node.vote_namespace = namespace;
            node.strict_quorum = strict_quorum;
            node.insert_round(0, 0, &roster);
            let id = value.id_from_value(&node.hash_keys);
            split_chunks(&mut node, &keys, &roster, proposer, &value, id, None);
            for &(signed_under, i) in signers {
                let data = make_vote_sign_datas(roster[i].pub_key, true, BftHeight64(0), 0, id)[1];
                let sig = TMSig(sign_with_namespace(&keys[i], &data, &signed_under));
                node.check_and_incorporate_msg(BftHeight64(0), 0, 0, id, -2, &roster, i, PACKET_TYPE_PRECOMMIT_SIGNATURES, &data, sig);
            }
            tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(node.bft_update(&mut roster.clone()));
            let round = node.rounds_data.iter().chain(&node.recent_commit_round_cache).find(|rd| (rd.height, rd.round) == (BftHeight64(0), 0));
            (node.height.0, round.map_or(0, |rd| rd.counts.precommits))
        };
        let mixed: Vec<(VoteNamespace, usize)> = (0..4).map(|i| (if upgraded.contains(&i) { new_namespace } else { old_namespace }, i)).collect();
        assert_eq!(run(new_namespace, true, &mixed), (0, 2), "the upgraded engine counts only the upgraded finalizers");
        assert_eq!(run(old_namespace, false, &mixed), (0, 2), "the old engine counts only the old finalizers");
        let all_upgraded: Vec<(VoteNamespace, usize)> = (0..4).map(|i| (new_namespace, i)).collect();
        assert_eq!(run(new_namespace, true, &all_upgraded), (1, 4), "a quorum under its own namespace decides");
    }

    // Hands `to` the vote finalizer `i` signs for `value_id` at height 0, `round`.
    fn vote_from(to: &mut TMState, keys: &[SigningKey], roster: &[SortedRosterMember], i: usize, is_precommit: bool, round: u32, value_id: ValueId) {
        let data = make_vote_sign_datas(roster[i].pub_key, is_precommit, BftHeight64(0), round, value_id)[1];
        let sig = TMSig(sign_with_namespace(&keys[i], &data, &to.vote_namespace));
        to.check_and_incorporate_msg(BftHeight64(0), round, 0, value_id, -2, roster, i, PACKET_TYPE_PREVOTE_SIGNATURES + is_precommit as u8, &data, sig);
    }

    // A round keeps one timeout. Line 47 (2f+1 precommits of any kind) schedules the precommit timeout,
    // which ends the round, and has no step condition, so it can come first: a node still waiting for
    // the proposal, whose prevotes have not all arrived, counts 2f+1 precommits. When the proposal and
    // the prevotes then arrive, line 34 schedules the prevote timeout in the same slot and the precommit
    // timeout is gone. Line 44 or the prevote timeout moves the node to the precommit step, the prevote
    // timeout then does nothing, and line 47 does not run twice. The node never leaves the round on its
    // own; only a decision or f+1 of a later round (line 55) can move it.
    #[test]
    fn a_precommit_timeout_scheduled_before_the_prevote_timeout_still_ends_the_round() {
        let (keys, roster, proposer, others) = split_finalizers();
        let me = others[2];
        let value = BlockValue((0..2 * PROPOSAL_CHUNK_DATA_SIZE).map(|i| i as u8).collect());
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let mut node = split_engine(&keys, &roster, me, None);
        let mut node_roster = roster.clone();
        rt.block_on(node.start_round(&roster, Instant::now(), 0));
        let id = value.id_from_value(&node.hash_keys);

        // 2f+1 nil precommits, before the proposal and before 2f+1 prevotes.
        for i in [proposer, others[0], others[1]] { vote_from(&mut node, &keys, &roster, i, true, 0, ValueId::NIL); }
        rt.block_on(node.bft_update(&mut node_roster));
        assert!(node.rounds_data[0].timeout_triggered[1], "line 47 scheduled the precommit timeout");
        assert_eq!(node.step, TMStep::Propose);

        // Then the proposal and the nil prevotes of the other three.
        split_chunks(&mut node, &keys, &roster, proposer, &value, id, None);
        for i in [proposer, others[0], others[1]] { vote_from(&mut node, &keys, &roster, i, false, 0, ValueId::NIL); }
        rt.block_on(node.bft_update(&mut node_roster));
        assert_eq!(node.step, TMStep::Precommit, "line 44 precommitted nil");

        // Every round-0 timeout has expired.
        std::thread::sleep(zebra_debug_time::real_duration(std::time::Duration::from_millis(1200)));
        rt.block_on(node.bft_update(&mut node_roster));
        assert_eq!((node.height, node.round), (BftHeight64(0), 1), "the node is still in round 0 with no timeout left to fire: {:?}", node.rounds_data[0].active_timeout);
    }

    // Round 0 of height 0 always ends once 2f+1 precommits reach the node, whatever else arrives and in
    // whatever order. Each case draws a roster (size, stakes), the node (the proposer or not) and its
    // quorum rule, then hands the node a shuffled stream of proposal chunks, prevotes and precommits
    // from the others, each for the proposal, nil, or another value, some withheld and some repeated,
    // with updates and elapsed timeouts in between. A timeout elapses by setting its time to now, so no
    // case sleeps. After every update, a round whose precommit timeout was scheduled must still hold it:
    // the round keeps one timeout, and only the precommit timeout ends the round. At the end every
    // timeout elapses in turn, and the node must leave round 0 whenever the precommits it was handed
    // carried 2f+1 of the stake.
    //
    // Each case also draws how the host answers the vote check: yes every time, no every time, or
    // a fresh coin each time it is asked. Whatever it answers, the round still ends as above, and
    // the node decides on 2f+1 precommits without a yes. After every update the node has signed no
    // more votes for a value than it got yes answers since the last one, holds a lock only with a
    // precommit for a value, and holds a valid value only after a yes.
    //
    // Every run draws a fresh seed (set CROSSLINK_FUZZ_SEED to replay one).
    #[test]
    fn a_round_with_2f_plus_1_precommits_always_ends_whatever_order_its_messages_arrive_in() {
        use rand::seq::SliceRandom;
        #[derive(Clone, Copy, Debug)]
        enum Event { Chunk(usize), Vote(usize, bool, ValueId), Update, Elapse }
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum VoteCheck { Yes, No, Coin }

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let (mut precommit_timeout_first, mut decided, mut moved_on, mut stuck_allowed) = (0, 0, 0, 0);
        let (mut withheld, mut voted_after_withholding, mut decided_without_a_yes, mut precommit_withheld) = (0, 0, 0, 0);

        for _ in 0..1000 {
            let n = rng.random_range(1..=7);
            let mut stakes: Vec<u64> = (0..n).map(|_| if rng.random_bool(0.5) { 1 } else { rng.random_range(1..=1000) }).collect();
            stakes.sort_unstable_by(|a, b| b.cmp(a));
            let keys: Vec<SigningKey> = (0..n).map(|_| { let mut s = [0u8; 32]; rng.fill_bytes(&mut s); SigningKey::from(s) }).collect();
            let mut cumulative_stake = 0;
            let roster: Vec<SortedRosterMember> = (0..n).map(|i| {
                cumulative_stake += stakes[i];
                SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID(VerificationKeyBytes::from(&keys[i]).into()).0), key_version: 0, pub_key: PubKeyID(VerificationKeyBytes::from(&keys[i]).into()), stake: stakes[i], cumulative_stake }
            }).collect();
            let total: u64 = stakes.iter().sum();
            let strict_quorum = rng.random_bool(0.5);
            let threshold = if TMState::f_from_n(total) == 0 { total } else { decision_threshold(total, strict_quorum) };
            let proposer = TMState::proposer_from_height_round(&HashKeys::default(), &roster, ROSTER_MAX_N, BftHeight64(0), 0).0.unwrap();
            let me = rng.random_range(0..n);

            let mut value = BlockValue(vec![0; rng.random_range(1..=3 * PROPOSAL_CHUNK_DATA_SIZE)]);
            rng.fill_bytes(&mut value.0);
            let mut node = split_engine(&keys, &roster, me, (me == proposer).then(|| value.clone()));
            node.strict_quorum = strict_quorum;
            let vote_check = *[VoteCheck::Yes, VoteCheck::No, VoteCheck::Coin].choose(&mut rng).unwrap();
            // The coin, then how many times the host answered yes and no.
            let answers = Arc::new(Mutex::new((ChaCha20Rng::seed_from_u64(rng.next_u64()), 0usize, 0usize)));
            node.check_vote_closure = ClosureToCheckVote(Arc::new({
                let answers = Arc::clone(&answers);
                move |_| {
                    let mut answers = answers.lock().unwrap();
                    let yes = match vote_check { VoteCheck::Yes => true, VoteCheck::No => false, VoteCheck::Coin => answers.0.random_bool(0.5) };
                    if yes { answers.1 += 1; } else { answers.2 += 1; }
                    Box::pin(async move { yes })
                }
            }));
            let mut node_roster = roster.clone();
            let id = value.id_from_value(&node.hash_keys);
            let mut other = [0u8; 32];
            rng.fill_bytes(&mut other);
            let other = ValueId(other);

            let mut events = Vec::new();
            if me != proposer {
                for chunk_i in 0..value.chunks_n() { if rng.random_bool(0.85) { events.push(Event::Chunk(chunk_i)); } }
            }
            let mut precommitted_stake = 0;
            for i in (0..n).filter(|&i| i != me) {
                for is_precommit in [false, true] {
                    if !rng.random_bool(if is_precommit { 0.9 } else { 0.75 }) { continue; }
                    let vote = *[id, ValueId::NIL, other].choose(&mut rng).unwrap();
                    events.push(Event::Vote(i, is_precommit, vote));
                    if is_precommit { precommitted_stake += stakes[i]; }
                }
            }
            for _ in 0..rng.random_range(0..=3) { if let Some(&e) = events.choose(&mut rng) { events.push(e); } }
            for _ in 0..rng.random_range(0..=events.len()) { events.push(Event::Update); }
            for _ in 0..rng.random_range(0..=2) { events.push(Event::Elapse); }
            events.shuffle(&mut rng);
            // The order that lost the precommit timeout: the precommits first, then the rest.
            if rng.random_bool(0.4) { events.sort_by_key(|e| !matches!(e, Event::Vote(_, true, _))); }

            let case = format!("seed {seed}: {n} members with stakes {stakes:?}, node {me}, proposer {proposer}, strict quorum {strict_quorum}, vote check {vote_check:?}, events {events:?}");

            let elapse = |node: &mut TMState| {
                let current = (node.height, node.round);
                if let Some(rd) = node.rounds_data.iter_mut().find(|rd| (rd.height, rd.round) == current) {
                    if let Some(timeout) = &mut rd.active_timeout { timeout.time = Instant::now(); }
                }
            };
            // Votes count on receipt, so the prevotes are compared with what the previous update saw.
            let (mut precommit_timeout_while_proposing, mut prevotes_seen) = (false, 0);
            let (mut value_votes_seen, mut yes_seen, mut no_seen) = (0, 0, 0);
            let mut update = |node: &mut TMState, node_roster: &mut Vec<SortedRosterMember>| {
                let step_before = node.step;
                rt.block_on(node.bft_update(node_roster));
                // The node's signed votes are kept for its height, so they are compared within it.
                if node.height == BftHeight64(0) {
                    let (yes, no) = { let answers = answers.lock().unwrap(); (answers.1, answers.2) };
                    let votes_for = |is_precommit: Option<bool>| node.own_msgs.iter().filter(|msg| matches!(msg,
                        WalMsg::Vote { is_precommit: p, value_id, .. } if *value_id != ValueId::NIL && is_precommit.is_none_or(|is_precommit| is_precommit == *p))).count();
                    let value_votes = votes_for(None);
                    assert!(value_votes - value_votes_seen <= yes - yes_seen,
                        "{case}: the node signed {} votes for a value on {} yes answers", value_votes - value_votes_seen, yes - yes_seen);
                    assert!(node.locked_value_round.0.is_none() || votes_for(Some(true)) > 0, "{case}: the node holds a lock with no precommit for a value");
                    assert!(node.valid_value_round.0.is_none() || yes > 0, "{case}: the node holds a valid value the host never said yes to");
                    if value_votes_seen == 0 && value_votes > 0 && no_seen > 0 { voted_after_withholding += 1; }
                    // A no in the prevote step is the precommit's: nothing else asks there.
                    if step_before == TMStep::Prevote && no > no_seen { precommit_withheld += 1; }
                    (value_votes_seen, yes_seen, no_seen) = (value_votes, yes, no);
                }
                if (node.height, node.round) != (BftHeight64(0), 0) { return; }
                let rd = node.rounds_data.iter().find(|rd| (rd.height, rd.round) == (BftHeight64(0), 0)).unwrap();
                if rd.timeout_triggered[1] {
                    assert!(rd.active_timeout.as_ref().is_some_and(|t| t.step == TMStep::Precommit),
                        "{case}: round 0 lost its precommit timeout to {:?} in step {:?}", rd.active_timeout, node.step);
                    if precommit_timeout_while_proposing && prevotes_seen < threshold && threshold <= rd.counts.prevotes { precommit_timeout_first += 1; }
                    if node.step == TMStep::Propose { precommit_timeout_while_proposing = true; }
                }
                prevotes_seen = rd.counts.prevotes;
            };

            rt.block_on(node.start_round(&roster, Instant::now(), 0));
            for &event in &events {
                match event {
                    Event::Chunk(chunk_i) => split_chunks(&mut node, &keys, &roster, proposer, &value, id, Some(chunk_i)),
                    Event::Vote(i, is_precommit, vote) => if (node.height, node.round) == (BftHeight64(0), 0) { vote_from(&mut node, &keys, &roster, i, is_precommit, 0, vote) },
                    Event::Update => update(&mut node, &mut node_roster),
                    Event::Elapse => elapse(&mut node),
                }
            }
            update(&mut node, &mut node_roster);
            for _ in 0..4 {
                if (node.height, node.round) != (BftHeight64(0), 0) { break; }
                elapse(&mut node);
                update(&mut node, &mut node_roster);
            }

            let (yes, no) = { let answers = answers.lock().unwrap(); (answers.1, answers.2) };
            if no > 0 { withheld += 1; }
            if node.height > BftHeight64(0) { decided += 1; } else if node.round > 0 { moved_on += 1; }
            if node.height > BftHeight64(0) && yes == 0 && no > 0 { decided_without_a_yes += 1; }
            if (node.height, node.round) == (BftHeight64(0), 0) {
                assert!(precommitted_stake < threshold, "{case}: the node got {precommitted_stake} of {threshold} precommitting stake and is still in round 0, step {:?}, timeout {:?}",
                    node.step, node.rounds_data.iter().find(|rd| (rd.height, rd.round) == (BftHeight64(0), 0)).map(|rd| rd.active_timeout.clone()));
                stuck_allowed += 1;
            }
        }
        eprintln!("decided {decided}, moved on {moved_on}, waiting short of 2f+1 precommits {stuck_allowed}, precommit timeout before 2f+1 prevotes {precommit_timeout_first}");
        assert!(decided > 50 && moved_on > 100 && stuck_allowed > 20 && precommit_timeout_first > 20, "seed {seed}: too few cases reached every path");
        eprintln!("host said no {withheld}, voted for a value after a no {voted_after_withholding}, no before a precommit {precommit_withheld}, decided without a yes {decided_without_a_yes}");
        assert!(withheld > 100 && voted_after_withholding > 10 && precommit_withheld > 10 && decided_without_a_yes > 10, "seed {seed}: too few cases reached every path of the vote check");
    }

    // The decided round as zebra-state's `decided_round_data` rebuilds it after a restart, from the
    // stored block, certificate and chunk signatures. Storage keeps no valid round, so it has the -1
    // of `RoundData::EMPTY` whatever the proposal cited.
    fn decided_round_as_stored(live: &RoundData) -> RoundData {
        let signers = live.msg_val_sigs.iter().map(|votes| votes[1]).filter(|&(id, sig)| id == live.proposal_id && sig != TMSig::NIL).count() as u64;
        let mut rd = RoundData::EMPTY;
        rd.msg_val_sigs = live.msg_val_sigs.iter().map(|votes| {
            let sig = if votes[1].0 == live.proposal_id { votes[1].1 } else { TMSig::NIL };
            [(ValueId::NIL, TMSig::NIL), (live.proposal_id, sig)]
        }).collect();
        rd.msg_nil_sigs = vec![[TMSig::NIL; 2]; live.roster.len()];
        rd.roster = live.roster.clone();
        rd.counts.precommits = signers;
        rd.counts.yes_precommits = signers;
        rd.proposal_sigs_n = live.proposal_sigs.len();
        rd.proposal_sigs = live.proposal_sigs.clone();
        rd.proposal = live.proposal.clone();
        rd.proposal_id = live.proposal_id;
        rd.height = live.height;
        rd.round = live.round;
        rd.vote_namespace = live.vote_namespace;
        rd.strict_quorum = live.strict_quorum;
        rd
    }

    // What the send loop gives a peer that is behind: every chunk under a header built from the cached
    // round, then the precommits for the proposal.
    fn serve_decided_round(rd: &RoundData, roster: &[SortedRosterMember], to: &mut TMState) {
        let proposer = TMState::proposer_from_height_round(&to.hash_keys, roster, to.active_roster_max_n, rd.height, rd.round).0.unwrap();
        for chunk_i in 0..rd.proposal_sigs.len() {
            if rd.proposal_sigs[chunk_i] == TMSig::NIL { continue; }
            let hdr = PacketProposalChunkHeader {
                chunk_i: chunk_i as u32, proposal_size: rd.proposal.0.len() as u32, round: rd.round,
                valid_round: rd.proposal_valid_round, height: rd.height, proposal_id: rd.proposal_id,
            };
            let mut data = vec![0u8; PacketProposalChunkHeader::SERIALIZED_SIZE];
            hdr.write_to(&mut data);
            let (chunk_o, chunk_size) = rd.proposal.chunk_o_size(chunk_i);
            data.extend_from_slice(&rd.proposal.0[chunk_o..chunk_o + chunk_size]);
            to.check_and_incorporate_msg(rd.height, rd.round, chunk_i, rd.proposal_id, rd.proposal_valid_round, roster, proposer,
                PACKET_TYPE_PROPOSAL_CHUNK, &data, rd.proposal_sigs[chunk_i]);
        }
        for voter in 0..rd.msg_val_sigs.len() {
            let (value_id, sig) = rd.msg_val_sigs[voter][1];
            if sig == TMSig::NIL || value_id != rd.proposal_id { continue; }
            let data = make_vote_sign_datas(roster[voter].pub_key, true, rd.height, rd.round, value_id)[1];
            to.check_and_incorporate_msg(rd.height, rd.round, 0, value_id, -2, roster, voter, PACKET_TYPE_PRECOMMIT_SIGNATURES, &data, sig);
        }
    }

    // An engine for any key, on the roster or not: line 49 decides for observers too.
    fn engine_with_key(key: &SigningKey, roster: &[SortedRosterMember], height: u64, namespace: VoteNamespace, strict_quorum: bool) -> TMState {
        let decided_roster = roster.to_vec();
        let proposes: Option<BlockValue> = None;
        let mut node = TMState::init(
            key.clone(), PubKeyID(VerificationKeyBytes::from(key).into()), 0, ROSTER_MAX_N,
            ClosureToProposeNewBlock(Arc::new(move || { let value = proposes.clone(); Box::pin(async move { value }) })),
            ClosureToValidateProposedBlock(Arc::new(|_| Box::pin(async { (TMStatus::Pass, TMStatusReason::None) }))),
            ClosureToPushDecidedBlock::echo(decided_roster.clone(), VoteNamespace::NIL, false),
            ClosureToUpdatePeers(Arc::new(|_| Box::pin(async {}))),
            ClosureToAccessBft(Arc::new(|_, _| Box::pin(async {}))),
            ClosureToFetchDecidedRound(Arc::new(|_| None)),
            ClosureToWriteWal(Arc::new(|_, _| Box::pin(async { true }))),
        );
        node.height = BftHeight64(height);
        node.vote_namespace = namespace;
        node.strict_quorum = strict_quorum;
        node
    }

    fn signed_chunk(key: &SigningKey, namespace: &VoteNamespace, proposal: &BlockValue, proposal_id: ValueId, height: u64, round: u32, valid_round: i64, chunk_i: usize) -> (Vec<u8>, TMSig) {
        let hdr = PacketProposalChunkHeader {
            chunk_i: chunk_i as u32, proposal_size: proposal.0.len() as u32, round, valid_round, height: BftHeight64(height), proposal_id,
        };
        let mut data = vec![0u8; PacketProposalChunkHeader::SERIALIZED_SIZE];
        hdr.write_to(&mut data);
        let (chunk_o, chunk_size) = proposal.chunk_o_size(chunk_i);
        data.extend_from_slice(&proposal.0[chunk_o..chunk_o + chunk_size]);
        let sig = TMSig(sign_with_namespace(key, &data, namespace));
        (data, sig)
    }

    // Decide a run on one real engine and keep the host's reconstruction of every decision.
    // Late-round re-proposals exercise recovery of the signed valid round on a database read.
    fn recent_decisions(keys: &[SigningKey], roster: &[SortedRosterMember], limit: usize, count: u64) -> (TMState, Vec<RoundData>) {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let mut node = engine_with_key(&keys[0], roster, 0, VoteNamespace::NIL, false);
        node.recent_commit_round_cache_limit = limit;
        let mut stored = Vec::new();
        for height in 0..count {
            let round = 1 + (height % 3) as u32;
            let valid_round = round as i64 - 1;
            let proposer = TMState::proposer_from_height_round(&node.hash_keys, roster, ROSTER_MAX_N, BftHeight64(height), round).0.unwrap();
            let value = BlockValue(vec![height as u8; PROPOSAL_CHUNK_DATA_SIZE + 1]);
            let id = value.id_from_value(&node.hash_keys);
            for chunk_i in 0..value.chunks_n() {
                let (data, sig) = signed_chunk(&keys[proposer], &VoteNamespace::NIL, &value, id, height, round, valid_round, chunk_i);
                assert_eq!(node.check_and_incorporate_msg(BftHeight64(height), round, chunk_i, id, valid_round, roster, proposer,
                    PACKET_TYPE_PROPOSAL_CHUNK, &data, sig), MsgStatus::Pass);
            }
            for voter in 0..roster.len() {
                let data = make_vote_sign_datas(roster[voter].pub_key, true, BftHeight64(height), round, id)[1];
                let sig = TMSig(sign_with_namespace(&keys[voter], &data, &VoteNamespace::NIL));
                node.check_and_incorporate_msg(BftHeight64(height), round, 0, id, -2, roster, voter, PACKET_TYPE_PRECOMMIT_SIGNATURES, &data, sig);
            }
            rt.block_on(node.bft_update(&mut roster.to_vec()));
            assert_eq!(node.height, BftHeight64(height + 1));
            let mut rd = decided_round_as_stored(node.recent_commit_round_cache.last().unwrap());
            rd.active_roster_max_n = node.active_roster_max_n;
            stored.push(rd);
        }
        (node, stored)
    }

    #[test]
    fn recent_decided_round_cache_keeps_only_the_window_by_absolute_height() {
        let (keys, roster) = sim_finalizers(4);
        let (node, _) = recent_decisions(&keys, &roster, 3, 7);
        assert_eq!(node.recent_commit_round_cache.len(), 3);
        for height in 0..7 {
            assert_eq!(cached_round(&node, BftHeight64(height)).map(|rd| rd.height), (height >= 4).then_some(BftHeight64(height)));
        }
        assert!(cached_round(&node, BftHeight64(7)).is_none());
        assert!(cached_round(&node, BftHeight64(u64::MAX)).is_none());
    }

    /// A jump to the host's tip keeps no round of the heights passed: the cache holds only the
    /// tip's round, read back from the host, and an older height is read from the host when asked.
    /// A tip below the engine's height moves nothing.
    #[test]
    fn a_jump_to_the_host_tip_keeps_only_the_tips_round() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (keys, roster) = sim_finalizers(4);
        let (mut node, stored) = recent_decisions(&keys, &roster, 8, 7);
        assert_eq!((node.height, node.recent_commit_round_cache.len()), (BftHeight64(7), 7));
        let reads = Arc::new(AtomicUsize::new(0));
        let (calls, host) = (reads.clone(), stored.clone());
        node.fetch_decided_round_closure = ClosureToFetchDecidedRound(Arc::new(move |height| {
            calls.fetch_add(1, Ordering::Relaxed);
            host.iter().find(|rd| rd.height == height).cloned()
        }));
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let mut engine_roster = roster.to_vec();

        let behind = HostTip { height: BftHeight64(3), certificate: round_data_to_fat_pointer(&stored[3], &roster), next_roster: roster.to_vec(), next_vote_namespace: VoteNamespace::NIL, next_strict_quorum: false };
        node.read_tip_closure = ClosureToReadDecidedTip(Arc::new(move |_| Some(behind.clone())));
        rt.block_on(node.take_decided_tip(&mut engine_roster));
        assert_eq!((node.height, node.recent_commit_round_cache.len()), (BftHeight64(7), 7), "a tip below the engine moves nothing");

        // The host decided up to 6 the same way; its tip is 6, so the engine at 7 is level and
        // jumps to 7 again, keeping only 6's round.
        let tip = HostTip { height: BftHeight64(6), certificate: round_data_to_fat_pointer(&stored[6], &roster), next_roster: roster.to_vec(), next_vote_namespace: VoteNamespace::NIL, next_strict_quorum: false };
        node.height = BftHeight64(6);
        node.read_tip_closure = ClosureToReadDecidedTip(Arc::new(move |_| Some(tip.clone())));
        rt.block_on(node.take_decided_tip(&mut engine_roster));
        assert_eq!(node.height, BftHeight64(7));
        assert_eq!(node.recent_commit_round_cache.iter().map(|rd| rd.height).collect::<Vec<_>>(), vec![BftHeight64(6)]);
        assert_eq!(reads.load(Ordering::Relaxed), 1, "the tip's round is read back once");
        assert!(node.rounds_data.iter().all(|rd| rd.height == BftHeight64(7)));
        assert_eq!(node.locked_value_round.1, -1);
        node.fetch_decided_round(BftHeight64(2));
        assert_eq!(reads.load(Ordering::Relaxed), 2, "an older height is read from the host");
    }

    /// The host refuses a damaged certificate, then publishes a peer's valid certificate for
    /// exactly the same block and height. The engine must gossip the accepted votes afterwards.
    #[test]
    fn recovery_at_the_same_height_gossips_the_hosts_accepted_certificate() {
        let (keys, roster) = sim_finalizers(4);
        let (_, stored) = recent_decisions(&keys, &roster, 8, 1);
        let accepted = stored[0].clone();
        let mut rejected = accepted.clone();
        rejected.msg_val_sigs[0][1].1.0[0] ^= 1;
        fn member_at(roster: &[SortedRosterMember], position: usize) -> Option<(PubKeyID, &zcash_primitives::bft::scheme::PublicKey)> {
            roster.get(position).map(|m| (m.pub_key, &m.hot_key))
        }
        assert!(!round_data_to_fat_pointer(&rejected, &roster).validate_signatures_with(&accepted.vote_namespace, |i| member_at(&roster, i)));

        // An observer does not add its own votes while submitting the fault-injected round.
        let mut node = engine_with_key(&SigningKey::from([99; 32]), &roster, accepted.height.0, accepted.vote_namespace, false);
        node.rounds_data.push(rejected);
        let tip = HostTip {
            height: accepted.height, certificate: round_data_to_fat_pointer(&accepted, &roster), next_roster: roster.clone(),
            next_vote_namespace: accepted.vote_namespace, next_strict_quorum: false,
        };
        let namespace = accepted.vote_namespace;
        let roster_keys = roster.clone();
        node.push_block_closure = ClosureToPushDecidedBlock(Arc::new(move |_, candidate| {
            assert!(!candidate.validate_signatures_with(&namespace, |i| member_at(&roster_keys, i)), "the host refuses the candidate");
            assert_eq!(candidate.get_vote_template().height, tip.height);
            assert_eq!(candidate.points_at_block_hash(), tip.certificate.points_at_block_hash());
            let published = tip.clone();
            Box::pin(async move { published })
        }));
        let stored_round = accepted.clone();
        node.fetch_decided_round_closure = ClosureToFetchDecidedRound(Arc::new(move |_| Some(stored_round.clone())));
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(node.bft_update(&mut roster.clone()));
        assert_eq!(node.height, accepted.height.next());

        let mut peer = Peer { have_height_round: Some((accepted.height, accepted.round)), ..Peer::default() };
        let rounds = gossip_rounds_of(&node);
        let mut packets = Vec::new();
        gossip_to_peer(&mut node, &roster, &rounds, &mut peer, roster[1].pub_key, 0, 0, &mut packets);
        let mut votes_seen = 0;
        for packet in packets {
            let mut bytes = &packet[..];
            let header = PacketHeader::read_from(&mut bytes).unwrap();
            if header.has_status() { PacketStatus::read_from(&mut bytes).unwrap(); }
            if header.type_() != PACKET_TYPE_PRECOMMIT_SIGNATURES { continue; }
            let votes = PacketVotes::read_from(&mut bytes).unwrap();
            assert_eq!((votes.height, votes.round, votes.value_id), (accepted.height, accepted.round, accepted.proposal_id));
            assert_eq!(votes.no_votes_n, 0);
            for vote in &votes.votes[..usize::from(votes.no_votes_n + votes.yes_votes_n)] {
                let key = roster[usize::from(vote.roster_i)].pub_key;
                let data = make_vote_sign_datas(key, true, votes.height, votes.round, votes.value_id)[1];
                assert!(vote.sig.verify_with_namespace(key, &data, &namespace).is_ok(), "gossiped a rejected signature");
                assert_eq!(vote.sig, accepted.msg_val_sigs[usize::from(vote.roster_i)][1].1);
                votes_seen += 1;
            }
        }
        assert_eq!(votes_seen, accepted.msg_val_sigs.len());
    }

    /// An engine that decided a height keeps its own round as that height's decision only when the
    /// host stored the same certificate there. When the host stored another certificate or
    /// had decided past it, the engine reads the host's round back instead, so it never serves a
    /// peer a decision the host's chain does not hold.
    #[test]
    fn an_own_decision_is_kept_only_if_the_host_stored_that_certificate() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (keys, roster) = sim_finalizers(4);
        let (mut node, stored) = recent_decisions(&keys, &roster, 8, 7);
        let reads = Arc::new(AtomicUsize::new(0));
        let (calls, host) = (reads.clone(), stored.clone());
        node.fetch_decided_round_closure = ClosureToFetchDecidedRound(Arc::new(move |height| {
            calls.fetch_add(1, Ordering::Relaxed);
            host.iter().find(|rd| rd.height == height).cloned()
        }));
        let mut engine_roster = roster.to_vec();
        let tip_at = |height: usize| HostTip {
            height: BftHeight64(height as u64), certificate: round_data_to_fat_pointer(&stored[height], &roster), next_roster: roster.to_vec(), next_vote_namespace: VoteNamespace::NIL, next_strict_quorum: false,
        };
        let deciding = |node: &mut TMState, height: u64| {
            node.height = BftHeight64(height);
            node.recent_commit_round_cache.retain(|rd| rd.height < BftHeight64(height));
        };

        // The host stored the block this engine decided: its own round is kept, nothing read.
        deciding(&mut node, 6);
        node.enter_height_after(&mut engine_roster, &tip_at(6), Some(stored[6].clone()));
        assert_eq!((node.height, node.recent_commit_round_cache.last().map(|rd| rd.height)), (BftHeight64(7), Some(BftHeight64(6))));
        assert_eq!(reads.load(Ordering::Relaxed), 0);

        // The host stored another block there: the host's round is read back and kept.
        let mut other = stored[6].clone();
        other.proposal_id = ValueId([7; 32]);
        deciding(&mut node, 6);
        node.enter_height_after(&mut engine_roster, &tip_at(6), Some(other));
        assert_eq!(node.recent_commit_round_cache.iter().map(|rd| (rd.height, rd.proposal_id)).collect::<Vec<_>>(), vec![(BftHeight64(6), stored[6].proposal_id)]);
        assert_eq!(reads.load(Ordering::Relaxed), 1);

        // The host had decided past the height this engine decided: the tip's round is read back.
        deciding(&mut node, 5);
        node.enter_height_after(&mut engine_roster, &tip_at(6), Some(stored[5].clone()));
        assert_eq!(node.height, BftHeight64(7));
        assert_eq!(node.recent_commit_round_cache.iter().map(|rd| rd.height).collect::<Vec<_>>(), vec![BftHeight64(6)]);
        assert_eq!(reads.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn recent_decided_round_startup_uses_the_last_height_of_a_nonzero_run() {
        let (keys, roster) = sim_finalizers(4);
        let (_, stored) = recent_decisions(&keys, &roster, 3, 7);
        let mut node = engine_with_key(&keys[0], &roster, 0, VoteNamespace::NIL, false);
        node.recent_commit_round_cache_limit = 2;
        let startup = stored[2..].to_vec();
        node.height = startup_height(&startup);
        node.ingest_decided_rounds(startup);
        assert_eq!(node.height, BftHeight64(7));
        assert_eq!(node.recent_commit_round_cache.len(), 2);
        assert_eq!(node.recent_commit_round_cache[0].height, BftHeight64(5));
        assert_eq!(cached_round(&node, BftHeight64(6)).unwrap().proposal_valid_round, 0);
        assert!(cached_round(&node, BftHeight64(4)).is_none());
        assert_eq!(startup_height(&[]), BftHeight64(0));
        node.recent_commit_round_cache_limit = 0;
        node.ingest_decided_rounds(stored);
        assert!(node.recent_commit_round_cache.is_empty());
    }

    #[test]
    fn recent_decided_round_fetch_memo_bounds_reads_and_retries_misses() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (keys, roster) = sim_finalizers(4);
        let mut node = engine_with_key(&keys[0], &roster, 100, VoteNamespace::NIL, false);
        let reads = Arc::new(AtomicUsize::new(0));
        let calls = reads.clone();
        node.fetch_decided_round_closure = ClosureToFetchDecidedRound(Arc::new(move |height| {
            calls.fetch_add(1, Ordering::Relaxed);
            if height == BftHeight64(1) { return None; }
            Some(RoundData { height: if height == BftHeight64(0) { BftHeight64(99) } else { height }, ..RoundData::EMPTY })
        }));
        for height in [0, 0, 1, 1] { node.fetch_decided_round(BftHeight64(height)); }
        assert_eq!(reads.load(Ordering::Relaxed), 2);
        assert!(decided_round(&node, BftHeight64(0)).is_none(), "a wrong-height host result must be rejected");
        assert!(decided_round(&node, BftHeight64(1)).is_none());
        for entry in &mut node.fetched_decided_rounds { entry.2 -= DECIDED_ROUND_FETCH_RETRY; }
        for height in [0, 1] { node.fetch_decided_round(BftHeight64(height)); }
        assert_eq!(reads.load(Ordering::Relaxed), 4);
        for height in [2, 2, 100, 101] { node.fetch_decided_round(BftHeight64(height)); }
        assert_eq!(reads.load(Ordering::Relaxed), 5);
        assert!(holds_round(&node, BftHeight64(2), 0));
        for height in 3..20 { node.fetch_decided_round(BftHeight64(height)); }
        assert_eq!(node.fetched_decided_rounds.len(), FETCHED_DECIDED_ROUND_MEMO_LIMIT);
        assert_eq!(node.fetched_decided_rounds[0].0, BftHeight64(4));
        assert!(decided_round(&node, BftHeight64(2)).is_none());
    }

    /// A height the host did not have when a peer asked is read again as soon as the engine moves
    /// to a new height, not only after the retry delay: the host may have decided it since.
    #[test]
    fn a_new_height_forgets_the_decided_rounds_the_host_did_not_have() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let (keys, roster) = sim_finalizers(4);
        let (mut node, stored) = recent_decisions(&keys, &roster, 8, 7);
        let (has_it, reads) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
        let (has, calls, host) = (has_it.clone(), reads.clone(), stored.clone());
        node.fetch_decided_round_closure = ClosureToFetchDecidedRound(Arc::new(move |height| {
            calls.fetch_add(1, Ordering::Relaxed);
            has.load(Ordering::Relaxed).then(|| host.iter().find(|rd| rd.height == height).cloned()).flatten()
        }));
        // Height 2 is below the cache, and the host does not have it: a remembered miss.
        node.recent_commit_round_cache.retain(|rd| rd.height >= BftHeight64(5));
        node.fetch_decided_round(BftHeight64(2));
        node.fetch_decided_round(BftHeight64(2));
        assert_eq!(reads.load(Ordering::Relaxed), 1, "a miss is not read again within the retry delay");

        has_it.store(true, Ordering::Relaxed);
        let mut engine_roster = roster.to_vec();
        let tip = HostTip {
            height: BftHeight64(6), certificate: round_data_to_fat_pointer(&stored[6], &roster), next_roster: roster.to_vec(),
            next_vote_namespace: VoteNamespace::NIL, next_strict_quorum: false,
        };
        node.height = BftHeight64(6);
        node.enter_height_after(&mut engine_roster, &tip, Some(stored[6].clone()));
        node.fetch_decided_round(BftHeight64(2));
        assert_eq!(reads.load(Ordering::Relaxed), 2, "the miss is read again at the new height");
        assert!(decided_round(&node, BftHeight64(2)).is_some());
    }

    // A peer farther behind than the window needs each old decision to re-decide its height.
    // Without the host callback it cannot get past even the first evicted height.
    #[test]
    fn recent_decided_round_fetch_brings_a_peer_all_the_way_from_zero() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (keys, roster) = sim_finalizers(4);
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        for available in [true, false] {
            let (mut ahead, stored) = recent_decisions(&keys, &roster, 2, 7);
            let reads = Arc::new(AtomicUsize::new(0));
            let calls = reads.clone();
            ahead.fetch_decided_round_closure = ClosureToFetchDecidedRound(Arc::new(move |height| {
                calls.fetch_add(1, Ordering::Relaxed);
                if available { stored.get(height.index()).cloned() } else { None }
            }));
            let mut behind = engine_with_key(&keys[1], &roster, 0, VoteNamespace::NIL, false);
            rt.block_on(behind.start_round(&roster, zebra_debug_time::instant_now(), 0));
            let (mut ahead_peer, mut behind_peer) = (Peer::default(), Peer::default());
            for tick in 0..100 {
                let mut out = Vec::new();
                let rounds = gossip_rounds_of(&behind);
                gossip_to_peer(&mut behind, &roster, &rounds, &mut behind_peer, roster[0].pub_key, tick, 0, &mut out);
                for packet in out.drain(..) { sim_deliver(&mut ahead, &roster, &mut ahead_peer, tick, &packet); }
                let rounds = gossip_rounds_of(&ahead);
                gossip_to_peer(&mut ahead, &roster, &rounds, &mut ahead_peer, roster[1].pub_key, tick, 0, &mut out);
                for packet in out.drain(..) { sim_deliver(&mut behind, &roster, &mut behind_peer, tick, &packet); }
                rt.block_on(behind.bft_update(&mut roster.clone()));
                if available && behind.height == ahead.height { break; }
            }
            assert_eq!(behind.height, if available { ahead.height } else { BftHeight64(0) }, "host available: {available}");
            assert_eq!(ahead.recent_commit_round_cache.len(), 2);
            if available {
                assert_eq!(reads.load(Ordering::Relaxed), 5, "one database read per evicted height");
                let restored = decided_round(&ahead, BftHeight64(0)).unwrap();
                assert_eq!(restored.proposal_valid_round, 0, "host reads recover the signed valid round");
                // A HAVE for an evicted round uses the same memo and records the peer's holdings.
                let have = HaveRound::of(restored);
                take_have(&mut ahead, &mut ahead_peer, PacketHave {
                    seq: u64::MAX, height: BftHeight64(0), round: have.round, vote_bits_n: roster.len(), rounds: vec![have.clone()],
                });
                assert_eq!(ahead_peer.view[0].have, have);
                assert_eq!(reads.load(Ordering::Relaxed), 5);
            } else {
                assert_eq!(reads.load(Ordering::Relaxed), 1, "a miss must not be retried every tick");
            }
        }
    }

    // A height can be decided in a round whose proposer re-proposed the value it last saw 2f+1 prevotes
    // for, so the proposal cites that valid round, signed into every chunk header. A node that decided
    // heights and then restarted must still serve each of them to a peer that is behind, from what
    // storage gave back, or after a network-wide restart nobody can serve them and BFT sync stops.
    //
    // Every run draws a fresh seed (set CROSSLINK_FUZZ_SEED to replay one). Each case draws a roster
    // (size, stakes, keys, members past the active limit), the node that restarts and the peer behind
    // (finalizers or observers), and a few decided heights, each with its own namespace, quorum rule,
    // round, valid round, proposal and precommitting stake. Storage can also hand back proposal
    // signatures that are partly missing, forged, or absent, and the restore must then leave -1.
    #[test]
    fn a_restarted_node_serves_every_decision_it_restored_to_a_peer_that_is_behind() {
        use rand::seq::SliceRandom;
        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let (mut reproposals, mut late_fresh, mut round_0, mut observers, mut nil_prefixed, mut forged, mut unsigned) = (0, 0, 0, 0, 0, 0, 0);

        for _ in 0..64 {
            let n = rng.random_range(2..=ROSTER_MAX_N + 3);
            let mut stakes: Vec<u64> = (0..n).map(|_| rng.random_range(1..=1000)).collect();
            stakes.sort_unstable_by(|a, b| b.cmp(a));
            // The last key is on no roster.
            let keys: Vec<SigningKey> = (0..=n).map(|_| { let mut s = [0u8; 32]; rng.fill_bytes(&mut s); SigningKey::from(s) }).collect();
            let mut cumulative_stake = 0;
            let roster: Vec<SortedRosterMember> = (0..n).map(|i| {
                cumulative_stake += stakes[i];
                SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID(VerificationKeyBytes::from(&keys[i]).into()).0), key_version: 0, pub_key: PubKeyID(VerificationKeyBytes::from(&keys[i]).into()), stake: stakes[i], cumulative_stake }
            }).collect();
            let active_n = active_roster_len(&roster, ROSTER_MAX_N);
            let me = rng.random_range(0..keys.len());

            let decisions_n = rng.random_range(1..=4u64);
            let mut stored = Vec::new();
            let mut cases = Vec::new();
            for height in 0..decisions_n {
                let namespace = if rng.random_bool(0.25) { VoteNamespace::NIL } else { let mut ns = [0u8; 32]; rng.fill_bytes(&mut ns); VoteNamespace(ns) };
                let strict_quorum = rng.random_bool(0.5);
                let round: u32 = if rng.random_bool(0.25) { 0 } else { rng.random_range(1..40) };
                let valid_round: i64 = if round == 0 || rng.random_bool(0.25) { -1 } else { rng.random_range(0..round as i64) };
                let mut value = BlockValue(vec![0; rng.random_range(1..=4 * PROPOSAL_CHUNK_DATA_SIZE)]);
                rng.fill_bytes(&mut value.0);
                let proposer = TMState::proposer_from_height_round(&HashKeys::default(), &roster, ROSTER_MAX_N, BftHeight64(height), round).0.unwrap();

                let mut voters: Vec<usize> = (0..active_n).collect();
                voters.shuffle(&mut rng);
                let threshold = decision_threshold(stakes[..active_n].iter().sum(), strict_quorum);
                let (mut needed, mut stake) = (0, 0);
                while stake < threshold { stake += stakes[voters[needed]]; needed += 1; }
                voters.truncate(rng.random_range(needed..=active_n));

                let case = format!("seed {seed}: {n} members, node {me} decided height {height} in round {round} on a {}-byte proposal \
                    citing valid round {valid_round}, precommits from {voters:?}, strict quorum {strict_quorum}", value.0.len());

                let mut decider = engine_with_key(&keys[me], &roster, height, namespace, strict_quorum);
                decider.insert_round(0, 0, &roster);
                let id = value.id_from_value(&decider.hash_keys);
                for chunk_i in 0..value.chunks_n() {
                    let (data, sig) = signed_chunk(&keys[proposer], &namespace, &value, id, height, round, valid_round, chunk_i);
                    assert_eq!(decider.check_and_incorporate_msg(BftHeight64(height), round, chunk_i, id, valid_round, &roster, proposer,
                        PACKET_TYPE_PROPOSAL_CHUNK, &data, sig), MsgStatus::Pass, "{case}");
                }
                for &voter in &voters {
                    let data = make_vote_sign_datas(roster[voter].pub_key, true, BftHeight64(height), round, id)[1];
                    let sig = TMSig(sign_with_namespace(&keys[voter], &data, &namespace));
                    decider.check_and_incorporate_msg(BftHeight64(height), round, 0, id, -2, &roster, voter, PACKET_TYPE_PRECOMMIT_SIGNATURES, &data, sig);
                }
                rt.block_on(decider.bft_update(&mut roster.clone()));
                assert_eq!(decider.height, BftHeight64(height + 1), "{case}");
                let live = decider.recent_commit_round_cache.last().unwrap().clone();
                assert_eq!(live.proposal_valid_round, valid_round, "{case}");

                let mut rd = decided_round_as_stored(&live);
                let (expected, intact) = match rng.random_range(0..8) {
                    0 if rd.proposal_sigs.len() > 1 => {
                        let k = rng.random_range(1..rd.proposal_sigs.len());
                        rd.proposal_sigs[..k].fill(TMSig::NIL);
                        nil_prefixed += 1;
                        (valid_round, false)
                    }
                    1 => {
                        let other = (proposer + rng.random_range(1..keys.len())) % keys.len();
                        rd.proposal_sigs[0] = signed_chunk(&keys[other], &namespace, &value, id, height, round, valid_round, 0).1;
                        forged += 1;
                        (-1, false)
                    }
                    2 => {
                        rd.proposal_sigs.fill(TMSig::NIL);
                        unsigned += 1;
                        (-1, false)
                    }
                    _ => (valid_round, true),
                };
                stored.push(rd);
                cases.push((case, round, valid_round, expected, intact));
            }

            // After a restart, from storage, as `entry_point` takes it in.
            let mut restarted = engine_with_key(&keys[me], &roster, decisions_n, VoteNamespace::NIL, false);
            restarted.ingest_decided_rounds(stored);
            for (height, (case, _, _, expected, _)) in cases.iter().enumerate() {
                assert_eq!(restarted.recent_commit_round_cache[height].proposal_valid_round, *expected, "restored; {case}");
            }

            for (height, (case, round, valid_round, _, _)) in cases.iter().enumerate().filter(|(_, c)| c.4) {
                let behind_i = if me != n && rng.random_bool(0.25) { n } else { (me + rng.random_range(1..keys.len())) % keys.len() };
                observers += (behind_i >= active_n) as usize;
                let rd = &restarted.recent_commit_round_cache[height];
                let mut behind = engine_with_key(&keys[behind_i], &roster, height as u64, rd.vote_namespace, rd.strict_quorum);
                rt.block_on(behind.start_round(&roster, Instant::now(), 0));
                serve_decided_round(rd, &roster, &mut behind);
                let assembled = behind.rounds_data.iter().find(|r| (r.height, r.round) == (BftHeight64(height as u64), *round)).is_some_and(|r| r.has_full_proposal());
                rt.block_on(behind.bft_update(&mut roster.clone()));
                assert!(assembled, "peer {behind_i} behind refused the restarted node's chunks; {case}");
                assert_eq!(behind.height, BftHeight64(height as u64 + 1), "peer {behind_i} served by the restarted node; {case}");
                match (*round, *valid_round) {
                    (0, _) => round_0 += 1,
                    (_, -1) => late_fresh += 1,
                    _ => reproposals += 1,
                }
            }
        }
        assert!(reproposals >= 30 && late_fresh >= 6 && round_0 >= 8 && observers >= 8 && nil_prefixed >= 4 && forged >= 6 && unsigned >= 6,
            "seed {seed}: served {reproposals} re-proposals, {late_fresh} fresh proposals past round 0, {round_0} round-0 decisions, \
            {observers} to observers; restored {nil_prefixed} with missing leading signatures, {forged} forged, {unsigned} unsigned");
    }

    // #[ignore]
    // #[test]
    // fn multi_rt() {
    //     fn init_on_addr(addr_str: &'static str, peers: &'static [&'static str]) -> tokio::task::JoinHandle<()> {
    //         let rt = tokio::runtime::Runtime::new().unwrap();
    //         rt.spawn(async move { instance(addr_str, peers, None).await.expect("no errors") })
    //     }

    //     let joins = [
    //         init_on_addr("127.0.0.1:18080", &[]),
    //         init_on_addr("127.0.0.1:18081", &["127.0.0.1:18080"]),
    //         init_on_addr("127.0.0.1:18082", &["127.0.0.1:18080"]),
    //         init_on_addr("127.0.0.1:18083", &["127.0.0.1:18080"]),
    //     ];
    //     loop {
    //         std::thread::sleep(std::time::Duration::from_secs(1));
    //     }
    // }

    /// Four finalizers in one process, over real loopback sockets, each decide blocks.
    #[test]
    fn single_rt() {
        const DECISIONS: u64 = 3;
        let rt = tokio::runtime::Runtime::new().unwrap();
        let decided = spawn_instances(&rt, usize::MAX);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        let counts = || decided.iter().map(|count| count.load(std::sync::atomic::Ordering::Relaxed)).collect::<Vec<_>>();
        while counts().iter().any(|&count| count < DECISIONS) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(counts().iter().all(|&count| count >= DECISIONS), "decided blocks per finalizer: {:?}", counts());
        rt.shutdown_background();
    }

    #[ignore]
    #[test]
    fn check_proposer_from_height_round() {
        let roster_ = [
            SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID([1;32]).0), key_version: 0, pub_key: PubKeyID([1;32]), stake: 2000, cumulative_stake: 2000 },
            SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID([2;32]).0), key_version: 0, pub_key: PubKeyID([2;32]), stake: 1000, cumulative_stake: 3000 },
            SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID([2;32]).0), key_version: 0, pub_key: PubKeyID([2;32]), stake: 1000, cumulative_stake: 4000 },
            SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID([3;32]).0), key_version: 0, pub_key: PubKeyID([3;32]), stake: 0000, cumulative_stake: 4000 },
        ];
        let roster = [
            SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID([1;32]).0), key_version: 0, pub_key: PubKeyID([1;32]), stake: 2, cumulative_stake: 2 },
            SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID([2;32]).0), key_version: 0, pub_key: PubKeyID([2;32]), stake: 1, cumulative_stake: 3 },
            SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID([2;32]).0), key_version: 0, pub_key: PubKeyID([2;32]), stake: 1, cumulative_stake: 4 },
            SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID([3;32]).0), key_version: 0, pub_key: PubKeyID([3;32]), stake: 0, cumulative_stake: 4 },
        ];
        let roster0 = [
            SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID([1;32]).0), key_version: 0, pub_key: PubKeyID([1;32]), stake: 0, cumulative_stake: 0 },
            SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID([2;32]).0), key_version: 0, pub_key: PubKeyID([2;32]), stake: 0, cumulative_stake: 0 },
            SortedRosterMember { hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID([3;32]).0), key_version: 0, pub_key: PubKeyID([3;32]), stake: 0, cumulative_stake: 0 },
        ];
        assert!((None, PubKeyID::NIL) == TMState::proposer_from_height_round(&HashKeys::default(), &[], ROSTER_MAX_N, BftHeight64(2), 1));
        for height in 0..8 {
            for round in 0..6 {
                let (Some(i), _) = TMState::proposer_from_height_round(&HashKeys::default(), &roster_[..], ROSTER_MAX_N, BftHeight64(height), round) else { panic!(); };
                println!("BFT Proposer at {}.{}: {}", height, round, i);
                let (Some(i), _) = TMState::proposer_from_height_round(&HashKeys::default(), &roster[..], ROSTER_MAX_N, BftHeight64(height), round) else { panic!(); };
                println!("BFT Proposer at {}.{}: {}", height, round, i);
                let (Some(i), _) = TMState::proposer_from_height_round(&HashKeys::default(), &roster[..1], ROSTER_MAX_N, BftHeight64(height), round) else { panic!(); };
                println!("BFT Proposer at {}.{}: {}", height, round, i);
                // assert!(TMState::proposer_from_height_round(&roster0, 100, height, round).0.is_none());
            }
        }
        // let (Some(i), _) = TMState::proposer_from_height_round(&roster[..2], 100, heig) else { panic!(); };
        // println!("BFT Proposer at {}.{}: {}", 2, 2, i);
    }

    // Gossip fuzzing. CROSSLINK_FUZZ_SEED replays a run; unset, each run takes a fresh seed and
    // prints it. CROSSLINK_FUZZ_CASES sets how many cases a run tries.

    fn gossip_fuzz_seed() -> u64 {
        use std::hash::{BuildHasher, Hasher};
        let seed = match std::env::var("CROSSLINK_FUZZ_SEED") {
            Ok(seed) => seed.parse().expect("CROSSLINK_FUZZ_SEED is a number"),
            Err(_)   => std::collections::hash_map::RandomState::new().build_hasher().finish(),
        };
        eprintln!("fuzz seed {seed}: set CROSSLINK_FUZZ_SEED={seed} to run this again");
        seed
    }

    fn gossip_fuzz_cases() -> u64 {
        std::env::var("CROSSLINK_FUZZ_CASES").map_or(8, |cases| cases.parse().expect("CROSSLINK_FUZZ_CASES is a number"))
    }

    /// Attestation times judged against exact arithmetic, with timestamps from the wire: honest
    /// ones read by a receiver whose clock is days off the attester's, hostile ones near 0 and
    /// u64::MAX, and every one at the boundaries. Nothing panics, no clock skew makes an honest
    /// attestation malformed (#272), and the gossip prune's grace never makes a live one stale.
    #[test]
    fn attestation_time_never_faults_an_honest_attester() {
        const DAY: u64 = 24 * 60 * 60;
        let mut rng = SimRng::seed_from_u64(gossip_fuzz_seed());
        let model = |issued: u64, expiry: u64, now: u64, grace: u64| {
            let (issued, expiry, now, grace) = (issued as u128, expiry as u128, now as u128, grace as u128);
            if expiry + grace <= now { AttestationTime::Stale }
            else if issued + 60 > expiry { AttestationTime::Malformed }
            else { AttestationTime::Live }
        };
        let near = |rng: &mut SimRng, x: u64| x.saturating_add(rng.random_range(0..200)).saturating_sub(rng.random_range(0..200));
        let mut seen = [0usize; 3];
        for _ in 0..gossip_fuzz_cases() * 50_000 {
            let anchor = [0, u64::MAX, rng.random_range(1_600_000_000..2_200_000_000), rng.random()][rng.random_range(0..4)];
            let grace = [0, 120, rng.random(), u64::MAX][rng.random_range(0..4)];
            let honest = rng.random_bool(0.5);
            let (issued, expiry, now) = if honest {
                // The attester's clock signs it; the receiver's is up to three days either way.
                let issued = rng.random_range(1_600_000_000..2_200_000_000);
                let expiry = issued + [DAY, 60, rng.random_range(60..=7 * DAY)][rng.random_range(0..3)];
                let skew = rng.random_range(-3 * DAY as i64..=3 * DAY as i64);
                let age = rng.random_range(0..=expiry - issued + 240);
                (issued, expiry, (issued + age).saturating_add_signed(skew))
            } else {
                let pick = |rng: &mut SimRng| { let x = if rng.random_bool(0.5) { anchor } else { rng.random() }; near(rng, x) };
                (near(&mut rng, anchor), pick(&mut rng), pick(&mut rng))
            };
            let judged = judge_attestation_time(issued, expiry, now, grace);
            assert_eq!(judged, model(issued, expiry, now, grace), "issued {issued}, expiry {expiry}, now {now}, grace {grace}");
            if honest { assert_ne!(judged, AttestationTime::Malformed, "issued {issued}, expiry {expiry}, now {now}"); }
            if judge_attestation_time(issued, expiry, now, 0) == AttestationTime::Live {
                assert_eq!(judged, AttestationTime::Live, "grace {grace} turned a live attestation");
            }
            seen[judged as usize] += 1;
        }
        assert!(seen.iter().all(|&n| n > 1_000), "live, stale, malformed: {seen:?}");
    }

    fn random_vote_bits(rng: &mut SimRng, n: usize, p: f64) -> VoteBits {
        let mut bits = VoteBits::default();
        for i in 0..n { if rng.random_bool(p) { bits_set(&mut bits, i); } }
        bits
    }

    /// A round's entry reads back as written, less the values that did not fit, and no bytes make
    /// the reader panic.
    #[test]
    fn gossip_have_rounds_read_back_as_written() {
        let mut rng = SimRng::seed_from_u64(gossip_fuzz_seed());
        for _ in 0..gossip_fuzz_cases() * 250 {
            let vote_bits_n = [rng.random_range(0..=16), rng.random_range(0..=VOTE_BITS_MAX), VOTE_BITS_MAX][rng.random_range(0..3)];
            let mut have = HaveRound::empty(rng.random());
            have.proposal_id = ValueId(rng.random());
            have.chunks_n    = if rng.random_bool(0.1) { PROPOSAL_CHUNKS_MAX } else { rng.random_range(0..=70) };
            have.chunk_bits  = vec![0; have.chunks_n.div_ceil(64)];
            let chunk_p = [0.0, 1.0, rng.random()][rng.random_range(0..3)];
            for chunk_i in 0..have.chunks_n { if rng.random_bool(chunk_p) { bits_set(&mut have.chunk_bits, chunk_i); } }
            let vote_p: f64 = rng.random();
            have.nil = [random_vote_bits(&mut rng, vote_bits_n, vote_p), random_vote_bits(&mut rng, vote_bits_n, vote_p)];
            for k in 0..rng.random_range(0..40) {
                let mut id: [u8; 32] = rng.random();
                id[0] = k as u8 + 1;
                have.values.push((ValueId(id), [random_vote_bits(&mut rng, vote_bits_n, vote_p), random_vote_bits(&mut rng, vote_bits_n, vote_p)]));
            }

            let mut buf = [0u8; HAVE_ROUND_MAX_SIZE];
            let n = have.write_to(vote_bits_n, &mut buf);
            let read = HaveRound::read_from(&mut &buf[..n], vote_bits_n).expect("an entry reads back");
            let kept = read.values.len();
            assert_eq!(n, have.wire_size(vote_bits_n, kept));
            assert!(kept == have.values.len() || have.wire_size(vote_bits_n, kept + 1) > HAVE_ROUND_MAX_SIZE, "{kept} of {} values kept, and another fits", have.values.len());
            let mut expected = have.clone();
            expected.values.truncate(kept);
            assert_eq!(read, expected);

            for cut in 0..n { let _ = HaveRound::read_from(&mut &buf[..cut], vote_bits_n); }
            let mut bent = buf[..n].to_vec();
            if n > 0 { bent[rng.random_range(0..n)] ^= 1 << rng.random_range(0..8); }
            let _ = HaveRound::read_from(&mut &bent[..], vote_bits_n);
            let mut junk = vec![0u8; rng.random_range(0..PROPOSAL_PACKET_SIZE)];
            rng.fill_bytes(&mut junk);
            let _ = PacketHave::read_from(&mut &junk[..]);
        }
    }

    fn sim_finalizers(n: usize) -> (Vec<SigningKey>, Vec<SortedRosterMember>) {
        let keys: Vec<SigningKey> = (0..n).map(|i| SigningKey::from([i as u8 + 1; 32])).collect();
        let roster = keys.iter().enumerate().map(|(i, k)| SortedRosterMember {
            hot_key: zcash_primitives::bft::scheme::PublicKey::Ed25519(PubKeyID(VerificationKeyBytes::from(k).into()).0),
            key_version: 0,
            pub_key: PubKeyID(VerificationKeyBytes::from(k).into()), stake: 1, cumulative_stake: i as u64 + 1 }).collect();
        (keys, roster)
    }

    fn sim_engine(keys: &[SigningKey], roster: &[SortedRosterMember], i: usize, round: u32) -> TMState {
        let mut node = split_engine(keys, roster, i, None);
        node.round = round;
        node
    }

    /// A signed chunk or vote at height 0, as `check_and_incorporate_msg` takes it.
    struct SimItem {
        round: u32,
        chunk_i: usize,
        value_id: ValueId,
        valid_round: i64,
        signer: usize,
        packet_type: u8,
        data: Vec<u8>,
        sig: TMSig,
    }

    fn sim_vote(keys: &[SigningKey], roster: &[SortedRosterMember], round: u32, is_precommit: bool, signer: usize, value_id: ValueId) -> SimItem {
        let data = make_vote_sign_datas(roster[signer].pub_key, is_precommit, BftHeight64(0), round, value_id)[(value_id != ValueId::NIL) as usize].to_vec();
        let sig = TMSig(sign_with_namespace(&keys[signer], &data, &VoteNamespace::NIL));
        SimItem { round, chunk_i: 0, value_id, valid_round: -2, signer, packet_type: PACKET_TYPE_PREVOTE_SIGNATURES + is_precommit as u8, data, sig }
    }

    fn sim_chunks(keys: &[SigningKey], proposer: usize, value: &BlockValue, value_id: ValueId, round: u32, valid_round: i64) -> Vec<SimItem> {
        (0..value.chunks_n()).map(|chunk_i| {
            let (data, sig) = chunk_msg(&keys[proposer], &VoteNamespace::NIL, value, value_id, round, valid_round, chunk_i);
            SimItem { round, chunk_i, value_id, valid_round, signer: proposer, packet_type: PACKET_TYPE_PROPOSAL_CHUNK, data, sig }
        }).collect()
    }

    fn sim_proposal(rng: &mut SimRng, keys: &[SigningKey], roster: &[SortedRosterMember], round: u32, chunks_n: usize) -> (ValueId, Vec<SimItem>) {
        let proposer = TMState::proposer_from_height_round(&HashKeys::default(), roster, ROSTER_MAX_N, BftHeight64(0), round).0.unwrap();
        let size = (chunks_n - 1) * PROPOSAL_CHUNK_DATA_SIZE + rng.random_range(1..=PROPOSAL_CHUNK_DATA_SIZE);
        let value = BlockValue((0..size).map(|_| rng.random()).collect());
        let value_id = value.id_from_value(&HashKeys::default());
        let valid_round = if round == 0 { -1 } else { rng.random_range(-1..round as i64) };
        (value_id, sim_chunks(keys, proposer, &value, value_id, round, valid_round))
    }

    fn sim_put(node: &mut TMState, roster: &[SortedRosterMember], item: &SimItem) {
        let status = node.check_and_incorporate_msg(BftHeight64(0), item.round, item.chunk_i, item.value_id, item.valid_round, roster,
            item.signer, item.packet_type, &item.data, item.sig);
        assert_ne!(status, MsgStatus::Fail, "{} of round {} by {} was refused", packet_name_from_tag(item.packet_type), item.round, item.signer);
    }

    fn sim_holdings(node: &TMState) -> Vec<HaveRound> {
        node.rounds_data.iter().filter(|rd| rd.height == node.height).map(HaveRound::of).collect()
    }

    fn sim_has_vote(node: &TMState, round: u32, is_precommit: usize, value_id: ValueId, roster_i: usize) -> bool {
        node.rounds_data.iter().find(|rd| (rd.height, rd.round) == (node.height, round))
            .is_some_and(|rd| HaveRound::of(rd).has_vote(is_precommit, value_id, roster_i))
    }

    /// One direction of a link: what is sent queues and leaves at `capacity` bytes a tick, then
    /// arrives `latency` ticks later, unless it is lost on the way before GST.
    struct SimLink {
        capacity: usize,
        latency: u64,
        credit: usize,
        outbox: std::collections::VecDeque<Vec<u8>>,
        outbox_bytes: usize,
        in_flight: std::collections::VecDeque<(u64, Vec<u8>)>,
    }

    #[derive(Debug, Default)]
    struct SimCoverage {
        losses: usize,
        gated: usize,
        partial: usize,
        equivocations: usize,
        cuts: usize,
    }

    struct Sim {
        roster: Vec<SortedRosterMember>,
        nodes: Vec<TMState>,
        /// `peers[i][j]` is node `i`'s Peer for node `j`.
        peers: Vec<Vec<Peer>>,
        links: Vec<Vec<Option<SimLink>>>,
        loss: f64,
        /// Before GST nothing crosses between nodes on different sides.
        side: Vec<u8>,
        /// A node that is down sends nothing, and what reaches it is lost.
        down: Vec<bool>,
        gst: u64,
        tick: u64,
        rng: SimRng,
        cov: SimCoverage,
    }

    /// Links among `members` of `n` nodes: a ring plus random chords if `partial`, else every pair.
    /// A partial mesh of four or more always lacks a pair. Nodes outside `members` have no links.
    fn sim_links(rng: &mut SimRng, n: usize, members: &[usize], partial: bool, capacity: std::ops::RangeInclusive<usize>, cov: &mut SimCoverage) -> Vec<Vec<Option<SimLink>>> {
        let m = members.len();
        let mut linked = vec![vec![false; n]; n];
        let q: f64 = if partial { rng.random_range(0.0..0.5) } else { 1.0 };
        for a in 0..m {
            for b in a + 1..m {
                if !partial || b == a + 1 || (a == 0 && b == m - 1) || rng.random_bool(q) {
                    linked[members[a]][members[b]] = true;
                    linked[members[b]][members[a]] = true;
                }
            }
        }
        if partial && m >= 4 && members.iter().all(|&i| members.iter().all(|&j| i == j || linked[i][j])) {
            linked[members[0]][members[2]] = false;
            linked[members[2]][members[0]] = false;
        }
        let mut links: Vec<Vec<Option<SimLink>>> = (0..n).map(|_| (0..n).map(|_| None).collect()).collect();
        for &i in members {
            for &j in members {
                if i == j { continue; }
                if !linked[i][j] { cov.partial += 1; continue; }
                links[i][j] = Some(SimLink {
                    capacity: rng.random_range(capacity.clone()), latency: rng.random_range(1..=3), credit: 0,
                    outbox: Default::default(), outbox_bytes: 0, in_flight: Default::default(),
                });
            }
        }
        links
    }

    fn sim_deliver(node: &mut TMState, roster: &[SortedRosterMember], peer: &mut Peer, tick: u64, packet: &[u8]) {
        let mut body = packet;
        let header = PacketHeader::read_from(&mut body).expect("a BFT packet");
        assert_eq!(header.has_status(), header.type_() != PACKET_TYPE_HAVE, "{} with a status: {}", packet_name_from_tag(header.type_()), header.has_status());
        if header.has_status() {
            let status = PacketStatus::read_from(&mut body).expect("a status");
            peer.latest_status_request_height = Some(status.height);
            peer.latest_status = Some(status);
        }
        assert!(take_consensus_packet(node, roster, peer, tick, header.type_(), body), "{} is not a consensus packet", packet_name_from_tag(header.type_()));
    }

    /// One tick: every node gossips to every peer it has a link to, links carry what they can,
    /// and what arrives is taken in. Returns the bytes of chunks and votes sent.
    fn sim_step(sim: &mut Sim) -> usize {
        let n = sim.nodes.len();
        let mut data_bytes = 0;
        let mut out = Vec::new();
        for i in 0..n {
            if sim.down[i] { continue; }
            let rounds = gossip_rounds_of(&sim.nodes[i]);

            for j in 0..n {
                let Some(link) = sim.links[i][j].as_mut() else { continue; };
                let backlog = link.outbox_bytes;
                if backlog >= PROPOSAL_PACKET_SIZE { sim.cov.gated += 1; }
                let sent = gossip_to_peer(&mut sim.nodes[i], &sim.roster, &rounds, &mut sim.peers[i][j], sim.roster[j].pub_key, sim.tick, backlog as u64, &mut out);
                assert!(sent.have_bytes <= PROPOSAL_PACKET_SIZE);
                assert!(sent.data_bytes <= GOSSIP_BYTES_PER_PEER_TICK.saturating_sub(backlog + sent.have_bytes),
                    "tick {}: {i} sent {j} {} bytes with {backlog} queued and a {}-byte HAVE", sim.tick, sent.data_bytes, sent.have_bytes);
                data_bytes += sent.data_bytes;
                for packet in out.drain(..) {
                    assert!(packet.len() <= PROPOSAL_PACKET_SIZE, "a {}-byte packet", packet.len());
                    link.outbox_bytes += packet.len();
                    link.outbox.push_back(packet);
                }
            }
        }
        for i in 0..n {
            for j in 0..n {
                let Some(link) = sim.links[i][j].as_mut() else { continue; };
                link.credit += link.capacity;
                while link.outbox.front().is_some_and(|packet| packet.len() <= link.credit) {
                    let packet = link.outbox.pop_front().unwrap();
                    link.credit       -= packet.len();
                    link.outbox_bytes -= packet.len();
                    if sim.tick < sim.gst {
                        if sim.side[i] != sim.side[j] { sim.cov.cuts += 1; continue; }
                        if sim.rng.random_bool(sim.loss) { sim.cov.losses += 1; continue; }
                    }
                    link.in_flight.push_back((sim.tick + link.latency, packet));
                }
                if link.outbox.is_empty() { link.credit = 0; }
            }
        }
        for i in 0..n {
            for j in 0..n {
                while let Some(link) = sim.links[i][j].as_mut() && link.in_flight.front().is_some_and(|&(at, _)| at <= sim.tick) {
                    let (_, packet) = link.in_flight.pop_front().unwrap();
                    if sim.down[j] { continue; }
                    sim_deliver(&mut sim.nodes[j], &sim.roster, &mut sim.peers[j][i], sim.tick, &packet);
                }
            }
        }
        sim.tick += 1;
        data_bytes
    }

    fn sim_new(nodes: Vec<TMState>, roster: &[SortedRosterMember], links: Vec<Vec<Option<SimLink>>>, loss: f64, gst: u64, rng: SimRng) -> Sim {
        let n = nodes.len();
        Sim {
            roster: roster.to_vec(), nodes, peers: (0..n).map(|_| (0..n).map(|_| Peer::default()).collect()).collect(),
            links, loss, side: vec![0; n], down: vec![false; n], gst, tick: 0, rng, cov: SimCoverage::default(),
        }
    }

    /// Runs 64 ticks, then asserts 40 more send no chunk or vote.
    fn sim_assert_quiet(sim: &mut Sim, case_str: &str) {
        for _ in 0..64 { sim_step(sim); }
        for _ in 0..40 {
            let data_bytes = sim_step(sim);
            assert_eq!(data_bytes, 0, "{case_str}: every node holds everything, yet tick {} sent {data_bytes} bytes of chunks and votes", sim.tick - 1);
        }
    }

    /// One case of `gossip_reaches_every_node_within_budget_and_then_goes_quiet`. The nodes are at
    /// height 0 and round `cur`, and never run the state machine: this is about what reaches whom.
    /// Feature 0 links them by a partial mesh, 1 by slow links, 2 adds a finalizer that votes for
    /// two values in every step, 3 loses packets before GST.
    fn gossip_sim_case(seed: u64, case: u64, cov: &mut SimCoverage) {
        let mut rng = SimRng::seed_from_u64(seed ^ case.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let feature = case % 4;
        let n = rng.random_range(4..=7usize).min(ROSTER_MAX_N);
        let (keys, roster) = sim_finalizers(n);
        let threshold = decision_threshold(n as u64, false) as usize;
        let cur: u32 = if feature == 1 { 3 } else { rng.random_range(0..=3) };
        let equivocator = (feature == 2).then(|| rng.random_range(0..n));
        let focus_signer = loop { let i = rng.random_range(0..n); if Some(i) != equivocator { break i; } };
        let hold_p: f64 = if feature == 1 { 0.5 } else { rng.random_range(0.0..0.6) };
        let w0 = ValueId([0xA0; 32]);

        let mut items: Vec<SimItem> = Vec::new();
        let mut proposal_ids = vec![ValueId::NIL; cur as usize + 1];
        for round in 0..=cur {
            if round != cur && rng.random_bool(0.2) { continue; }
            let w = ValueId([0xB0 + round as u8; 32]);
            if feature == 1 || rng.random_bool(0.7) {
                let chunks_n = if feature == 1 { 3 } else { rng.random_range(1..=3) };
                let (value_id, chunks) = sim_proposal(&mut rng, &keys, &roster, round, chunks_n);
                proposal_ids[round as usize] = value_id;
                items.extend(chunks);
            }
            let proposal_id = proposal_ids[round as usize];
            for is_precommit in [false, true] {
                // A quorum of precommits for another value would replace the proposal, at each node
                // when it got there. Which nodes see that first is not what this test is about.
                let mut others_n: HashMap<ValueId, usize> = HashMap::new();
                for signer in 0..n {
                    if is_precommit && round == cur && signer == focus_signer { continue; }
                    let mut values = Vec::new();
                    let choice = rng.random_range(0..4);
                    if choice & 1 != 0 { values.push(ValueId::NIL); }
                    if choice & 2 != 0 {
                        values.push(if proposal_id != ValueId::NIL && rng.random_bool(0.7) { proposal_id } else if rng.random_bool(0.5) { w0 } else { w });
                    }
                    if Some(signer) == equivocator {
                        values.retain(|&value_id| value_id == ValueId::NIL);
                        values.extend([if proposal_id != ValueId::NIL { proposal_id } else { w0 }, w]);
                        cov.equivocations += 1;
                    }
                    for value_id in values {
                        if is_precommit && proposal_id != ValueId::NIL && value_id != ValueId::NIL && value_id != proposal_id {
                            let others = others_n.entry(value_id).or_default();
                            if *others + 1 >= threshold { continue; }
                            *others += 1;
                        }
                        items.push(sim_vote(&keys, &roster, round, is_precommit, signer, value_id));
                    }
                }
            }
        }
        let focus_value = if proposal_ids[cur as usize] != ValueId::NIL { proposal_ids[cur as usize] } else { w0 };
        let focus = sim_vote(&keys, &roster, cur, true, focus_signer, focus_value);

        let mut nodes: Vec<TMState> = (0..n).map(|i| sim_engine(&keys, &roster, i, cur)).collect();
        for (i, node) in nodes.iter_mut().enumerate() {
            let mut held: Vec<&SimItem> = items.iter().filter(|item| item.signer == i || rng.random_bool(hold_p)).collect();
            held.shuffle(&mut rng);
            for item in held { sim_put(node, &roster, item); }
        }
        let mut oracle = sim_engine(&keys, &roster, 0, cur);
        for item in &items { sim_put(&mut oracle, &roster, item); }
        sim_put(&mut oracle, &roster, &focus);
        let truth = sim_holdings(&oracle);

        let gst = rng.random_range(10..120u64);
        let loss = if feature == 3 { rng.random_range(0.2..0.5) } else { 0.0 };
        let links = sim_links(&mut rng, n, &(0..n).collect::<Vec<_>>(), feature == 0, if feature == 1 { 1500..=2500 } else { 20_000..=60_000 }, cov);
        let min_capacity = links.iter().flatten().flatten().map(|link| link.capacity).min().unwrap();
        let max_latency  = links.iter().flatten().flatten().map(|link| link.latency).max().unwrap();
        let case_str = format!("case {case} (feature {feature}): {n} nodes at round {cur}, {} items, GST at tick {gst}, loss {loss:.2}, capacity from {min_capacity}, latency up to {max_latency}", items.len());
        let mut sim = sim_new(nodes, &roster, links, loss, gst, rng);

        while sim.tick < gst { sim_step(&mut sim); }

        // The Gossip property: a vote a correct node holds at GST reaches every correct node within
        // a bound. A hop waits a tick for the sender's turn, a few more for its queue to fall below
        // the budget, then for that queue to drain, then for the link's latency. The first HAVEs
        // after GST may still be on their way.
        sim_put(&mut sim.nodes[focus_signer], &roster, &focus);
        let hop_ticks = 6 + max_latency + (GOSSIP_BYTES_PER_PEER_TICK + 3 * PROPOSAL_PACKET_SIZE).div_ceil(min_capacity) as u64;
        let focus_deadline = gst + (n as u64 - 1) * hop_ticks + HAVE_REFRESH_TICKS + max_latency + 2;
        while !(0..n).all(|i| sim_has_vote(&sim.nodes[i], cur, 1, focus_value, focus_signer)) {
            assert!(sim.tick <= focus_deadline, "{case_str}: the precommit made at GST had not reached every node by tick {focus_deadline}");
            sim_step(&mut sim);
        }

        while (0..n).any(|i| sim_holdings(&sim.nodes[i]) != truth) {
            assert!(sim.tick <= gst + 3000, "{case_str}: some node still lacks something at tick {}", sim.tick);
            sim_step(&mut sim);
        }
        sim_assert_quiet(&mut sim, &case_str);
        cov.losses += sim.cov.losses;
        cov.gated  += sim.cov.gated;
    }

    /// Finalizers whose chunks and votes are spread across a few rounds gossip until every node
    /// holds all of them: whatever one holds at GST reaches the rest within a bound, nothing sent
    /// to a peer in a tick exceeds its budget less what is queued to it, and once all hold
    /// everything only HAVEs are sent.
    #[test]
    fn gossip_reaches_every_node_within_budget_and_then_goes_quiet() {
        let seed = gossip_fuzz_seed();
        let cases = gossip_fuzz_cases();
        let mut cov = SimCoverage::default();
        for case in 0..cases { gossip_sim_case(seed, case, &mut cov); }
        eprintln!("gossip coverage: {cov:?}");
        if cases >= 4 {
            assert!(cov.losses > 0 && cov.gated > 0 && cov.partial > 0 && cov.equivocations > 0, "a feature went unexercised: {cov:?}");
        }
    }

    /// A node a height behind holds some of the round that decided it; its peers have moved on
    /// and hold that round only as a decision. They send it the proposal and precommits until it
    /// holds all of them, and then nothing.
    #[test]
    fn gossip_brings_a_node_behind_the_decision_and_then_goes_quiet() {
        let seed = gossip_fuzz_seed();
        for case in 0..gossip_fuzz_cases() {
            let mut rng = SimRng::seed_from_u64(!seed ^ case.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let n = rng.random_range(4..=7usize).min(ROSTER_MAX_N);
            let (keys, roster) = sim_finalizers(n);
            let threshold = decision_threshold(n as u64, false) as usize;
            let round = rng.random_range(0..=3u32);
            let chunks_n = rng.random_range(1..=3);
            let (value_id, mut items) = sim_proposal(&mut rng, &keys, &roster, round, chunks_n);
            let mut signers: Vec<usize> = (0..n).collect();
            signers.shuffle(&mut rng);
            let yes_n = rng.random_range(threshold..=n);
            for (k, &signer) in signers.iter().enumerate() {
                if k < yes_n { items.push(sim_vote(&keys, &roster, round, true, signer, value_id)); }
                else if rng.random_bool(0.5) { items.push(sim_vote(&keys, &roster, round, true, signer, ValueId::NIL)); }
                if rng.random_bool(0.5) { items.push(sim_vote(&keys, &roster, round, false, signer, value_id)); }
            }
            let mut decider = sim_engine(&keys, &roster, 1, round);
            for item in &items { sim_put(&mut decider, &roster, item); }
            let decided = decider.rounds_data[0].clone();
            let truth = HaveRound::of(&decided);

            let mut behind = sim_engine(&keys, &roster, 0, round);
            let mut held: Vec<&SimItem> = items.iter().filter(|_| rng.random_bool(0.4)).collect();
            held.shuffle(&mut rng);
            for item in held { sim_put(&mut behind, &roster, item); }
            let mut nodes = vec![behind];
            for i in 1..n {
                let mut node = sim_engine(&keys, &roster, i, 0);
                node.height = BftHeight64(1);
                node.recent_commit_round_cache.push(decided.clone());
                nodes.push(node);
            }

            let gst  = rng.random_range(0..60u64);
            let loss = rng.random_range(0.0..0.4);
            let links = sim_links(&mut rng, n, &(0..n).collect::<Vec<_>>(), false, 1500..=40_000, &mut SimCoverage::default());
            let case_str = format!("case {case}: {n} nodes, decided at round {round}, GST at tick {gst}, loss {loss:.2}");
            let mut sim = sim_new(nodes, &roster, links, loss, gst, rng);

            let holds_decision = |node: &TMState| node.rounds_data.iter().find(|rd| (rd.height, rd.round) == (BftHeight64(0), round)).is_some_and(|rd| {
                let have = HaveRound::of(rd);
                have.proposal_id == truth.proposal_id && have.chunks_n == truth.chunks_n && have.chunk_bits == truth.chunk_bits &&
                (0..n).all(|i| !bits_get(&truth.nil[1], i) || bits_get(&have.nil[1], i)) &&
                truth.values.iter().all(|(value_id, bits)| (0..n).all(|i| !bits_get(&bits[1], i) || have.has_vote(1, *value_id, i)))
            });
            while !holds_decision(&sim.nodes[0]) {
                assert!(sim.tick <= gst + 2000, "{case_str}: the node behind still lacks part of the decision at tick {}", sim.tick);
                sim_step(&mut sim);
            }
            sim_assert_quiet(&mut sim, &case_str);
        }
    }

    /// Runs a node's step timeouts on the sim's clock, a tick being the send loop's. Tests share
    /// one process clock, so a sim cannot supply it; instead a timeout first seen gets a deadline
    /// in ticks and is moved out of the real clock's reach, and once that tick comes it is made
    /// due, so the next `bft_update` takes it.
    fn sim_timeouts(node: &mut TMState, deadlines: &mut HashMap<(u64, u32, u8), u64>, tick: u64) {
        let now = zebra_debug_time::instant_now();
        for rd in &mut node.rounds_data {
            let Some(timeout) = rd.active_timeout.as_mut() else { continue; };
            let left = timeout.time.saturating_duration_since(now);
            let due = *deadlines.entry((timeout.height.0, timeout.round, timeout.step as u8))
                .or_insert(tick + left.as_nanos().div_ceil(TICK_DURATION.as_nanos()) as u64);
            timeout.time = if tick >= due { now } else { now + std::time::Duration::from_secs(1 << 20) };
        }
    }

    /// An engine like `split_engine`'s whose proposals differ each time and take their sizes in
    /// turn from `sizes`, counting the strict quorum or `2f+1` at every height.
    fn sim_live_engine(keys: &[SigningKey], roster: &[SortedRosterMember], i: usize, sizes: Vec<usize>, strict_quorum: bool) -> TMState {
        let proposals = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let decided_roster = roster.to_vec();
        let mut node = TMState::init(
            keys[i].clone(), roster[i].pub_key, 0, ROSTER_MAX_N,
            ClosureToProposeNewBlock(Arc::new(move || {
                let k = proposals.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let value = BlockValue((0..sizes[k % sizes.len()]).map(|b| (b ^ k.wrapping_mul(31) ^ i.wrapping_mul(101)) as u8).collect());
                Box::pin(async move { Some(value) })
            })),
            ClosureToValidateProposedBlock(Arc::new(|_| Box::pin(async { (TMStatus::Pass, TMStatusReason::None) }))),
            ClosureToPushDecidedBlock::echo(decided_roster.clone(), VoteNamespace::NIL, strict_quorum),
            ClosureToUpdatePeers(Arc::new(|_| Box::pin(async {}))),
            ClosureToAccessBft(Arc::new(|_, _| Box::pin(async {}))),
            ClosureToFetchDecidedRound(Arc::new(|_| None)),
            ClosureToWriteWal(Arc::new(|_, _| Box::pin(async { true }))),
        );
        node.strict_quorum = strict_quorum;
        node
    }

    #[derive(Debug, Default)]
    struct LiveCoverage {
        strict: usize,
        silent: usize,
        partial: usize,
        losses: usize,
        cuts: usize,
        gated: usize,
        late_rounds: usize,
        undecided_at_gst: usize,
        most_ticks_after_gst: u64,
        flood_kept: usize,
        flood_refused: usize,
    }

    const LIVE_HEIGHTS: u64 = 3;
    /// Some six times the most that 96 cases took, so gossip that delivers but slowly fails too.
    const LIVE_TICKS_PER_HEIGHT: u64 = 300;

    fn sim_live_tick(sim: &mut Sim, rt: &tokio::runtime::Runtime, members: &[usize], rosters: &mut [Vec<SortedRosterMember>], deadlines: &mut [HashMap<(u64, u32, u8), u64>]) {
        for &i in members {
            sim_timeouts(&mut sim.nodes[i], &mut deadlines[i], sim.tick);
            rt.block_on(sim.nodes[i].bft_update(&mut rosters[i]));
            sim_timeouts(&mut sim.nodes[i], &mut deadlines[i], sim.tick);
        }
        sim_step(sim);
    }

    /// Votes a silent finalizer signs for rounds of its choosing at a running node's height: up to
    /// `MAX_ROUNDS_AHEAD` above the node's round, just past that, and anywhere beyond. Those past it
    /// are refused and leave no round behind; the rest are taken in and gossiped like any vote. No
    /// node ever holds a round of its height further ahead of its own than that.
    fn sim_flood(sim: &mut Sim, keys: &[SigningKey], rosters: &[Vec<SortedRosterMember>], members: &[usize], flooder: usize, cov: &mut LiveCoverage) {
        if sim.rng.random_bool(0.1) {
            for _ in 0..sim.rng.random_range(1..=3) {
                let i = members[sim.rng.random_range(0..members.len())];
                let node = &mut sim.nodes[i];
                let (height, edge) = (node.height, node.round.saturating_add(MAX_ROUNDS_AHEAD));
                let round = match sim.rng.random_range(0..4) {
                    0 => sim.rng.random_range(node.round + 1..=edge),
                    1 => edge,
                    2 => edge + 1 + sim.rng.random_range(0..4),
                    _ => sim.rng.random_range(edge + 1..=u32::MAX),
                };
                let is_precommit = sim.rng.random_bool(0.5);
                let value_id = if sim.rng.random_bool(0.5) { ValueId::NIL } else { ValueId([sim.rng.random_range(1..=255u8); 32]) };
                let data = make_vote_sign_datas(rosters[i][flooder].pub_key, is_precommit, height, round, value_id)[(value_id != ValueId::NIL) as usize];
                let sig = TMSig(sign_with_namespace(&keys[flooder], &data, &node.vote_namespace));
                let rounds_n = node.rounds_data.len();
                let status = node.check_and_incorporate_msg(height, round, 0, value_id, -2, &rosters[i], flooder,
                    PACKET_TYPE_PREVOTE_SIGNATURES + is_precommit as u8, &data, sig);
                if round > edge {
                    assert_eq!((status, node.rounds_data.len()), (MsgStatus::Fail, rounds_n), "node {i} at round {} took a vote for round {round}", node.round);
                    cov.flood_refused += 1;
                } else {
                    cov.flood_kept += 1;
                }
            }
        }
        for &i in members {
            let node = &sim.nodes[i];
            let furthest = node.rounds_data.iter().filter(|rd| rd.height == node.height).map(|rd| rd.round).max().unwrap_or(0);
            assert!(furthest <= node.round.saturating_add(MAX_ROUNDS_AHEAD), "node {i} at round {}.{} holds round {furthest}", node.height, node.round);
        }
    }

    /// One case of `gossip_lets_the_state_machine_decide_heights`. Feature 0 is a full mesh, 1 a
    /// partial one, 2 slow links, 3 heavy loss before GST, 4 a partition before GST with no quorum
    /// on either side; any case may have finalizers that never run, and the first of those floods the
    /// others with votes for rounds far ahead (`sim_flood`).
    fn gossip_live_case(seed: u64, case: u64, cov: &mut LiveCoverage) {
        let mut rng = SimRng::seed_from_u64(seed ^ case.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x11FE);
        let feature = case % 5;
        // At least four run in a partial mesh, so it always lacks a pair.
        let n = rng.random_range(if feature == 1 { 5 } else { 4 }..=7usize).min(ROSTER_MAX_N);
        let (keys, roster) = sim_finalizers(n);
        // A partition with no quorum on either side needs the strict quorum: `2f+1` of five or six
        // fits on both sides of some split.
        let strict_quorum = feature == 4 || case % 2 == 1;
        cov.strict += strict_quorum as usize;
        let threshold = decision_threshold(n as u64, strict_quorum) as usize;
        let most_silent = (n - threshold).min(TMState::f_from_n(n as u64) as usize);
        let silent_n = rng.random_range(if case % 3 == 2 { 1 } else { 0 }..=most_silent);
        let mut order: Vec<usize> = (0..n).collect();
        order.shuffle(&mut rng);
        let mut members = order[silent_n..].to_vec();
        members.sort();
        cov.silent += silent_n;

        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let mut deadlines: Vec<HashMap<(u64, u32, u8), u64>> = vec![HashMap::new(); n];
        let mut rosters = vec![roster.clone(); n];
        let nodes: Vec<TMState> = (0..n).map(|i| {
            let sizes = (0..4).map(|_| rng.random_range(1..=3 * PROPOSAL_CHUNK_DATA_SIZE)).collect();
            let mut node = sim_live_engine(&keys, &roster, i, sizes, strict_quorum);
            if members.contains(&i) {
                rt.block_on(node.start_round(&roster, zebra_debug_time::instant_now(), 0));
                sim_timeouts(&mut node, &mut deadlines[i], 0);
            }
            node
        }).collect();

        let gst = rng.random_range(if feature >= 3 { 20 } else { 0 }..300u64);
        let loss = if feature == 3 { rng.random_range(0.5..0.95) } else { 0.0 };
        let mut side = vec![0u8; n];
        if feature == 4 {
            // Each side short of a quorum: neither decides, nor, lacking 2f+1 prevotes of any kind,
            // even starts its prevote timeout, until GST lets the old votes through.
            let mut shuffled = members.clone();
            shuffled.shuffle(&mut rng);
            let a_n = rng.random_range(members.len() + 1 - threshold..threshold);
            for &i in &shuffled[..a_n] { side[i] = 1; }
        }
        let mut link_cov = SimCoverage::default();
        let links = sim_links(&mut rng, n, &members, feature == 1, if feature == 2 { 1500..=2500 } else { 20_000..=60_000 }, &mut link_cov);
        let case_str = format!("case {case} (feature {feature}): {n} finalizers, {silent_n} silent, quorum {threshold}, GST at tick {gst}, loss {loss:.2}, sides {side:?}");
        let mut sim = sim_new(nodes, &roster, links, loss, gst, rng);
        sim.side = side;

        let flooder = order[..silent_n].first().copied();
        let tick = |sim: &mut Sim, rosters: &mut Vec<Vec<SortedRosterMember>>, deadlines: &mut Vec<HashMap<(u64, u32, u8), u64>>, cov: &mut LiveCoverage| {
            sim_live_tick(sim, &rt, &members, rosters, deadlines);
            if let Some(flooder) = flooder { sim_flood(sim, &keys, rosters, &members, flooder, cov); }
        };
        while sim.tick < gst { tick(&mut sim, &mut rosters, &mut deadlines, &mut *cov); }
        let at_gst = members.iter().map(|&i| sim.nodes[i].height).max().unwrap();
        if at_gst == BftHeight64(0) { cov.undecided_at_gst += 1; }
        let target = BftHeight64(at_gst.0 + LIVE_HEIGHTS);
        let deadline = gst + LIVE_HEIGHTS * LIVE_TICKS_PER_HEIGHT;
        while !members.iter().all(|&i| sim.nodes[i].height >= target) {
            assert!(sim.tick <= deadline, "{case_str}: at tick {} the running finalizers are at heights {:?}, rounds {:?}, short of {target}",
                sim.tick, members.iter().map(|&i| sim.nodes[i].height).collect::<Vec<_>>(), members.iter().map(|&i| sim.nodes[i].round).collect::<Vec<_>>());
            tick(&mut sim, &mut rosters, &mut deadlines, &mut *cov);
        }

        for h in 0..target.index() {
            let decided: Vec<(u32, ValueId)> = members.iter().map(|&i| {
                let rd = &sim.nodes[i].recent_commit_round_cache[h];
                assert_eq!(rd.height, BftHeight64(h as u64), "{case_str}: node {i}'s decision cache is out of order");
                (rd.round, rd.proposal_id)
            }).collect();
            assert!(decided.iter().all(|d| d.1 == decided[0].1), "{case_str}: height {h} decided differently: {decided:?}");
            cov.late_rounds += decided.iter().filter(|d| d.0 > 0).count();
        }
        cov.partial += link_cov.partial;
        cov.losses  += sim.cov.losses;
        cov.cuts    += sim.cov.cuts;
        cov.gated   += sim.cov.gated;
        cov.most_ticks_after_gst = cov.most_ticks_after_gst.max(sim.tick - gst);
    }

    /// Real engines run the state machine over simulated links, deciding by the gossip alone: every
    /// finalizer that runs decides three more heights within a bound after GST, all decide the same
    /// value at each height, and no tick's data to a peer exceeds its budget less what is queued to it.
    #[test]
    fn gossip_lets_the_state_machine_decide_heights() {
        let seed = gossip_fuzz_seed();
        let cases = gossip_fuzz_cases();
        let mut cov = LiveCoverage::default();
        for case in 0..cases { gossip_live_case(seed, case, &mut cov); }
        eprintln!("gossip live coverage: {cov:?}");
        if cases >= 8 {
            assert!(cov.strict > 0 && cov.strict < cases as usize && cov.silent > 0 && cov.partial > 0 && cov.losses > 0 && cov.cuts > 0 && cov.gated > 0 && cov.late_rounds > 0 && cov.undecided_at_gst > 0 &&
                cov.flood_kept > 0 && cov.flood_refused > 0,
                "a feature went unexercised: {cov:?}");
        }
    }

    /// What a finalizer's host keeps across its restarts: the WAL records tenderlink stored, and,
    /// for the test only, every decision any of its runs pushed. While `fail_every` is nonzero,
    /// every `fail_every`th write fails, as on a full or failing disk.
    #[derive(Default)]
    struct SimStore {
        wal: std::collections::BTreeMap<BftHeight64, Vec<u8>>,
        decided: Vec<(u64, ValueId)>,
        fail_every: u64,
        writes: u64,
        failed: u64,
    }

    /// `sim_live_engine`'s engine, storing its WAL records in `store` (or nowhere when `keep_wal`
    /// is false) and logging its decisions there.
    fn sim_restartable_engine(keys: &[SigningKey], roster: &[SortedRosterMember], i: usize, sizes: Vec<usize>, strict_quorum: bool,
                              store: &Arc<Mutex<SimStore>>, keep_wal: bool) -> TMState {
        let mut node = sim_live_engine(keys, roster, i, sizes, strict_quorum);
        let decided_roster = roster.to_vec();
        let decisions = Arc::clone(store);
        node.push_block_closure = ClosureToPushDecidedBlock(Arc::new(move |block, fat_pointer| {
            let height = u64::from_le_bytes(fat_pointer.vote_for_block_without_finalizer_public_key[32..40].try_into().unwrap());
            decisions.lock().unwrap().decided.push((height, block.id_from_value(&HashKeys::default())));
            let roster = decided_roster.clone();
            Box::pin(async move { HostTip { height: BftHeight64(height), certificate: fat_pointer, next_roster: roster, next_vote_namespace: VoteNamespace::NIL, next_strict_quorum: strict_quorum } })
        }));
        let records = Arc::clone(store);
        node.write_wal_closure = ClosureToWriteWal(Arc::new(move |height, record| {
            let mut store = records.lock().unwrap();
            store.writes += 1;
            let stored = store.fail_every == 0 || store.writes % store.fail_every != 0;
            if !stored { store.failed += 1; } else if keep_wal { store.wal.insert(height, record); }
            Box::pin(async move { stored })
        }));
        node
    }

    /// Every vote the finalizers have taken in so far, checked against every vote seen before:
    /// an `honest` finalizer never signs two votes in one step of a round, whichever node saw them
    /// and in whichever of its runs it signed them. Votes reach a node's round data only once
    /// their signatures check, so this reads what was really signed. A NIL vote and a value vote
    /// in one step count as two. Returns how many times a finalizer that is not `honest` did sign
    /// two.
    fn sim_check_votes(sim: &Sim, honest: &[bool], signed: &mut HashMap<(u64, u32, usize, usize), ValueId>, case_str: &str) -> usize {
        let mut double_votes = 0;
        for (observer, node) in sim.nodes.iter().enumerate() {
            for rd in &node.rounds_data {
                for signer in 0..rd.msg_val_sigs.len().min(honest.len()) {
                    for step in 0..2 {
                        let (value_id, sig) = rd.msg_val_sigs[signer][step];
                        let nil = rd.msg_nil_sigs.get(signer).is_some_and(|sigs| sigs[step] != TMSig::NIL);
                        let (other_id, other_sig) = rd.other_vote(signer, step);
                        let mut votes = Vec::new();
                        if sig != TMSig::NIL { votes.push(value_id); }
                        if nil { votes.push(ValueId::NIL); }
                        if other_sig != TMSig::NIL { votes.push(other_id); }
                        if !honest[signer] {
                            double_votes += (votes.len() > 1) as usize;
                            continue;
                        }
                        let step_str = if step == 1 { "precommit" } else { "prevote" };
                        for vote in votes {
                            let first = *signed.entry((rd.height.0, rd.round, step, signer)).or_insert(vote);
                            assert_eq!(first, vote, "{case_str}: at tick {} node {observer} holds node {signer}'s {step_str} for {vote} in round {}.{}, \
                                after it signed one for {first}", sim.tick, rd.height, rd.round);
                        }
                    }
                }
            }
        }
        double_votes
    }

    /// Ends node `i`'s connections, as its crash would: what is queued or in flight either way is
    /// lost, and each side forgets what it knew of the other.
    fn sim_cut_sessions(sim: &mut Sim, i: usize) {
        for j in 0..sim.nodes.len() {
            for (a, b) in [(i, j), (j, i)] {
                if let Some(link) = sim.links[a][b].as_mut() {
                    link.outbox.clear();
                    link.outbox_bytes = 0;
                    link.in_flight.clear();
                    link.credit = 0;
                }
                sim.peers[a][b] = Peer::default();
            }
        }
    }

    #[derive(Debug, Default)]
    struct RestartCoverage {
        strict: usize,
        crashes: usize,
        all_crashes: usize,
        quorum_crashes: usize,
        lost_decisions: usize,
        resumed_mid_height: usize,
        resumed_locked: usize,
        resumed_ahead: usize,
        late_rounds: usize,
        amnesiac_restarts: usize,
        amnesiac_double_votes: usize,
        unreadable_records: usize,
        failed_writes: u64,
        votes_checked: usize,
    }

    /// One case of `restarted_finalizers_never_decide_two_values_at_a_height`. Before a random
    /// tick, finalizers crash: one at a time, a quorum's worth at once, or all at once, and each
    /// comes back after a random time with what its host kept. A host may also lose the decisions
    /// it stored last, as when a crash comes before the row lands, so its node starts below
    /// heights it voted at. Some hosts fail WAL writes until then. Up to as many finalizers as
    /// the quorum tolerates are faulty: their hosts keep no WAL, so after a restart they forget
    /// what they signed, may sign again against it, and never send their old votes again. Up to
    /// as many honest finalizers as a quorum can do without may find a stored record unreadable on
    /// a restart, damaged or from a newer build, and must sit that height out. Without the WAL, no
    /// finalizer is faulty and every one is held to never signing twice, which should fail.
    fn restart_case(seed: u64, case: u64, keep_wal: bool, cov: &mut RestartCoverage) {
        let mut rng = SimRng::seed_from_u64(seed ^ case.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x3E57A7);
        let n = rng.random_range(4..=7usize).min(ROSTER_MAX_N);
        let (keys, roster) = sim_finalizers(n);
        let strict_quorum = case % 2 == 1;
        cov.strict += strict_quorum as usize;
        let threshold = decision_threshold(n as u64, strict_quorum) as usize;
        let members: Vec<usize> = (0..n).collect();

        // Any two quorums share `2 * threshold - n` finalizers, and safety needs one of them
        // honest, so at most one fewer may be faulty.
        let most_faulty = (2 * threshold).saturating_sub(n + 1).min(TMState::f_from_n(n as u64) as usize);
        let faulty_n = if keep_wal { rng.random_range(0..=most_faulty) } else { 0 };
        let mut order: Vec<usize> = (0..n).collect();
        order.shuffle(&mut rng);
        let honest: Vec<bool> = (0..n).map(|i| !order[..faulty_n].contains(&i)).collect();
        let rotten_n = if keep_wal { rng.random_range(0..=n - threshold) } else { 0 };
        let rotten: Vec<bool> = (0..n).map(|i| order[faulty_n..faulty_n + rotten_n].contains(&i)).collect();

        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let mut deadlines: Vec<HashMap<(u64, u32, u8), u64>> = vec![HashMap::new(); n];
        let mut rosters = vec![roster.clone(); n];
        let stores: Vec<Arc<Mutex<SimStore>>> = (0..n).map(|_| Arc::default()).collect();
        for store in &stores {
            if rng.random_bool(0.3) { store.lock().unwrap().fail_every = rng.random_range(2..=6); }
        }
        let new_engine = |rng: &mut SimRng, i: usize| {
            let sizes = (0..4).map(|_| rng.random_range(1..=3 * PROPOSAL_CHUNK_DATA_SIZE)).collect();
            sim_restartable_engine(&keys, &roster, i, sizes, strict_quorum, &stores[i], keep_wal && honest[i])
        };
        let nodes: Vec<TMState> = (0..n).map(|i| {
            let mut node = new_engine(&mut rng, i);
            rt.block_on(node.start(&roster, Vec::new(), &[], zebra_debug_time::instant_now()));
            sim_timeouts(&mut node, &mut deadlines[i], 0);
            node
        }).collect();

        // Crashes stop at `calm`; GST may come before or after.
        let calm = rng.random_range(80..500u64);
        let gst = rng.random_range(0..calm + 100);
        let loss = if rng.random_bool(0.3) { rng.random_range(0.05..0.4) } else { 0.0 };
        let crash_p = rng.random_range(0.01..0.06);
        let lose_decisions = rng.random_bool(0.5);
        let links = sim_links(&mut rng, n, &members, false, 20_000..=60_000, &mut SimCoverage::default());
        let failing: Vec<u64> = stores.iter().map(|store| store.lock().unwrap().fail_every).collect();
        let case_str = format!("case {case}: {n} finalizers, quorum {threshold}, faulty {:?}, unreadable records {:?}, failing every nth WAL write {failing:?}, \
            calm from tick {calm}, GST at tick {gst}, loss {loss:.2}, crash chance {crash_p:.3}, losing decisions {lose_decisions}",
            &order[..faulty_n], &order[faulty_n..faulty_n + rotten_n]);
        let mut signed: HashMap<(u64, u32, usize, usize), ValueId> = HashMap::new();
        let mut sim = sim_new(nodes, &roster, links, loss, gst, rng);
        let mut up_at: Vec<Option<u64>> = vec![None; n];

        let tick = |sim: &mut Sim, deadlines: &mut [HashMap<(u64, u32, u8), u64>], rosters: &mut [Vec<SortedRosterMember>]| {
            let running: Vec<usize> = (0..n).filter(|&i| !sim.down[i]).collect();
            sim_live_tick(sim, &rt, &running, rosters, deadlines);
        };

        while sim.tick < calm.max(gst) || up_at.iter().any(Option::is_some) {
            for i in 0..n {
                if up_at[i].is_some_and(|at| at <= sim.tick) {
                    up_at[i] = None;
                    let mut decided = sim.nodes[i].recent_commit_round_cache.clone();
                    if lose_decisions && !decided.is_empty() {
                        let lost = sim.rng.random_range(0..=decided.len().min(2));
                        decided.truncate(decided.len() - lost);
                        cov.lost_decisions += lost;
                    }
                    let resume_height = startup_height(&decided);
                    let records: Vec<(BftHeight64, Vec<u8>)> = {
                        let mut store = stores[i].lock().unwrap();
                        if rotten[i] && sim.rng.random_bool(0.5) &&
                           let Some(record) = store.wal.range_mut(resume_height..).map(|(_, record)| record).find(|record| Wal::decode(record).is_some())
                        {
                            if sim.rng.random_bool(0.5) {
                                record.truncate(sim.rng.random_range(0..record.len()));
                            } else {
                                // A record a newer build wrote, intact but of a later version.
                                record.truncate(record.len() - WAL_CHECKSUM_SIZE);
                                record[0] = WAL_VERSION + 1;
                                let checksum = Wal::checksum(record);
                                record.extend_from_slice(&checksum);
                            }
                            cov.unreadable_records += 1;
                        }
                        store.wal.iter().map(|(&height, record)| (height, record.clone())).collect()
                    };
                    let wal: Vec<Wal> = records.iter().filter_map(|(_, record)| Wal::decode(record)).collect();
                    assert!(rotten[i] || wal.len() == records.len(), "{case_str}: node {i} cannot read a record it wrote");
                    cov.resumed_mid_height += wal.iter().any(|w| w.height == resume_height && !w.msgs.is_empty()) as usize;
                    cov.resumed_locked += wal.iter().any(|w| w.height == resume_height && w.locked.1 >= 0) as usize;
                    cov.resumed_ahead += wal.iter().any(|w| w.height > resume_height) as usize;
                    cov.amnesiac_restarts += (keep_wal && !honest[i]) as usize;
                    let mut node = new_engine(&mut sim.rng, i);
                    rt.block_on(node.start(&roster, decided, &records, zebra_debug_time::instant_now()));
                    sim.nodes[i] = node;
                    sim.down[i] = false;
                    rosters[i] = roster.clone();
                    deadlines[i].clear();
                    sim_timeouts(&mut sim.nodes[i], &mut deadlines[i], sim.tick);
                }
            }
            if sim.tick < calm && sim.rng.random_bool(crash_p) {
                let up: Vec<usize> = (0..n).filter(|&i| !sim.down[i]).collect();
                let kind = sim.rng.random_range(0..3);
                let mut crashing = up.clone();
                crashing.shuffle(&mut sim.rng);
                match kind {
                    0 => crashing.truncate(1),
                    1 => { crashing.truncate(threshold); cov.quorum_crashes += (crashing.len() == threshold) as usize; }
                    _ => { cov.all_crashes += (crashing.len() == n) as usize; }
                }
                let down_ticks = sim.rng.random_range(0..40u64);
                for &i in &crashing {
                    cov.crashes += 1;
                    sim.down[i] = true;
                    sim_cut_sessions(&mut sim, i);
                    let jitter = if kind == 2 { 0 } else { sim.rng.random_range(0..20u64) };
                    up_at[i] = Some(sim.tick + 1 + down_ticks + jitter);
                }
            }
            if sim.tick >= calm {
                for store in &stores { store.lock().unwrap().fail_every = 0; }
            }
            tick(&mut sim, &mut deadlines, &mut rosters);
            cov.amnesiac_double_votes += sim_check_votes(&sim, &honest, &mut signed, &case_str);
        }

        let settled = sim.tick;
        let target = BftHeight64(sim.nodes.iter().map(|node| node.height).max().unwrap().0 + LIVE_HEIGHTS);
        let deadline = settled + (target.0 + 2) * LIVE_TICKS_PER_HEIGHT;
        while !sim.nodes.iter().all(|node| node.height >= target) {
            assert!(sim.tick <= deadline, "{case_str}: at tick {} the finalizers are at heights {:?}, rounds {:?}, short of {target}",
                sim.tick, sim.nodes.iter().map(|node| node.height).collect::<Vec<_>>(), sim.nodes.iter().map(|node| node.round).collect::<Vec<_>>());
            tick(&mut sim, &mut deadlines, &mut rosters);
            cov.amnesiac_double_votes += sim_check_votes(&sim, &honest, &mut signed, &case_str);
        }
        cov.votes_checked += signed.len();
        cov.failed_writes += stores.iter().map(|store| store.lock().unwrap().failed).sum::<u64>();

        let mut decided_at: HashMap<u64, (usize, ValueId)> = HashMap::new();
        for (i, store) in stores.iter().enumerate() {
            for &(height, value_id) in &store.lock().unwrap().decided {
                let first = *decided_at.entry(height).or_insert((i, value_id));
                assert_eq!(first.1, value_id, "{case_str}: height {height} was decided as {} by node {} and as {value_id} by node {i}", first.1, first.0);
            }
        }
        for h in 0..target.index() {
            for node in &sim.nodes {
                let rd = &node.recent_commit_round_cache[h];
                assert_eq!(rd.height, BftHeight64(h as u64), "{case_str}: a decision cache is out of order");
                cov.late_rounds += (rd.round > 0) as usize;
            }
        }
    }

    /// Finalizers crash and restart, alone or all together, and some lose the decisions they
    /// stored last or fail WAL writes. Their WAL keeps each to what it signed and locked on, so no
    /// honest finalizer signs two votes in a step, no height is ever decided as two values, even
    /// with faulty finalizers that forget what they signed, and once the crashes stop every
    /// finalizer decides three more heights. `CROSSLINK_FUZZ_NO_WAL=1` runs them all without it,
    /// to see the fuzzer catch a finalizer signing two votes in a step.
    #[test]
    fn restarted_finalizers_never_decide_two_values_at_a_height() {
        let seed = gossip_fuzz_seed();
        let cases = gossip_fuzz_cases();
        let keep_wal = std::env::var("CROSSLINK_FUZZ_NO_WAL").is_err();
        let mut cov = RestartCoverage::default();
        for case in 0..cases {
            let started = std::time::Instant::now();
            restart_case(seed, case, keep_wal, &mut cov);
            eprintln!("restart case {case} took {:.1}s", started.elapsed().as_secs_f64());
        }
        eprintln!("restart coverage: {cov:?}");
        if cases >= 8 {
            // Without the WAL nothing is stored to resume from, so only the rest is checked. A
            // faulty finalizer signs twice only if it restarts mid-step and then sees another
            // value, which a few cases may never bring about.
            let wal_features = !keep_wal || (cov.resumed_mid_height > 0 && cov.resumed_locked > 0 && cov.resumed_ahead > 0 &&
                                             cov.amnesiac_restarts > 0 && (cases < 32 || cov.amnesiac_double_votes > 0) && cov.unreadable_records > 0);
            assert!(cov.strict > 0 && cov.strict < cases as usize && cov.crashes > 0 && cov.all_crashes > 0 && cov.quorum_crashes > 0 &&
                    cov.lost_decisions > 0 && cov.late_rounds > 0 && cov.failed_writes > 0 && cov.votes_checked > 0 && wal_features,
                "a feature went unexercised: {cov:?}");
        }
    }

    /// A node started below the highest height its WAL holds a record of, as one rebuilt from a
    /// chain prefix with its key kept is, signs nothing at a lower height it holds no record of:
    /// its key may have signed there, and the record been pruned (ASSUME_ONE_WAL_PER_KEY). It still
    /// resumes a height it holds a record of, and signs above the highest as before.
    #[test]
    fn a_node_signs_nothing_below_its_highest_wal_height_where_it_holds_no_record() {
        let (keys, roster) = sim_finalizers(4);
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let store: Arc<Mutex<SimStore>> = Arc::default();
        let mut node = sim_restartable_engine(&keys, &roster, 0, vec![PROPOSAL_CHUNK_DATA_SIZE; 4], false, &store, true);
        let records = vec![
            (BftHeight64(2), Wal::new(BftHeight64(2)).encode()),
            (BftHeight64(5), Wal::new(BftHeight64(5)).encode()),
        ];
        rt.block_on(node.start(&roster, Vec::new(), &records, zebra_debug_time::instant_now()));
        let signs_at = |node: &mut TMState, height: u64| {
            node.height = BftHeight64(height);
            rt.block_on(node.write_wal(&roster))
        };
        assert!(!signs_at(&mut node, 0), "below the highest record, with no record of its own");
        assert!(!signs_at(&mut node, 1), "below the highest record, with no record of its own");
        assert!(signs_at(&mut node, 2), "a height it holds a record of resumes");
        assert!(!signs_at(&mut node, 3), "below the highest record, with no record of its own");
        assert!(signs_at(&mut node, 5), "the highest record's own height resumes");
        assert!(signs_at(&mut node, 6), "above the highest record, as before");

        // Control: with no records at all, it signs at every height as before.
        let fresh: Arc<Mutex<SimStore>> = Arc::default();
        let mut node = sim_restartable_engine(&keys, &roster, 0, vec![PROPOSAL_CHUNK_DATA_SIZE; 4], false, &fresh, true);
        rt.block_on(node.start(&roster, Vec::new(), &[], zebra_debug_time::instant_now()));
        assert!(signs_at(&mut node, 0) && signs_at(&mut node, 3));
    }

    /// A node importing a chain prefix up to TFC height 4 signs nothing up to it at a height it
    /// holds no WAL record of, as if its WAL reached there: the import decides those heights, and
    /// a TFC of its own there would race the file's. It still resumes a height it holds a record
    /// of, and signs above the floor as before.
    #[test]
    fn a_node_signs_nothing_up_to_its_signing_floor_where_it_holds_no_record() {
        let (keys, roster) = sim_finalizers(4);
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let signs_at = |node: &mut TMState, height: u64| {
            node.height = BftHeight64(height);
            rt.block_on(node.write_wal(&roster))
        };
        let records = vec![(BftHeight64(2), Wal::new(BftHeight64(2)).encode())];
        for floor in [Some(BftHeight64(4)), None] {
            let store: Arc<Mutex<SimStore>> = Arc::default();
            let mut node = sim_restartable_engine(&keys, &roster, 0, vec![PROPOSAL_CHUNK_DATA_SIZE; 4], false, &store, true);
            node.signing_floor = floor;
            rt.block_on(node.start(&roster, Vec::new(), &records, zebra_debug_time::instant_now()));
            assert!(signs_at(&mut node, 2), "{floor:?}: a height it holds a record of resumes");
            assert!(signs_at(&mut node, 5), "{floor:?}: above the floor, as before");
            if floor.is_some() {
                assert!(!signs_at(&mut node, 3), "up to the floor, with no record of its own");
                assert!(!signs_at(&mut node, 4), "the floor's own height, with no record of its own");
            } else {
                // Control: without a floor, only the WAL's highest height (2) holds it back.
                assert!(signs_at(&mut node, 3) && signs_at(&mut node, 4));
            }
        }
    }

    /// Every record survives its encoding, and no truncation, extra byte or flipped bit of one
    /// decodes at all.
    #[test]
    fn wal_records_read_back_as_written_and_damaged_ones_do_not_read() {
        let seed = gossip_fuzz_seed();
        for case in 0..gossip_fuzz_cases() * 64 {
            let mut rng = SimRng::seed_from_u64(seed ^ case.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x3A1);
            let value = |rng: &mut SimRng| BlockValue((0..rng.random_range(0..=2 * PROPOSAL_CHUNK_DATA_SIZE)).map(|_| rng.random()).collect());
            let maybe_value = |rng: &mut SimRng| if rng.random_bool(0.5) { (None, -1) } else { (Some(value(rng)), rng.random_range(0..=u32::MAX as i64)) };
            let mut wal = Wal::new(BftHeight64(rng.random()));
            for _ in 0..rng.random_range(0..8) {
                let round = rng.random_range(0..=u32::MAX);
                wal.msgs.push(if rng.random_bool(0.3) {
                    WalMsg::Proposal { round, valid_round: rng.random_range(-1..round as i64), value: value(&mut rng) }
                } else {
                    WalMsg::Vote { round, is_precommit: rng.random(), value_id: ValueId(rng.random()) }
                });
            }
            wal.locked = maybe_value(&mut rng);
            wal.valid = maybe_value(&mut rng);
            for _ in 0..rng.random_range(0..8) {
                let mut sig = [0u8; 64];
                rng.fill_bytes(&mut sig);
                wal.valid_prevotes.push((rng.random(), TMSig(sig)));
            }
            let bytes = wal.encode();
            assert_eq!(Wal::decode(&bytes).as_ref(), Some(&wal), "case {case}");
            let cut = rng.random_range(0..bytes.len());
            assert_eq!(Wal::decode(&bytes[..cut]), None, "case {case}: {cut} of {} bytes decoded", bytes.len());
            let mut longer = bytes.clone();
            longer.push(rng.random());
            assert_eq!(Wal::decode(&longer), None, "case {case}: a byte past the end decoded");
            let mut flipped = bytes.clone();
            let at = rng.random_range(0..flipped.len());
            flipped[at] ^= 1 << rng.random_range(0..8);
            assert_eq!(Wal::decode(&flipped), None, "case {case}: a bit of byte {at} of {} flipped decoded", bytes.len());
        }
    }
}
#[cfg(test)] mod kat_tests;
