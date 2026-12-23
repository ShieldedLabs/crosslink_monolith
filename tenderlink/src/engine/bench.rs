//! Component-only mock-chain benchmark using the real tenderlink runtime, crypto,
//! codec, durable-image adapter and localhost STP. No PoW or ledger is run.
//!
//! The in-memory backend is NOT crash durable. Its optional blocking delay is
//! artificial, not an fsync model. The host's all-online-node ACK barrier is a
//! benchmark model limitation: it prevents trusted INIT from retiring evidence
//! before every configured online node independently exports the same decision.
//! Offline identities remain in the full equal-stake roster. No undecided body
//! or certificate is injected into another node's host.
use super::{
    atomic::AtomicBlockStore,
    durable,
    runtime::{self, AccessEngine, HostCallbacks, RuntimeConfig},
};
use crate::{
    BlockValue, ClosureToProposeNewBlock, ClosureToPushDecidedBlock, ClosureToReadDecidedTip,
    ClosureToUpdatePeers, ClosureToValidateProposedBlock, HostTip, STPAddress, SortedRosterMember,
    TMStatus, TMStatusReason, ValueId,
    transport::{Consumer, SharedTransport, TransportStats, protocol::{ProtocolHistory, ProtocolObserver}},
};
use ed25519_zebra::{SigningKey, VerificationKeyBytes};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    io,
    net::{Ipv6Addr, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use zcash_primitives::{
    bft::{tfc_body_id, BftBlock, FatPointerToBftBlock, PubKeyID},
    block::{BlockHash, BlockHeader, BlockHeaderData},
};

pub mod distributed;

const NAMESPACE: [u8; 32] = [0x28; 32];

/// Opt-in benchmark geometry only; production `PROPOSAL_MAX_SIZE` stays 1 MiB.
pub const BENCH_MAX_BODY: usize = 40 * 1024 * 1024;
pub const MIN_PAYLOAD_LEAF_BYTES: usize = 32 * 1024;
pub const MAX_PAYLOAD_LEAF_BYTES: usize = 1024 * 1024;
pub const DEFAULT_PAYLOAD_LEAF_BYTES: usize = 102400;

fn default_payload_mode() -> String {
    "inline".into()
}

fn runtime_payload_mode(mode: &str, leaf_bytes: usize) -> io::Result<runtime::PayloadMode> {
    match (mode, leaf_bytes) {
        ("inline", 0) => Ok(runtime::PayloadMode::Inline),
        ("outlined", 0) => Ok(runtime::PayloadMode::Outlined),
        ("merkle", MIN_PAYLOAD_LEAF_BYTES..=MAX_PAYLOAD_LEAF_BYTES) => {
            Ok(runtime::PayloadMode::Merkle { leaf_bytes })
        }
        _ => Err(invalid("payload_mode must be inline/outlined with payload_leaf_bytes=0, or merkle with payload_leaf_bytes=32768..1048576")),
    }
}

/// Isolate benchmark wire/signature domains without changing any body/ledger
/// format. Preserve the historical inline domain for legacy fixtures/reports.
fn payload_namespace(mode: &str, leaf_bytes: usize) -> [u8; 32] {
    if mode == "inline" && leaf_bytes == 0 {
        return NAMESPACE;
    }
    let mut hash = blake3::Hasher::new();
    hash.update(b"benchmark payload mode v1");
    hash.update(&NAMESPACE);
    hash.update(mode.as_bytes());
    hash.update(&(leaf_bytes as u64).to_le_bytes());
    *hash.finalize().as_bytes()
}

/// Admit a bounded complete evidence frame, not just its body. Keep the wrapper's
/// existing defaults for legacy 1 MiB runs; no production transport limit changes.
fn bench_transport_limits(nodes: usize, max_body: usize) -> io::Result<crate::transport::TransportLimits> {
    if !(1..=128).contains(&nodes) || !(1..=BENCH_MAX_BODY).contains(&max_body) {
        return Err(invalid("invalid benchmark transport geometry"));
    }
    let frame = super::wire::Limits { max_members: nodes, max_body }
        .max_frame_bytes()
        .map_err(|_| invalid("invalid benchmark frame bound"))?;
    let mut limits = crate::transport::TransportLimits::default();
    if max_body > crate::PROPOSAL_MAX_SIZE {
        // Completed-message slots are count-bounded, not byte-bounded. Avoid
        // allowing 4096 large frames in the native ring on a 2 GiB test VM.
        limits.rings.receive = 32;
    }
    limits.max_message_size = limits.max_message_size.max(frame);
    // Leave control-message slack beyond a full frame (16/64 MiB for 10/40 MiB bodies).
    let queue = frame.next_power_of_two();
    limits.peer_outbox_bytes = limits.peer_outbox_bytes.max(queue);
    limits.consumer_inbox_peer_bytes = limits.consumer_inbox_peer_bytes.max(queue);
    limits.consumer_inbox_bytes = limits.consumer_inbox_bytes.max(queue);
    // STP permits one oversized-to-target message in an empty send queue. Keep
    // its 8 MiB backlog target and 512 KiB high-water gating unchanged.
    Ok(limits)
}

/// Finite work and allocation limits; `heights` excludes `warmup` heights.
#[derive(Clone, Debug, Serialize)]
pub struct BenchConfig {
    pub nodes: usize,
    pub offline: usize,
    pub heights: u32,
    pub warmup: u32,
    pub headers: usize,
    pub timeout_secs: u64,
    pub workers: usize,
    pub host_delay_ms: u64,
    pub store_delay_ms: u64,
    /// Explicit override only: default is the production runtime's 1 MiB.
    pub max_body: usize,
    pub chatter_secs: u64,
    pub payload_mode: String,
    /// Zero outside Merkle mode; Merkle permits non-power-of-two 100 KiB leaves.
    pub payload_leaf_bytes: usize,
}
impl Default for BenchConfig {
    fn default() -> Self {
        Self {
            nodes: 4,
            offline: 0,
            heights: 30,
            warmup: 3,
            headers: 32,
            timeout_secs: 180,
            workers: 4,
            host_delay_ms: 0,
            store_delay_ms: 0,
            max_body: crate::PROPOSAL_MAX_SIZE,
            chatter_secs: 0,
            payload_mode: default_payload_mode(),
            payload_leaf_bytes: 0,
        }
    }
}
impl BenchConfig {
    fn namespace(&self) -> [u8; 32] {
        payload_namespace(&self.payload_mode, self.payload_leaf_bytes)
    }
    pub fn validate(&self) -> io::Result<()> {
        runtime_payload_mode(&self.payload_mode, self.payload_leaf_bytes)?;
        if !(1..=128).contains(&self.nodes)
            || self.offline >= self.nodes
            || 3 * (self.nodes - self.offline) <= 2 * self.nodes
        {
            return Err(invalid(
                "nodes must be 1..128 and online stake must strictly exceed two thirds of full roster",
            ));
        }
        if self.heights == 0
            || self
                .heights
                .checked_add(self.warmup)
                .is_none_or(|h| h > 10_000)
            || !(1..=86_400).contains(&self.timeout_secs)
            || !(1..=128).contains(&self.workers)
            || self.host_delay_ms > 60_000
            || self.store_delay_ms > 60_000
            || self.chatter_secs > 3_600
            || !(1..=BENCH_MAX_BODY).contains(&self.max_body)
            || self.headers > 2_048
        {
            return Err(invalid(
                "invalid benchmark bounds: total heights 1..10000, timeout 1..86400s, workers 1..128, delays <=60000ms, chatter <=3600s, max-body 1..40MiB, headers <=2048",
            ));
        }
        // Reserve a full-N parent certificate, not just the likely minimum quorum.
        let worst = mock_body(
            2,
            FatPointerToBftBlock::from_parts(
                zcash_primitives::bft::TFCHash([1; 32]),
                zcash_primitives::bft::BftHeight64(1),
                0,
                full_certificate(self.nodes),
            ),
            self.headers,
        )?;
        if worst.0.len() > self.max_body {
            return Err(invalid(
                "headers plus maximum parent certificate exceed max-body",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq)]
pub struct Percentiles {
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
}
/// Nearest-rank percentiles; no samples is represented as null, never zero.
pub fn percentiles(samples: &[f64]) -> Option<Percentiles> {
    if samples.is_empty() {
        return None;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let at = |p: usize| sorted[(sorted.len() * p).div_ceil(100) - 1];
    Some(Percentiles {
        p50: at(50),
        p95: at(95),
        p99: at(99),
    })
}
fn latency_summary(heights: &[HeightReport]) -> (LatencySummary, BTreeMap<String, usize>) {
    let samples = |get: fn(&HeightReport) -> Option<f64>| {
        heights
            .iter()
            .filter(|h| h.measured)
            .filter_map(get)
            .collect::<Vec<_>>()
    };
    let first = samples(|h| h.first_latency_ms);
    let quorum = samples(|h| h.quorum_latency_ms);
    let all = samples(|h| h.all_latency_ms);
    (
        LatencySummary {
            first: percentiles(&first),
            quorum: percentiles(&quorum),
            all: percentiles(&all),
        },
        BTreeMap::from([
            ("first".into(), first.len()),
            ("quorum".into(), quorum.len()),
            ("all".into(), all.len()),
        ]),
    )
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct LatencySummary {
    pub first: Option<Percentiles>,
    pub quorum: Option<Percentiles>,
    pub all: Option<Percentiles>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Summary {
    pub measured_heights: usize,
    pub serialized_body_bytes: u64,
    pub synthetic_payload_bytes: u64,
    pub elapsed_seconds: Option<f64>,
    pub committed_heights_per_second: Option<f64>,
    pub committed_body_bytes_per_second: Option<f64>,
    pub committed_payload_bytes_per_second: Option<f64>,
    pub latency_ms: LatencySummary,
    pub latency_samples: BTreeMap<String, usize>,
}
#[derive(Clone, Debug, Serialize)]
pub struct NodeDecision {
    pub node: usize,
    /// Entry to push_decided, before host certificate checks and ACK waiting.
    pub push_decided_at_ms: f64,
    pub latency_ms: f64,
    pub callback_lock_wait_ms: f64,
    pub export_host_check_ms: f64,
    pub certificate_round: u64,
    pub certificate_signatures: usize,
    pub max_observed_round: u64,
    pub rounds_entered: u64,
    pub barrier_wait_ms: Option<f64>,
    /// Time until the callback future actually returns (null at final height).
    pub ack_wait_ms: Option<f64>,
}
#[derive(Clone, Debug, Serialize)]
pub struct ProposalTiming {
    pub node: usize,
    pub requested_at_ms: f64,
    pub body_ready_at_ms: Option<f64>,
}
#[derive(Clone, Debug, Serialize)]
pub struct HeightReport {
    pub height: u64,
    pub measured: bool,
    pub id: Option<String>,
    pub start_at_ms: f64,
    pub first_proposal_at_ms: Option<f64>,
    pub serialized_body_bytes: Option<u64>,
    pub synthetic_payload_bytes: u64,
    pub first_latency_ms: Option<f64>,
    pub quorum_latency_ms: Option<f64>,
    pub all_latency_ms: Option<f64>,
    pub cohort_committed: bool,
    pub proposals: Vec<ProposalTiming>,
    pub nodes: Vec<NodeDecision>,
}
#[derive(Clone, Debug, Serialize)]
pub struct NodeReport {
    pub node: usize,
    pub public_key: String,
    pub online: bool,
    pub measured_decisions: usize,
    pub latency_ms: Option<Percentiles>,
}
#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
pub struct LoopbackCounters {
    pub tx_bytes: u64,
    pub tx_packets: u64,
}
impl LoopbackCounters {
    fn difference(self, start: Self) -> io::Result<Self> {
        Ok(Self {
            tx_bytes: self
                .tx_bytes
                .checked_sub(start.tx_bytes)
                .ok_or_else(|| invalid("lo byte counter decreased"))?,
            tx_packets: self
                .tx_packets
                .checked_sub(start.tx_packets)
                .ok_or_else(|| invalid("lo packet counter decreased"))?,
        })
    }
}
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub struct TcCounters {
    /// tc clsact egress accounting includes the synthetic 14-byte lo L2 header.
    pub pre_impairment_accounted_bytes: u64,
    pub pre_impairment_packets: u64,
    pub netem_drops: u64,
}
impl TcCounters {
    fn difference(self, start: Self) -> Option<Self> {
        Some(Self {
            pre_impairment_accounted_bytes: self
                .pre_impairment_accounted_bytes
                .checked_sub(start.pre_impairment_accounted_bytes)?,
            pre_impairment_packets: self
                .pre_impairment_packets
                .checked_sub(start.pre_impairment_packets)?,
            netem_drops: self.netem_drops.checked_sub(start.netem_drops)?,
        })
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct NetworkWindow {
    pub scope: String,
    pub start: LoopbackCounters,
    pub end: LoopbackCounters,
    pub delta: LoopbackCounters,
    pub tc_start: Option<TcCounters>,
    pub tc_end: Option<TcCounters>,
    pub tc_delta: Option<TcCounters>,
    pub semantics: &'static str,
}
/// Cumulative counters at a serially sampled barrier boundary. Maps retain each
/// underlying counter's exact name; application byte counts are NOT wire bytes.
#[derive(Clone, Debug, Serialize)]
pub struct CounterSnapshot {
    pub at_ms: f64,
    pub sampling_duration_ms: f64,
    pub application: BTreeMap<String, u64>,
    pub transport: BTreeMap<String, u64>,
    pub store_replacements: u64,
    pub store_replacement_bytes: u64,
    /// Linux network-namespace-wide UDP6, VM-global on the distributed runner.
    /// Includes unrelated sockets; NOT STP-only. Missing fields stay absent.
    pub kernel_udp6: Option<BTreeMap<String, u64>>,
    pub kernel_udp6_error: Option<String>,
    pub loopback: Option<LoopbackCounters>,
    pub tc: Option<TcCounters>,
    pub tc_error: Option<String>,
    pub tc_timed_out: bool,
}
#[derive(Clone, Debug, Serialize)]
pub struct CounterWindow {
    pub start: CounterSnapshot,
    pub end: CounterSnapshot,
    pub application_delta: BTreeMap<String, u64>,
    pub transport_delta: BTreeMap<String, u64>,
    /// Only fields observed at both ends with nondecreasing values; unavailable
    /// or reset counters are absent, never inferred to be zero.
    pub kernel_udp6_delta: Option<BTreeMap<String, u64>>,
    pub store_replacements: u64,
    pub store_replacement_bytes: u64,
}
#[derive(Clone, Debug, Serialize)]
pub struct BenchReport {
    pub schema_version: u32,
    pub status: &'static str,
    pub failure: Option<String>,
    pub config: BenchConfig,
    pub benchmark_namespace: String,
    pub quorum_nodes: usize,
    pub online_nodes: Vec<usize>,
    pub offline_nodes: Vec<usize>,
    pub durable_image_bytes_per_node: usize,
    pub total_run_seconds: f64,
    pub summary: Summary,
    pub runtime_settings: BTreeMap<String, u64>,
    pub transport_settings: String,
    /// One bounded final tail per online_nodes entry, not boundary duplicates.
    pub protocol: Vec<ProtocolHistory>,
    pub measured_window: Option<CounterWindow>,
    pub network: Option<NetworkWindow>,
    pub chatter_window: Option<CounterWindow>,
    pub chatter_network: Option<NetworkWindow>,
    pub heights: Vec<HeightReport>,
    pub nodes: Vec<NodeReport>,
    pub methodology: Vec<&'static str>,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}
fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}
fn seed(kind: &str, index: usize) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"isolated benchmark identities v1");
    hasher.update(kind.as_bytes());
    hasher.update(&(index as u64).to_le_bytes());
    *hasher.finalize().as_bytes()
}
fn key(index: usize) -> SigningKey {
    SigningKey::from(seed("signing", index))
}
fn roster(nodes: usize) -> Vec<SortedRosterMember> {
    (0..nodes)
        .map(|i| SortedRosterMember {
            hot_key: super::PublicKey::Ed25519(VerificationKeyBytes::from(&key(i)).into()),
            key_version: 0,
            pub_key: PubKeyID(crate::engine::single_key_identity(&super::PublicKey::Ed25519(VerificationKeyBytes::from(&key(i)).into()))),
            stake: 1,
            cumulative_stake: i as u64 + 1,
        })
        .collect()
}
fn header(height: u32, index: usize) -> BlockHeaderData {
    let tag = seed("mock-header", index);
    BlockHeaderData {
        version: 4,
        prev_block: BlockHash(tag),
        merkle_root: tag,
        final_sapling_root: [0; 32],
        time: height,
        bits: 0,
        nonce: tag,
        solution: vec![],
    }
}
fn payload_size(headers: usize) -> io::Result<u64> {
    let mut bytes = Vec::new();
    BlockHeader::write_data(&header(1, 0), &mut bytes)?;
    Ok((bytes.len() * headers) as u64)
}
fn mock_body(height: u32, parent: FatPointerToBftBlock, headers: usize) -> io::Result<BlockValue> {
    Ok(BlockValue(
        BftBlock {
            version: 0,
            height: zcash_primitives::bft::BftHeight(height),
            previous_block_fat_ptr: parent,
            fat_pointer_history_root: [0; 32],
            fat_pointer_history_path: vec![],
            headers: (0..headers).map(|i| header(height, i)).collect(),
            slashforks: vec![],
            do_not_include_until_bc_height: zcash_primitives::bft::BlockHeight64(0),
        }
        .zcash_serialize_to_vec()?,
    ))
}
fn verify_pointer(
    pointer: &FatPointerToBftBlock,
    members: &[SortedRosterMember],
    height: u64,
    id: ValueId,
    namespace: &[u8; 32],
) -> bool {
    let vote = pointer.get_vote_template();
    if vote.height.0 != height || vote.value.0 != id.0 || !vote.typ {
        return false;
    }
    // The bitmap names positions in increasing order, so only a position past the roster is
    // left to refuse, and validation refuses that.
    let stake: u64 = pointer.certificate.positions().map(|i| members.get(i).map_or(0, |m| m.stake)).sum();
    stake >= crate::decision_threshold(members.len() as u64)
        && pointer.validate_signatures_with(&zcash_primitives::bft::VoteNamespace(*namespace), |i| {
            members.get(i).map(|m| (m.pub_key, &m.hot_key))
        })
}
fn validate_body(
    value: &BlockValue,
    height: u64,
    parent_id: ValueId,
    config: &BenchConfig,
    members: &[SortedRosterMember],
) -> bool {
    if value.0.len() > config.max_body {
        return false;
    }
    let mut bytes = &value.0[..];
    let Ok(block) = BftBlock::zcash_deserialize(&mut bytes) else {
        return false;
    };
    if !bytes.is_empty()
        || block.version != 0
        || u64::from(block.height.0) != height
        || !block.slashforks.is_empty()
        || block.do_not_include_until_bc_height != zcash_primitives::bft::BlockHeight64(0)
        || block.headers.len() != config.headers
        || !block
            .headers
            .iter()
            .enumerate()
            .all(|(i, h)| *h == header(block.height.0, i))
        || block.zcash_serialize_to_vec().ok().as_deref() != Some(value.0.as_slice())
    {
        return false;
    }
    if height == 1 {
        block.previous_block_fat_ptr == FatPointerToBftBlock::null()
    } else {
        verify_pointer(
            &block.previous_block_fat_ptr,
            members,
            height - 1,
            parent_id,
            &config.namespace(),
        )
    }
}

#[derive(Default)]
struct StoreCounts {
    writes: AtomicU64,
    bytes: AtomicU64,
}
/// One allocation reused for whole-image or selected-region replacement. The
/// single owner sees one batch; all validation/delay/deadline errors occur before
/// any copy, with no failure point between parts. Sequential RAM copies are NOT
/// physical atomic persistence and do not claim AtomicBlockStore crash durability.
struct MemoryBackend {
    image: Vec<u8>,
    initialized: bool,
    delay: Duration,
    deadline: Instant,
    counts: Arc<StoreCounts>,
}
impl AtomicBlockStore for MemoryBackend {
    fn block_size(&self) -> usize {
        self.image.len()
    }
    fn load(&mut self, block: &mut [u8]) -> super::Result<bool> {
        if block.len() != self.image.len() {
            return Err(super::Error::Storage);
        }
        if self.initialized {
            block.copy_from_slice(&self.image);
        }
        Ok(self.initialized)
    }
    fn replace(&mut self, block: &[u8]) -> super::Result<()> {
        self.replace_regions(block, &[0..block.len()])
    }
    fn replace_regions(
        &mut self,
        next: &[u8],
        changed: &[std::ops::Range<usize>],
    ) -> super::Result<()> {
        super::atomic::validate_regions(self.image.len(), next, changed)?;
        if Instant::now() >= self.deadline {
            return Err(super::Error::Storage);
        }
        if !self.delay.is_zero() {
            std::thread::sleep(
                self.delay
                    .min(self.deadline.saturating_duration_since(Instant::now())),
            );
        }
        if Instant::now() >= self.deadline {
            return Err(super::Error::Storage);
        }
        let bytes = if self.initialized {
            for range in changed {
                self.image[range.clone()].copy_from_slice(&next[range.clone()]);
            }
            changed.iter().map(|range| range.len()).sum::<usize>()
        } else {
            // There is no old image on first use, so even a subset request must
            // install the complete image before any later partial replacement.
            self.image.copy_from_slice(next);
            self.initialized = true;
            next.len()
        };
        self.counts.writes.fetch_add(1, Ordering::Relaxed);
        self.counts.bytes.fetch_add(bytes as u64, Ordering::Relaxed);
        Ok(())
    }
}

fn parse_kernel_udp6(text: &str) -> io::Result<BTreeMap<String, u64>> {
    const FIELDS: [&str; 6] = [
        "Udp6InDatagrams", "Udp6OutDatagrams", "Udp6RcvbufErrors",
        "Udp6SndbufErrors", "Udp6InErrors", "Udp6NoPorts",
    ];
    let mut counters = BTreeMap::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let Some(name) = words.next() else { continue };
        if !FIELDS.contains(&name) { continue; }
        let value = words.next().and_then(|n| n.parse::<u64>().ok())
            .ok_or_else(|| invalid(format!("invalid /proc/net/snmp6 {name}")))?;
        if words.next().is_some() || counters.insert(name.to_owned(), value).is_some() {
            return Err(invalid(format!("duplicate or extra /proc/net/snmp6 {name}")));
        }
    }
    if counters.is_empty() { return Err(invalid("/proc/net/snmp6 has no UDP6 counters")); }
    Ok(counters)
}
fn kernel_udp6_delta(
    end: Option<&BTreeMap<String, u64>>, start: Option<&BTreeMap<String, u64>>,
) -> Option<BTreeMap<String, u64>> {
    let (end, start) = (end?, start?);
    Some(end.iter().filter_map(|(name, value)| {
        Some((name.clone(), value.checked_sub(*start.get(name)?)?))
    }).collect())
}
fn parse_loopback(text: &str) -> io::Result<LoopbackCounters> {
    let line = text
        .lines()
        .find_map(|line| {
            let (name, rest) = line.split_once(':')?;
            (name.trim() == "lo").then_some(rest)
        })
        .ok_or_else(|| invalid("/proc/net/dev has no lo interface"))?;
    let words: Vec<_> = line.split_whitespace().collect();
    if words.len() != 16 {
        return Err(invalid("unexpected /proc/net/dev lo fields"));
    }
    Ok(LoopbackCounters {
        tx_bytes: words[8]
            .parse()
            .map_err(|_| invalid("invalid lo TX bytes"))?,
        tx_packets: words[9]
            .parse()
            .map_err(|_| invalid("invalid lo TX packets"))?,
    })
}
fn parse_tc(text: &[u8]) -> io::Result<Option<TcCounters>> {
    let entries: serde_json::Value =
        serde_json::from_slice(text).map_err(|e| invalid(e.to_string()))?;
    let entries = entries
        .as_array()
        .ok_or_else(|| invalid("tc qdisc JSON is not an array"))?;
    let Some(clsact) = entries.iter().find(|e| e["kind"] == "clsact") else {
        return Ok(None);
    };
    let field = |e: &serde_json::Value, name: &str| {
        e[name]
            .as_u64()
            .ok_or_else(|| invalid(format!("tc missing {name}")))
    };
    Ok(Some(TcCounters {
        pre_impairment_accounted_bytes: field(clsact, "bytes")?,
        pre_impairment_packets: field(clsact, "packets")?,
        netem_drops: entries
            .iter()
            .find(|e| e["kind"] == "netem")
            .map(|e| field(e, "drops"))
            .transpose()?
            .unwrap_or(0),
    }))
}
fn network_scope() -> io::Result<Option<String>> {
    let Some(parent) = std::env::var_os("TENDERLINK_BENCH_NETNS_PARENT") else {
        return Ok(None);
    };
    let current = std::fs::read_link("/proc/self/ns/net")?;
    if parent == current.as_os_str() {
        return Err(invalid(
            "TENDERLINK_BENCH_NETNS_PARENT matches current namespace; refusing misleading isolated counters",
        ));
    }
    if parent.is_empty() || !parent.to_string_lossy().starts_with("net:[") {
        return Err(invalid("invalid TENDERLINK_BENCH_NETNS_PARENT marker"));
    }
    parse_loopback(&std::fs::read_to_string("/proc/net/dev")?)?;
    Ok(Some(current.to_string_lossy().into_owned()))
}
// tc is read-only, but must not defeat the benchmark's finite deadline.
#[cfg(unix)]
fn bounded_output(
    command: &mut std::process::Command,
    deadline: Instant,
) -> io::Result<std::process::Output> {
    use std::{io::Read, os::fd::AsRawFd, process::Stdio};
    struct OwnedChild(std::process::Child);
    impl Drop for OwnedChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut child = OwnedChild(
        command
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let mut stdout = child.0.stdout.take().expect("piped stdout");
    let fd = stdout.as_raw_fd();
    // The fd is our live pipe. Nonblocking reads avoid both full-pipe deadlock
    // and inherited writers keeping EOF away after the direct child exits.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let until = deadline.min(Instant::now() + Duration::from_millis(500));
    let mut output = Vec::new();
    let mut eof = false;
    loop {
        let mut buffer = [0; 4096];
        match stdout.read(&mut buffer) {
            Ok(0) => eof = true,
            Ok(n) => {
                output.extend_from_slice(&buffer[..n]);
                if output.len() > 65_536 {
                    return Err(invalid("tc output exceeds 64KiB"));
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e),
        }
        if let Some(status) = child.0.try_wait()? {
            if eof {
                return Ok(std::process::Output {
                    status,
                    stdout: output,
                    stderr: vec![],
                });
            }
        }
        if Instant::now() >= until {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "tc boundary sample exceeded deadline/500ms",
            ));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
#[cfg(not(unix))]
fn bounded_output(_: &mut std::process::Command, _: Instant) -> io::Result<std::process::Output> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "isolated tc sampling requires Unix",
    ))
}
struct Sampler {
    observers: Vec<ProtocolObserver>,
    stores: Vec<Arc<StoreCounts>>,
    scope: Option<String>,
    deadline: Instant,
    metrics: Vec<Arc<runtime::RuntimeMetrics>>,
}
impl Sampler {
    fn protocol_snapshot(&self) -> Vec<ProtocolHistory> {
        self.observers.iter().map(ProtocolObserver::snapshot).collect()
    }
    fn application_snapshot(&self) -> BTreeMap<String, u64> {
        let mut out = BTreeMap::new();
        for metrics in &self.metrics {
            let snapshot = metrics.snapshot();
            add_application_snapshot(&mut out, snapshot);
        }
        out
    }
    fn snapshot(&self, origin: Instant) -> io::Result<CounterSnapshot> {
        let at = Instant::now();
        let mut transport = BTreeMap::new();
        for handle in &self.observers {
            add_transport(&mut transport, handle.stats());
        }
        let mut result = CounterSnapshot {
            at_ms: milliseconds(at.duration_since(origin)),
            sampling_duration_ms: 0.0,
            application: self.application_snapshot(),
            transport,
            store_replacements: self
                .stores
                .iter()
                .map(|s| s.writes.load(Ordering::Relaxed))
                .sum(),
            store_replacement_bytes: self
                .stores
                .iter()
                .map(|s| s.bytes.load(Ordering::Relaxed))
                .sum(),
            kernel_udp6: None,
            kernel_udp6_error: None,
            loopback: None,
            tc: None,
            tc_error: None,
            tc_timed_out: false,
        };
        match std::fs::read_to_string("/proc/net/snmp6")
            .and_then(|text| parse_kernel_udp6(&text)) {
            Ok(counters) => result.kernel_udp6 = Some(counters),
            Err(error) => result.kernel_udp6_error = Some(error.to_string()),
        }
        if self.scope.is_some() {
            result.loopback = Some(parse_loopback(&std::fs::read_to_string("/proc/net/dev")?)?);
            match bounded_output(
                std::process::Command::new("tc").args(["-j", "-s", "qdisc", "show", "dev", "lo"]),
                self.deadline,
            ) {
                Ok(output) if output.status.success() => match parse_tc(&output.stdout) {
                    Ok(counters) => result.tc = counters,
                    Err(error) => result.tc_error = Some(error.to_string()),
                },
                Ok(output) => result.tc_error = Some(format!("tc exited {}", output.status)),
                Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                    result.tc_timed_out = true;
                    result.tc_error = Some(error.to_string());
                }
                Err(error) => result.tc_error = Some(error.to_string()),
            }
        }
        result.sampling_duration_ms = milliseconds(at.elapsed());
        Ok(result)
    }
}
// Aggregate with saturation too: sharing a handle or summing runtimes must not
// wrap even when an individual cumulative counter has already saturated.
fn add_counter(out: &mut BTreeMap<String, u64>, name: String, value: u64) {
    let total = out.entry(name).or_default();
    *total = total.saturating_add(value);
}
fn add_application_snapshot(out: &mut BTreeMap<String, u64>, snapshot: runtime::MetricsSnapshot) {
    for (name, count) in [
        ("offered.hello", snapshot.offered.hello),
        ("offered.status", snapshot.offered.status),
        ("offered.bare_votes", snapshot.offered.bare_votes),
        ("offered.evidence", snapshot.offered.evidence),
        ("payload.offered_control", snapshot.payload.offered_control),
        ("payload.offered_data", snapshot.payload.offered_data),
        ("received", snapshot.received),
        ("processed", snapshot.processed),
        ("rejected", snapshot.rejected),
        (
            "scheduler_budget_discarded",
            snapshot.scheduler_budget_discarded,
        ),
    ] {
        add_counter(out, format!("{name}.messages"), count.messages);
        add_counter(out, format!("{name}.bytes"), count.bytes);
    }
    add_counter(out, "offered.status_request_messages".into(), snapshot.offered.status_request_messages);
    // Subset metrics, not additional traffic: raw bodies are already in
    // inline evidence or outlined data; outlined metadata is in evidence.
    for (name, value) in [
        ("body_cache_hits", snapshot.payload.body_cache_hits),
        ("body_cache_misses", snapshot.payload.body_cache_misses),
        ("body_requests", snapshot.payload.body_requests),
        ("body_responses", snapshot.payload.body_responses),
        ("payload_bytes", snapshot.payload.payload_bytes),
        ("duplicate_payload_bytes", snapshot.payload.duplicate_payload_bytes),
        ("outlined_evidence_bytes", snapshot.payload.outlined_evidence_bytes),
        ("leaf_requests", snapshot.payload.leaf_requests),
        ("leaf_responses", snapshot.payload.leaf_responses),
        ("leaf_proof_bytes", snapshot.payload.leaf_proof_bytes),
        ("availability_bytes", snapshot.payload.availability_bytes),
        ("verified_leaf_bytes", snapshot.payload.verified_leaf_bytes),
        ("assembly_completions", snapshot.payload.assembly_completions),
    ] {
        add_counter(out, format!("payload.{name}"), value);
    }
    // Encoder work, not backend replacement volume or staging/load traffic.
    for (name, value) in [
        ("body_bytes_copied", snapshot.durable.body_bytes_copied),
        ("body_bytes_hashed", snapshot.durable.body_bytes_hashed),
        ("metadata_bytes_hashed", snapshot.durable.metadata_bytes_hashed),
        ("body_bytes_zeroed", snapshot.durable.body_bytes_zeroed),
        ("metadata_bytes_zeroed", snapshot.durable.metadata_bytes_zeroed),
        ("body_slots_reused", snapshot.durable.body_slots_reused),
    ] {
        add_counter(out, format!("durable.{name}"), value);
    }
    // Inclusive monotonic wall samples, not CPU and not additive phase costs.
    // image_checksum sums body-digest + metadata hashing only, within encode.
    for (name, phase) in [
        ("runtime.network_receive", snapshot.phases.network_receive),
        ("runtime.network_exchange", snapshot.phases.network_exchange),
        ("runtime.transport_service", snapshot.phases.transport_service),
        ("runtime.payload_receive", snapshot.phases.payload_receive),
        ("runtime.payload_offer", snapshot.phases.payload_offer),
        ("runtime.body_check", snapshot.phases.body_check),
        ("runtime.host_schedule", snapshot.phases.host_schedule),
        ("runtime.host_poll", snapshot.phases.host_poll),
        ("runtime.host_propose_completed", snapshot.phases.host_propose_completed),
        ("runtime.host_validate_completed", snapshot.phases.host_validate_completed),
        ("runtime.core_receive", snapshot.phases.core_receive),
        ("runtime.core_timer", snapshot.phases.core_timer),
        ("runtime.core_host_completion", snapshot.phases.core_host_completion),
        ("runtime.core_checkpoint", snapshot.phases.core_checkpoint),
        ("durable.image_encode", snapshot.durable.image_encode),
        ("durable.image_checksum", snapshot.durable.image_checksum),
        ("durable.backend_replace", snapshot.durable.backend_replace),
    ] {
        add_counter(out, format!("{name}.calls"), phase.calls);
        add_counter(out, format!("{name}.wall_ns"), phase.wall_ns);
    }
}
fn add_transport(out: &mut BTreeMap<String, u64>, value: TransportStats) {
    macro_rules! fields { ($($name:ident),* $(,)?) => { $( *out.entry(stringify!($name).into()).or_default() += value.$name; )* }; }
    fields!(
        outbox_dropped_messages,
        outbox_dropped_bytes,
        send_to_unknown_peer_dropped,
        oversized_dropped,
        connects_skipped,
        connects_failed,
        ring_sent,
        ring_received,
        ring_receive_dropped_full,
        ring_inbound_refused_full,
        ring_send_head_blocked,
        ring_send_dropped_unknown,
        ring_send_dropped_oversized,
        stale_session_messages,
        stale_session_sends,
        inbox_dropped_messages,
        inbox_dropped_bytes,
        kills,
        redials_skipped,
        dials_not_allowed,
        inbound_refused
    );
}
fn map_delta(end: &BTreeMap<String, u64>, start: &BTreeMap<String, u64>) -> BTreeMap<String, u64> {
    end.iter()
        .map(|(k, v)| (k.clone(), v.saturating_sub(*start.get(k).unwrap_or(&0))))
        .collect()
}
fn counter_window(start: &CounterSnapshot, end: &CounterSnapshot) -> CounterWindow {
    CounterWindow {
        start: start.clone(),
        end: end.clone(),
        application_delta: map_delta(&end.application, &start.application),
        transport_delta: map_delta(&end.transport, &start.transport),
        kernel_udp6_delta: kernel_udp6_delta(end.kernel_udp6.as_ref(), start.kernel_udp6.as_ref()),
        store_replacements: end
            .store_replacements
            .saturating_sub(start.store_replacements),
        store_replacement_bytes: end
            .store_replacement_bytes
            .saturating_sub(start.store_replacement_bytes),
    }
}
fn network_window(
    scope: Option<&str>,
    start: &CounterSnapshot,
    end: &CounterSnapshot,
) -> io::Result<Option<NetworkWindow>> {
    let (Some(scope), Some(a), Some(b)) = (scope, start.loopback, end.loopback) else {
        return Ok(None);
    };
    Ok(Some(NetworkWindow {
        scope: scope.into(),
        start: a,
        end: b,
        delta: b.difference(a)?,
        tc_start: start.tc,
        tc_end: end.tc,
        tc_delta: end.tc.zip(start.tc).and_then(|(b, a)| b.difference(a)),
        semantics: "lo TX: aggregate post-netem L3 bytes/packets, no RX double count; drops excluded. Optional tc clsact: pre-impairment bytes including synthetic lo 14-byte L2 header per packet; not physical-link bytes. Serial boundary samples, in-flight final tail excluded.",
    }))
}

struct Cohort {
    config: BenchConfig,
    members: Vec<SortedRosterMember>,
    origin: Instant,
    committed: u64,
    committed_id: ValueId,
    parents: Vec<FatPointerToBftBlock>,
    reports: Vec<HeightReport>,
    rounds: Vec<u64>,
    round_counts: Vec<u64>,
    last_rounds: Vec<Option<u64>>,
    failure: Option<String>,
    completed: bool,
    measured_start: Option<CounterSnapshot>,
    measured_end: Option<CounterSnapshot>,
    sampler: Sampler,
}
impl Cohort {
    fn now(&self) -> f64 {
        milliseconds(self.origin.elapsed())
    }
    fn tip(&self) -> HostTip {
        HostTip {
            height: zcash_primitives::bft::BftHeight64(self.committed),
            certificate: zcash_primitives::bft::FatPointerToTFC::from_parts(
                zcash_primitives::bft::TFCHash(self.committed_id.0),
                zcash_primitives::bft::BftHeight64(self.committed),
                0,
                zcash_primitives::bft::Certificate::EMPTY,
            ),
            next_roster: self.members.clone(),
            next_vote_namespace: zcash_primitives::bft::VoteNamespace(self.config.namespace()),
        }
    }
    fn open_height(&mut self, start: f64) {
        let height = self.committed + 1;
        self.reports.push(HeightReport {
            height,
            measured: height > u64::from(self.config.warmup),
            id: None,
            start_at_ms: start,
            first_proposal_at_ms: None,
            serialized_body_bytes: None,
            synthetic_payload_bytes: payload_size(self.config.headers).expect("validated headers"),
            first_latency_ms: None,
            quorum_latency_ms: None,
            all_latency_ms: None,
            cohort_committed: false,
            proposals: vec![],
            nodes: vec![],
        });
        self.rounds.fill(0);
        self.round_counts.fill(0);
        self.last_rounds.fill(None);
    }
    fn decision(
        &mut self,
        node: usize,
        value: BlockValue,
        pointer: FatPointerToBftBlock,
        at: f64,
    ) {
        if self.failure.is_some() || self.completed {
            return;
        }
        let check_start = self.now();
        let height = self.committed + 1;
        let id = ValueId::from(tfc_body_id(&value.0));
        if !validate_body(&value, height, self.committed_id, &self.config, &self.members)
            || !verify_pointer(&pointer, &self.members, height, id, &self.config.namespace())
        {
            self.failure = Some(format!(
                "node {node} exported an invalid mock body or chain certificate at height {height}"
            ));
            return;
        }
        let export_host_check_ms = self.now() - check_start;
        let report = self.reports.last_mut().expect("open height");
        if report.nodes.iter().any(|d| d.node == node) {
            self.failure = Some(format!("node {node} duplicated push_decided"));
            return;
        }
        let encoded_id = hex::encode(id.0);
        if report.id.as_ref().is_some_and(|old| old != &encoded_id) {
            self.failure = Some(format!("conflicting decisions at height {height}"));
            return;
        }
        report.id = Some(encoded_id);
        report.serialized_body_bytes = Some(value.0.len() as u64);
        let latency = at - report.start_at_ms;
        report.nodes.push(NodeDecision {
            node,
            push_decided_at_ms: at,
            latency_ms: latency,
            callback_lock_wait_ms: (check_start - at).max(0.0),
            export_host_check_ms,
            certificate_round: pointer.get_vote_template().round as u64,
            certificate_signatures: pointer.certificate.len(),
            max_observed_round: self.rounds[node],
            rounds_entered: self.round_counts[node],
            barrier_wait_ms: None,
            ack_wait_ms: None,
        });
        self.parents[node] = pointer;
        // Callback entry order may differ from lock order, so always sort timestamps.
        let mut times: Vec<_> = report.nodes.iter().map(|n| n.latency_ms).collect();
        times.sort_by(f64::total_cmp);
        report.first_latency_ms = times.first().copied();
        report.quorum_latency_ms = times.get(2 * self.config.nodes / 3).copied();
        if report.nodes.len() != self.config.nodes - self.config.offline {
            return;
        }
        report.all_latency_ms = times.last().copied();
        report.cohort_committed = true;
        let all_at = report.start_at_ms + report.all_latency_ms.unwrap();
        for node in &mut report.nodes {
            node.barrier_wait_ms = Some(all_at - node.push_decided_at_ms);
        }
        let final_height = height == u64::from(self.config.heights + self.config.warmup);
        if height == u64::from(self.config.warmup) || final_height {
            match self.sampler.snapshot(self.origin) {
                Ok(sample) => {
                    if sample.tc_timed_out {
                        self.failure = Some("tc boundary sampling timed out".into());
                    }
                    if final_height {
                        self.measured_end = Some(sample);
                    } else {
                        self.measured_start = Some(sample);
                    }
                }
                Err(error) => {
                    self.failure = Some(format!("boundary sampling: {error}"));
                    return;
                }
            }
        }
        if final_height {
            // Keep final ACK and read_tip unpublished during the optional chatter
            // hold. No next-height INIT or proposals can contaminate the tail.
            self.completed = true;
        } else {
            self.committed = height;
            self.committed_id = id;
            self.open_height(all_at);
        }
    }
}
fn callbacks(cohort: Arc<Mutex<Cohort>>, node: usize) -> HostCallbacks {
    let propose = cohort.clone();
    let validate = cohort.clone();
    let pushed = cohort.clone();
    let tip = cohort.clone();
    HostCallbacks {
        propose: ClosureToProposeNewBlock(Arc::new(move || {
            let cohort = propose.clone();
            let (height, parent, headers, delay, request) = {
                let mut c = cohort.lock().unwrap();
                let at = c.now();
                let height = c.committed + 1;
                let r = c.reports.last_mut().unwrap();
                let request = r.proposals.len();
                r.first_proposal_at_ms.get_or_insert(at);
                r.proposals.push(ProposalTiming {
                    node,
                    requested_at_ms: at,
                    body_ready_at_ms: None,
                });
                (
                    height,
                    c.parents[node].clone(),
                    c.config.headers,
                    c.config.host_delay_ms,
                    request,
                )
            };
            Box::pin(async move {
                if delay > 0 {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
                let body = mock_body(height as u32, parent, headers);
                let mut c = cohort.lock().unwrap();
                let at = c.now();
                if let Some(r) = c.reports.get_mut(height as usize - 1) {
                    if let Some(p) = r.proposals.get_mut(request) {
                        p.body_ready_at_ms = Some(at);
                    }
                }
                match body {
                    Ok(body) => Some(body),
                    Err(error) => {
                        c.failure = Some(error.to_string());
                        None
                    }
                }
            })
        })),
        validate: ClosureToValidateProposedBlock(Arc::new(move |body| {
            let cohort = validate.clone();
            Box::pin(async move {
                let (config, members, height, id) = {
                    let c = cohort.lock().unwrap();
                    (
                        c.config.clone(),
                        c.members.clone(),
                        c.committed + 1,
                        c.committed_id,
                    )
                };
                if config.host_delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(config.host_delay_ms)).await;
                }
                let valid = validate_body(body, height, id, &config, &members);
                (
                    if valid {
                        TMStatus::Pass
                    } else {
                        TMStatus::Fail
                    },
                    TMStatusReason::None,
                )
            })
        })),
        push_decided: ClosureToPushDecidedBlock(Arc::new(move |body, pointer| {
            // Timestamp at actual local callback entry, before certificate checks,
            // shared cohort lock and ACK barrier; never a coordinator-delivered body.
            let entered = Instant::now();
            let cohort = pushed.clone();
            let height = pointer.get_vote_template().height;
            {
                let mut c = cohort.lock().unwrap();
                let at = milliseconds(entered.duration_since(c.origin));
                c.decision(node, body, pointer, at);
            }
            Box::pin(async move {
                loop {
                    let ready = {
                        let mut c = cohort.lock().unwrap();
                        if c.committed >= height.0 {
                            let at = c.now();
                            if let Some(d) = c.reports[height.0 as usize - 1]
                                .nodes
                                .iter_mut()
                                .find(|d| d.node == node)
                            {
                                d.ack_wait_ms = Some(at - d.push_decided_at_ms);
                            }
                            Some(c.tip())
                        } else {
                            None
                        }
                    };
                    if let Some(tip) = ready {
                        return tip;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
        })),
        read_tip: ClosureToReadDecidedTip(Arc::new(move |height| {
            let c = tip.lock().unwrap();
            (height.0 <= c.committed).then(|| c.tip())
        })),
        update_peers: ClosureToUpdatePeers(Arc::new(|_| Box::pin(async {}))),
        votes_for: Default::default(),
        access: AccessEngine(Arc::new(move |snapshot, _| {
            let mut c = cohort.lock().unwrap();
            if snapshot.height.0 == c.committed + 1 {
                c.rounds[node] = c.rounds[node].max(snapshot.round);
                if c.last_rounds[node] != Some(snapshot.round) {
                    c.round_counts[node] += 1;
                    c.last_rounds[node] = Some(snapshot.round);
                }
            }
        })),
    }
}

/// Run in an enabled Tokio runtime. `workers` describes the CLI's runtime;
/// library callers are responsible for their own executor size. No external
/// seeds, ports, identities, ledger storage or chain formats are accepted.
pub async fn run(config: BenchConfig) -> io::Result<BenchReport> {
    run_inner(config, |_, _| {}).await
}
async fn run_inner(
    config: BenchConfig,
    started: impl FnOnce(std::sync::Weak<Mutex<Cohort>>, Vec<u16>) + Send,
) -> io::Result<BenchReport> {
    config.validate()?;
    let scope = network_scope()?;
    let online = config.nodes - config.offline;
    let members = roster(config.nodes);
    let image_size = durable::image_size(durable::Limits {
        max_members: config.nodes,
        max_body: config.max_body,
    })
    .map_err(|_| invalid("invalid durable geometry"))?;
    // Keep reservations alive until all ports have been chosen, avoiding reuse.
    let reservations: Vec<_> = (0..online)
        .map(|_| UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)))
        .collect::<io::Result<_>>()?;
    let identities: Vec<_> = (0..online)
        .map(|i| {
            crate::new_keypair_from_connect_magic1_with_seed(
                crate::CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
                seed("transport", i),
            )
            .ok_or_else(|| invalid("STP identity construction failed"))
        })
        .collect::<io::Result<_>>()?;
    let addresses: Vec<_> = identities
        .iter()
        .zip(&reservations)
        .map(|(identity, socket)| {
            Ok(STPAddress::from(
                Ipv6Addr::LOCALHOST,
                socket.local_addr()?.port(),
                identity,
            ))
        })
        .collect::<io::Result<_>>()?;
    let ports: Vec<_> = reservations
        .iter()
        .map(|s| s.local_addr().map(|a| a.port()))
        .collect::<io::Result<_>>()?;
    drop(reservations);
    let transport_limits = bench_transport_limits(config.nodes, config.max_body)?;
    let transports: Vec<_> = identities
        .into_iter()
        .zip(ports.iter().copied())
        .map(|(identity, port)| {
            SharedTransport::with_bind_ip(
                vec![identity],
                port,
                None,
                (1_000_000, 512 * 1024, 8 << 20),
                transport_limits.clone(),
                std::net::IpAddr::V6(Ipv6Addr::LOCALHOST),
            )
        })
        .collect();
    for transport in &transports {
        transport.dial_only(addresses.iter().map(STPAddress::connection_key).collect());
    }
    let stores: Vec<_> = (0..online)
        .map(|_| Arc::new(StoreCounts::default()))
        .collect();
    let origin = Instant::now();
    let deadline = origin + Duration::from_secs(config.timeout_secs);
    let metrics: Vec<_> = (0..online)
        .map(|_| Arc::new(runtime::RuntimeMetrics::default()))
        .collect();
    let sampler = Sampler {
        observers: transports
            .iter()
            .map(|t| ProtocolObserver::new(t.attach(Consumer::Base), origin, deadline, online))
            .collect(),
        stores: stores.clone(),
        scope,
        deadline,
        metrics: metrics.clone(),
    };
    let mut state = Cohort {
        config: config.clone(),
        members: members.clone(),
        origin,
        committed: 0,
        committed_id: ValueId::NIL,
        parents: vec![FatPointerToBftBlock::null(); online],
        reports: vec![],
        rounds: vec![0; online],
        round_counts: vec![0; online],
        last_rounds: vec![None; online],
        failure: None,
        completed: false,
        measured_start: None,
        measured_end: None,
        sampler,
    };
    if config.warmup == 0 {
        state.measured_start = Some(state.sampler.snapshot(origin)?);
    }
    state.open_height(0.0);
    let cohort = Arc::new(Mutex::new(state));
    // JoinSet aborts owned runtimes if the caller cancels this future.
    let mut tasks = tokio::task::JoinSet::new();
    let mut runtime_settings = BTreeMap::new();
    for (i, transport) in transports.into_iter().enumerate() {
        let mut runtime = RuntimeConfig::new(
            zcash_primitives::bft::BftHeight64(1),
            members.clone(),
            config.namespace(),
            config.nodes,
            transport,
            addresses
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, a)| a.clone())
                .collect(),
        );
        runtime.max_body = config.max_body;
        runtime.payload_mode = runtime_payload_mode(&config.payload_mode, config.payload_leaf_bytes)?;
        runtime.metrics = Some(metrics[i].clone());
        if i == 0 {
            macro_rules! settings { ($($field:ident),*) => { $(runtime_settings.insert(stringify!($field).into(), runtime.$field as u64);)* }; }
            settings!(
                active_roster_max_n,
                max_members,
                max_body,
                rho,
                request_timeout,
                status_ttl,
                max_connections,
                max_requests,
                max_outgoing,
                max_incoming,
                max_receive_per_tick
            );
            runtime_settings.insert("initial_height".into(), runtime.initial_height.0);
            runtime_settings.insert(
                "poll_interval_ms".into(),
                runtime.poll_interval.as_millis() as u64,
            );
            runtime_settings.insert(
                "status_interval_ms".into(),
                runtime.status_interval.as_millis() as u64,
            );
            for (name, value) in [
                ("propose", runtime.timeouts.propose),
                ("prevote", runtime.timeouts.prevote),
                ("precommit", runtime.timeouts.precommit),
                ("inc_propose", runtime.timeouts.inc_propose),
                ("inc_prevote", runtime.timeouts.inc_prevote),
                ("inc_precommit", runtime.timeouts.inc_precommit),
            ] {
                runtime_settings.insert(format!("timeouts.{name}_ms"), value);
            }
        }
        let backend = MemoryBackend {
            image: vec![0; image_size],
            initialized: false,
            delay: Duration::from_millis(config.store_delay_ms),
            deadline,
            counts: stores[i].clone(),
        };
        tasks.spawn(runtime::run(
            key(i),
            backend,
            runtime,
            callbacks(cohort.clone(), i),
        ));
    }
    started(Arc::downgrade(&cohort), ports);
    let mut chatter_end = None;
    loop {
        let (complete, failed) = {
            let c = cohort.lock().unwrap();
            (c.completed, c.failure.is_some())
        };
        if failed {
            break;
        }
        if complete {
            if config.chatter_secs > 0 {
                let until = Instant::now() + Duration::from_secs(config.chatter_secs);
                if until > deadline {
                    cohort.lock().unwrap().failure =
                        Some("deadline cannot accommodate requested chatter hold".into());
                } else {
                    tokio::time::sleep_until(tokio::time::Instant::from_std(until)).await;
                    let mut c = cohort.lock().unwrap();
                    match c.sampler.snapshot(origin) {
                        Ok(sample) => chatter_end = Some(sample),
                        Err(e) => c.failure = Some(format!("chatter sampling: {e}")),
                    }
                }
            }
            break;
        }
        if Instant::now() >= deadline {
            cohort.lock().unwrap().failure =
                Some("benchmark deadline reached before all requested cohort decisions".into());
            break;
        }
        if let Some(outcome) = tasks.try_join_next() {
            cohort.lock().unwrap().failure = Some(format!(
                "runtime exited before all requested cohort decisions: {outcome:?}"
            ));
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    {
        let mut c = cohort.lock().unwrap();
        if c.measured_start.is_some() && c.measured_end.is_none() {
            match c.sampler.snapshot(origin) {
                Ok(sample) => c.measured_end = Some(sample),
                Err(e) => {
                    c.failure.get_or_insert(format!("partial sampling: {e}"));
                }
            }
        }
    }
    tasks.abort_all();
    while let Some(outcome) = tasks.join_next().await {
        match outcome {
            Err(error) if error.is_cancelled() => {}
            outcome => {
                let mut c = cohort.lock().unwrap();
                c.failure
                    .get_or_insert(format!("runtime exited: {outcome:?}"));
            }
        }
    }
    let c = cohort.lock().unwrap();
    let measured: Vec<_> = c
        .reports
        .iter()
        .filter(|h| h.measured && h.cohort_committed)
        .collect();
    let elapsed = c
        .measured_start
        .as_ref()
        .zip(c.measured_end.as_ref())
        .map(|(a, b)| (b.at_ms - a.at_ms) / 1000.0)
        .filter(|v| *v > 0.0);
    let body_bytes = measured
        .iter()
        .filter_map(|h| h.serialized_body_bytes)
        .sum::<u64>();
    let payload_bytes = measured
        .iter()
        .map(|h| h.synthetic_payload_bytes)
        .sum::<u64>();
    let (latency_ms, latency_samples) = latency_summary(&c.reports);
    let mut failure = c.failure.clone();
    let measured_window = c
        .measured_start
        .as_ref()
        .zip(c.measured_end.as_ref())
        .map(|(a, b)| counter_window(a, b));
    let network = c
        .measured_start
        .as_ref()
        .zip(c.measured_end.as_ref())
        .map(|(a, b)| network_window(c.sampler.scope.as_deref(), a, b))
        .transpose()
        .unwrap_or_else(|e| {
            failure.get_or_insert(format!("network counters: {e}"));
            None
        })
        .flatten();
    let chatter_window = c
        .measured_end
        .as_ref()
        .zip(chatter_end.as_ref())
        .map(|(a, b)| counter_window(a, b));
    let chatter_network = c
        .measured_end
        .as_ref()
        .zip(chatter_end.as_ref())
        .map(|(a, b)| network_window(c.sampler.scope.as_deref(), a, b))
        .transpose()
        .unwrap_or_else(|e| {
            failure.get_or_insert(format!("chatter counters: {e}"));
            None
        })
        .flatten();
    Ok(BenchReport {
        schema_version: 1,
        status: if c.completed && failure.is_none() {
            "complete"
        } else {
            "partial"
        },
        failure,
        config: config.clone(),
        benchmark_namespace: hex::encode(config.namespace()),
        quorum_nodes: 2 * config.nodes / 3 + 1,
        online_nodes: (0..online).collect(),
        offline_nodes: (online..config.nodes).collect(),
        durable_image_bytes_per_node: image_size,
        total_run_seconds: origin.elapsed().as_secs_f64(),
        summary: Summary {
            measured_heights: measured.len(),
            serialized_body_bytes: body_bytes,
            synthetic_payload_bytes: payload_bytes,
            elapsed_seconds: elapsed,
            committed_heights_per_second: elapsed.map(|s| measured.len() as f64 / s),
            committed_body_bytes_per_second: elapsed.map(|s| body_bytes as f64 / s),
            committed_payload_bytes_per_second: elapsed.map(|s| payload_bytes as f64 / s),
            latency_ms,
            latency_samples,
        },
        protocol: c.sampler.protocol_snapshot(),
        measured_window,
        network,
        chatter_window,
        chatter_network,
        runtime_settings,
        transport_settings: format!(
            "send_buffer_params=(1000000,524288,8388608); max_pps=None; limits={:?}; peer_high_water_bytes clamped to min buffer=524288",
            transport_limits
        ),
        nodes: (0..config.nodes)
            .map(|i| {
                let times: Vec<_> = c
                    .reports
                    .iter()
                    .filter(|h| h.measured)
                    .flat_map(|h| &h.nodes)
                    .filter(|n| n.node == i)
                    .map(|n| n.latency_ms)
                    .collect();
                NodeReport {
                    node: i,
                    public_key: hex::encode(members[i].pub_key.0),
                    online: i < online,
                    measured_decisions: times.len(),
                    latency_ms: percentiles(&times),
                }
            })
            .collect(),
        heights: c.reports.clone(),
        methodology: vec![
            "Component-only: real runtime/STP/crypto/codec/durable image; mock host checks height, canonical synthetic headers, and parent id/height/certificate, not PoW or ledger.",
            "Equal stake, deterministic public test keys and online indices [0,N-offline); absent identities stay in full roster, no endpoint/task. Strict >2/3 quorum. Not Byzantine-fault testing.",
            "All-online ACK barrier gates BOTH callback future completion and read_tip publication; every node independently exports matching height/id. Model limitation: slowest online node gates next height; no chain catch-up/sync measurement.",
            "Latency starts at prior cohort's last local push_decided entry (run start for height1), ends at local callback entry before host checks/ACK. Includes INIT, scheduling, unavailable proposer timeouts, validation/storage/network. First/quorum/all are order statistics of node callbacks, not certificate formation timestamps.",
            "Proposal requested/body-ready timestamps are host acquisition events, not first network send. Nearest-rank latency percentiles include every observed measured milestone (sample counts separate); missing decisions are censored, never zero. Partial status and raw incomplete height retained; throughput denominator includes stalled measured time.",
            "Every local callback already exports a full signed quorum certificate. Quorum latency means a quorum of nodes independently exported, not the first certificate. Extra export_host_check_ms is benchmark validation overhead after that node's entry; callback_lock_wait_ms measures coordinator contention.",
            "Application offered.* counts encoded app bytes/messages per recipient at transport handoff, not delivery or UDP. status_request_messages is a subset of status.messages, not additive. RX outcome counters and offered counters are cumulative relaxed independent reads.",
            "Serialized body/payload throughput counts one chain copy per committed height, not per-node replication. Payload is exact serialized synthetic header bytes, no transactions or TPS; parent certificate sizes can vary.",
            "In-memory fixed image reused by region copy_from_slice with the real durable adapter codec/cache/barriers. store_replacements counts successful batches once, not regions; store_replacement_bytes counts actual backend RAM bytes copied (full first initialization, then metadata plus selected full Bmax body regions), NOT disk bytes or encoder/staging/load work. Artificial synchronous delay/deadline is checked before the batch, never between regions. No fsync or crash-durability claim. Image bytes=4096+556*Nmax+3*Bmax, not whole-process memory.",
            "Counter boundaries are sampled serially under cohort lock after callback entry/validation; sampling_duration_ms exposes observer skew and next-height perturbation. STP pump threads continue concurrently; counters are not an atomic system snapshot.",
            "Measured counters exclude warmup; success ends at final cohort before shutdown/drain. Final in-flight tail excluded. Optional chatter window keeps final ACK/tip unpublished and measures continued final-height protocol traffic separately, not a quiescent post-commit network.",
            crate::transport::protocol::SEMANTICS,
            "TransportStats gathered with Base.stats only: no Base service and no second BFT attachment. Ring/message counters are not UDP packet/byte counters. Outside marked isolated netns network counters are null.",
            "Payload counters are application offers, not delivery/wire bytes. payload.payload_bytes is raw body bytes offered (including embedded inline bodies); payload.outlined_evidence_bytes is a subset of offered.evidence.bytes. Separate payload.offered_control/data are not in offered.evidence; do not sum subset metrics twice. Duplicate payload bytes alone are not total wasted network traffic.",
            "Production RuntimeConfig timer defaults unchanged; max_body differs only when explicitly configured. workers is CLI executor size; library caller owns executor sizing. Debug builds are not production-throughput evidence.",
        ],
    })
}

/// A certificate in which every one of `nodes` seats signed with the longest signature this build
/// holds: the largest parent certificate a body must leave room for.
pub(crate) fn full_certificate(nodes: usize) -> zcash_primitives::bft::Certificate {
    let longest = zcash_primitives::bft::scheme::TaggedSignature::longest();
    zcash_primitives::bft::Certificate::from_signers((0..nodes).map(|i| (i, longest.clone())))
    .expect("a bench roster fits a certificate")
}

/// `pointer` with its first signature's first byte after the tag flipped.
#[cfg(test)]
pub(crate) fn with_first_signature_flipped(pointer: FatPointerToBftBlock) -> FatPointerToBftBlock {
    let mut signatures = pointer.certificate.signatures().to_vec();
    signatures[0].body_mut()[0] ^= 1;
    let certificate = zcash_primitives::bft::Certificate::from_parts(*pointer.certificate.signer_bitmap(), signatures)
        .expect("the same bitmap and count");
    FatPointerToBftBlock { certificate, ..pointer }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zcash_primitives::bft::{TFCHash, Vote};
    pub(super) fn pointer(n: usize, signers: &[usize], height: u64, id: ValueId) -> FatPointerToBftBlock {
        pointer_with_namespace(n, signers, height, id, &NAMESPACE)
    }
    pub(super) fn pointer_with_namespace(
        n: usize, signers: &[usize], height: u64, id: ValueId, namespace: &[u8; 32],
    ) -> FatPointerToBftBlock {
        let signatures = signers.iter().map(|&i| {
            let vote = Vote {
                validator_address: roster(n)[i].pub_key,
                value: TFCHash(id.0),
                height: zcash_primitives::bft::BftHeight64(height),
                typ: true,
                round: 0,
            };
            let signature = zcash_primitives::bft::scheme::SecretKey::Ed25519(key(i))
                .sign(
                    zcash_primitives::bft::VOTE_SIGNATURE_CONTEXT,
                    &zcash_primitives::bft::VoteNamespace(*namespace).signed_vote_bytes(&vote.to_bytes()),
                )
                .expect("Ed25519 signs");
            (i, (&signature).into())
        });
        let certificate = zcash_primitives::bft::Certificate::from_signers(signatures)
            .expect("increasing signers inside the roster");
        FatPointerToBftBlock::from_parts(TFCHash(id.0), zcash_primitives::bft::BftHeight64(height), 0, certificate)
    }
    #[test]
    fn payload_modes_bind_namespace_and_parent_certificates() {
        let mut namespaces = std::collections::BTreeSet::new();
        for (mode, leaf) in [("inline", 0), ("outlined", 0), ("merkle", 32768),
                             ("merkle", 102400), ("merkle", 1048576)] {
            let c = BenchConfig {
                payload_mode: mode.into(), payload_leaf_bytes: leaf, ..Default::default()
            };
            c.validate().unwrap();
            assert!(namespaces.insert(c.namespace()));
            let json = serde_json::to_value(&c).unwrap();
            assert_eq!(json["payload_mode"], mode);
            assert_eq!(json["payload_leaf_bytes"], leaf);
            let id = ValueId([7; 32]);
            let parent = pointer_with_namespace(4, &[0, 1, 2], 1, id, &c.namespace());
            assert!(verify_pointer(&parent, &roster(4), 1, id, &c.namespace()));
            let value = mock_body(2, parent, c.headers).unwrap();
            assert!(validate_body(&value, 2, id, &c, &roster(4)));
            if mode != "inline" {
                assert!(!validate_body(&value, 2, id, &BenchConfig::default(), &roster(4)));
            }
        }
        assert_eq!(BenchConfig::default().namespace(), NAMESPACE);
        for (mode, leaf) in [("bad", 0), ("inline", 102400), ("outlined", 1),
                             ("merkle", 0), ("merkle", 32767), ("merkle", 1048577)] {
            assert!(BenchConfig { payload_mode: mode.into(), payload_leaf_bytes: leaf,
                                  ..Default::default() }.validate().is_err());
        }
    }
    #[test]
    fn phase_snapshot_flattens_zero_saturates_and_differences() {
        let mut before = BTreeMap::new();
        add_application_snapshot(&mut before, runtime::MetricsSnapshot::default());
        for name in ["runtime.network_receive", "runtime.network_exchange", "runtime.transport_service", "runtime.payload_receive", "runtime.payload_offer", "runtime.body_check", "runtime.host_schedule", "runtime.host_poll", "runtime.host_propose_completed", "runtime.host_validate_completed", "runtime.core_receive", "runtime.core_timer", "runtime.core_host_completion", "runtime.core_checkpoint", "durable.image_encode", "durable.image_checksum", "durable.backend_replace"] {
            assert_eq!(before.get(&format!("{name}.calls")), Some(&0));
            assert_eq!(before.get(&format!("{name}.wall_ns")), Some(&0));
        }
        for name in ["body_bytes_copied", "body_bytes_hashed", "metadata_bytes_hashed", "body_bytes_zeroed", "metadata_bytes_zeroed", "body_slots_reused"] {
            assert_eq!(before.get(&format!("durable.{name}")), Some(&0));
        }
        let mut sample = runtime::MetricsSnapshot::default();
        sample.phases.network_receive = runtime::WallTimeSnapshot { calls: 2, wall_ns: 31 };
        sample.phases.core_receive = runtime::WallTimeSnapshot { calls: 1, wall_ns: 17 };
        sample.durable.image_encode = runtime::WallTimeSnapshot { calls: 1, wall_ns: 11 };
        sample.durable.image_checksum = runtime::WallTimeSnapshot { calls: 1, wall_ns: 7 };
        sample.durable.backend_replace = runtime::WallTimeSnapshot { calls: 1, wall_ns: 3 };
        sample.durable.body_bytes_copied = 1024;
        sample.durable.body_bytes_hashed = 1024;
        sample.durable.metadata_bytes_hashed = 6288;
        sample.durable.body_bytes_zeroed = 512;
        sample.durable.metadata_bytes_zeroed = 4000;
        sample.durable.body_slots_reused = 2;
        let work = [("body_bytes_copied", 1024), ("body_bytes_hashed", 1024),
                    ("metadata_bytes_hashed", 6288), ("body_bytes_zeroed", 512),
                    ("metadata_bytes_zeroed", 4000), ("body_slots_reused", 2)];
        let mut after = before.clone();
        add_application_snapshot(&mut after, sample);
        let delta = map_delta(&after, &before);
        assert_eq!(delta["runtime.network_receive.calls"], 2);
        assert_eq!(delta["runtime.network_receive.wall_ns"], 31);
        assert_eq!(delta["runtime.core_receive.wall_ns"], 17);
        assert_eq!(delta["durable.image_encode.wall_ns"], 11);
        assert_eq!(delta["durable.image_checksum.wall_ns"], 7);
        assert_eq!(delta["durable.backend_replace.wall_ns"], 3);
        for (name, value) in work {
            assert_eq!(delta[&format!("durable.{name}")], value);
        }
        add_application_snapshot(&mut after, sample);
        let repeated = map_delta(&after, &before);
        assert_eq!(repeated["durable.backend_replace.calls"], 2);
        for (name, value) in work {
            assert_eq!(repeated[&format!("durable.{name}")], 2 * value);
        }
        sample.phases.network_receive = runtime::WallTimeSnapshot { calls: u64::MAX, wall_ns: u64::MAX };
        sample.received = runtime::MessageCounts { messages: u64::MAX, bytes: u64::MAX };
        sample.durable.body_bytes_copied = u64::MAX;
        add_application_snapshot(&mut after, sample);
        add_application_snapshot(&mut after, sample);
        for name in ["runtime.network_receive.calls", "runtime.network_receive.wall_ns", "received.messages", "received.bytes", "durable.body_bytes_copied"] {
            assert_eq!(after[name], u64::MAX);
        }
    }

    #[test]
    fn kernel_udp6_keeps_missing_invalid_and_reset_counters_distinct_from_zero() {
        let before = parse_kernel_udp6("Ip6InReceives 12\nUdp6InDatagrams 8\nUdp6OutDatagrams 9\nUdp6RcvbufErrors 2\n").unwrap();
        assert_eq!(before.len(), 3);
        assert!(!before.contains_key("Udp6SndbufErrors"));
        let after = parse_kernel_udp6("Udp6InDatagrams 11\nUdp6OutDatagrams 1\nUdp6RcvbufErrors 2\nUdp6NoPorts 4\n").unwrap();
        let delta = kernel_udp6_delta(Some(&after), Some(&before)).unwrap();
        assert_eq!(delta.len(), 2);
        assert_eq!(delta["Udp6InDatagrams"], 3);
        assert_eq!(delta["Udp6RcvbufErrors"], 0);
        assert!(!delta.contains_key("Udp6OutDatagrams"));
        assert!(!delta.contains_key("Udp6NoPorts"));
        assert_eq!(kernel_udp6_delta(None, Some(&before)), None);
        assert_eq!(kernel_udp6_delta(Some(&after), None), None);
        for invalid in ["", "Ip6InReceives 1", "Udp6InErrors nope", "Udp6InErrors 1 2", "Udp6InErrors 1\nUdp6InErrors 2"] {
            assert!(parse_kernel_udp6(invalid).is_err());
        }
    }

    #[test]
    fn payload_snapshot_retains_all_counters_without_combining_subsets() {
        let sampler = Sampler { observers: vec![], stores: vec![], scope: None,
            deadline: Instant::now(), metrics: vec![Arc::new(runtime::RuntimeMetrics::default())] };
        let snapshot = sampler.application_snapshot();
        for key in ["body_cache_hits", "body_cache_misses", "body_requests", "body_responses",
                    "payload_bytes", "duplicate_payload_bytes", "outlined_evidence_bytes",
                    "leaf_requests", "leaf_responses", "leaf_proof_bytes", "availability_bytes",
                    "verified_leaf_bytes", "assembly_completions",
                    "offered_control.messages", "offered_control.bytes", "offered_data.messages",
                    "offered_data.bytes"] {
            assert_eq!(snapshot.get(&format!("payload.{key}")), Some(&0));
        }
    }
    #[test]
    fn benchmark_body_and_transport_caps_leave_production_defaults_unchanged() {
        assert_eq!(BenchConfig::default().max_body, crate::PROPOSAL_MAX_SIZE);
        assert_eq!(crate::PROPOSAL_MAX_SIZE, 1024 * 1024);
        let defaults = crate::transport::TransportLimits::default();
        let legacy = bench_transport_limits(7, crate::PROPOSAL_MAX_SIZE).unwrap();
        assert_eq!(format!("{legacy:?}"), format!("{defaults:?}"));
        assert_eq!(BENCH_MAX_BODY, 40 * 1024 * 1024);
        for (max_body, queue) in [(10 << 20, 16 << 20), (BENCH_MAX_BODY, 64 << 20)] {
            let limits = bench_transport_limits(7, max_body).unwrap();
            let frame = super::super::wire::Limits { max_members: 7, max_body }
                .max_frame_bytes().unwrap();
            assert_eq!(frame, max_body + 1499);
            assert_eq!(limits.max_message_size, frame);
            assert_eq!(limits.peer_outbox_bytes, queue);
            assert_eq!(limits.consumer_inbox_peer_bytes, queue);
            assert_eq!(limits.consumer_inbox_bytes, 64 << 20);
            assert_eq!(limits.peer_high_water_bytes, 512 * 1024);
            assert_eq!((limits.rings.send, limits.rings.control, limits.rings.receive), (1024, 256, 32));
        }
        let mut config = BenchConfig { max_body: BENCH_MAX_BODY, ..Default::default() };
        assert!(config.validate().is_ok());
        config.max_body += 1;
        assert!(config.validate().is_err());
        assert!(bench_transport_limits(7, config.max_body).is_err());
    }
    #[test]
    fn bounds_preserve_strict_full_roster_quorum_and_body_limit() {
        let mut c = BenchConfig::default();
        c.offline = 1;
        assert!(c.validate().is_ok());
        c.offline = 2;
        assert!(c.validate().is_err());
        c.offline = 0;
        c.max_body = 16;
        assert!(c.validate().is_err());
        c.max_body = crate::PROPOSAL_MAX_SIZE;
        c.heights = 0;
        assert!(c.validate().is_err());
        assert_eq!(payload_size(32).unwrap(), 185 * 32);
        c.heights = 1;
        c.headers = 2048;
        assert!(c.validate().is_ok());
        let body = mock_body(1, FatPointerToBftBlock::null(), 2048).unwrap();
        assert!(validate_body(&body, 1, ValueId::NIL, &c, &roster(c.nodes)));
        c.headers = 2049;
        assert!(c.validate().is_err());
    }
    #[test]
    fn mock_parent_accepts_different_valid_signer_subsets_not_fake_certificates() {
        let c = BenchConfig {
            headers: 1,
            ..Default::default()
        };
        let members = roster(4);
        let id = ValueId([7; 32]);
        let a = pointer(4, &[0, 1, 2], 1, id);
        let b = pointer(4, &[0, 2, 3], 1, id);
        assert_ne!(a, b);
        for parent in [a, b] {
            let body = mock_body(2, parent, 1).unwrap();
            assert!(validate_body(&body, 2, id, &c, &members));
            assert!(!validate_body(&body, 2, ValueId([8; 32]), &c, &members));
        }
        let short = pointer(4, &[0, 1], 1, id);
        assert!(!verify_pointer(&short, &members, 1, id, &NAMESPACE));
        let bad = with_first_signature_flipped(pointer(4, &[0, 1, 2], 1, id));
        assert!(!verify_pointer(&bad, &members, 1, id, &NAMESPACE));
        let body = mock_body(1, FatPointerToBftBlock::null(), 1).unwrap();
        assert!(validate_body(&body, 1, ValueId::NIL, &c, &members));
    }
    #[test]
    fn memory_image_reused_and_wrong_size_is_not_committed() {
        let mut store = MemoryBackend {
            image: vec![0; 8],
            initialized: false,
            delay: Duration::ZERO,
            deadline: Instant::now() + Duration::from_secs(1),
            counts: Arc::default(),
        };
        let address = store.image.as_ptr();
        let mut loaded = [0; 8];
        assert!(!store.load(&mut loaded).unwrap());
        store.replace(&[1; 8]).unwrap();
        assert!(store.replace(&[2; 7]).is_err());
        assert!(store.load(&mut loaded).unwrap());
        assert_eq!(loaded, [1; 8]);
        assert_eq!(address, store.image.as_ptr());
        assert_eq!(store.counts.writes.load(Ordering::Relaxed), 1);
    }
    #[test]
    fn memory_regions_validate_all_before_mutation_and_initialize_complete_image() {
        let mut store = MemoryBackend {
            image: vec![0xa5; 8],
            initialized: false,
            delay: Duration::ZERO,
            deadline: Instant::now() + Duration::from_secs(30),
            counts: Arc::default(),
        };
        let address = store.image.as_ptr();
        for initialized in [false, true] {
            store.initialized = initialized;
            let old = store.image.clone();
            for bad in [
                vec![], vec![0..0], vec![4..3], vec![0..9],
                vec![0..3, 2..4], vec![5..7, 1..3], vec![0..2, 4..4],
                vec![0..2, 3..9], vec![0..2, usize::MAX..usize::MAX],
            ] {
                assert!(store.replace_regions(&[1; 8], &bad).is_err());
                assert_eq!(store.image, old);
                assert_eq!(store.initialized, initialized);
            }
            assert!(store.replace_regions(&[1; 7], &[0..2]).is_err());
            assert!(store.replace_regions(&[1; 9], &[0..2]).is_err());
            assert_eq!(store.image, old);
            assert_eq!(store.counts.writes.load(Ordering::Relaxed), 0);
            assert_eq!(store.counts.bytes.load(Ordering::Relaxed), 0);
        }
        store.initialized = false;
        // A subset on first use still initializes every byte, not just 0..2.
        store.replace_regions(&[1; 8], &[0..2]).unwrap();
        assert_eq!(store.image, [1; 8]);
        assert_eq!(store.counts.bytes.load(Ordering::Relaxed), 8);
        let next = [2, 2, 1, 1, 1, 3, 3, 3];
        store.replace_regions(&next, &[0..2, 5..8]).unwrap();
        assert_eq!(store.image, next);
        assert_eq!(store.counts.writes.load(Ordering::Relaxed), 2);
        assert_eq!(store.counts.bytes.load(Ordering::Relaxed), 8 + 5);
        assert_eq!(store.image.as_ptr(), address);
    }

    #[test]
    fn memory_regions_deadline_errors_precede_the_entire_batch() {
        for delay in [Duration::ZERO, Duration::from_millis(10)] {
            let mut store = MemoryBackend {
                image: vec![1; 8],
                initialized: true,
                delay,
                deadline: Instant::now() + delay / 2,
                counts: Arc::default(),
            };
            assert!(store.replace_regions(&[2; 8], &[0..2, 2..8]).is_err());
            assert_eq!(store.image, [1; 8]);
            assert_eq!(store.counts.writes.load(Ordering::Relaxed), 0);
            assert_eq!(store.counts.bytes.load(Ordering::Relaxed), 0);
        }
    }

    #[test]
    fn memory_regions_count_only_metadata_for_forty_vote_and_countdown_fences() {
        use crate::engine::{
            BftHeight64, Config, Descriptor, Member, Status, Step, Storage, Timer, Timeouts,
            Vote, VoteContent, VoteKind,
        };
        let limits = durable::Limits { max_members: 4, max_body: 1 << 20 };
        let layout = durable::image_regions(limits).unwrap();
        let size = durable::image_size(limits).unwrap();
        let counts = Arc::new(StoreCounts::default());
        let backend = MemoryBackend {
            image: vec![0xa5; size],
            initialized: false,
            delay: Duration::ZERO,
            deadline: Instant::now() + Duration::from_secs(30),
            counts: counts.clone(),
        };
        let config = Config::new(
            [42; 32],
            (0..4).map(|i| Member::single_ed25519(VerificationKeyBytes::from(&key(i)).into(), 1)).collect(),
            limits.max_body,
            10,
            Timeouts { propose: 100, prevote: 100, precommit: 100,
                inc_propose: 3, inc_prevote: 1, inc_precommit: 2 },
        ).unwrap();
        let mut descriptor = Descriptor {
            height: BftHeight64(1), config: config.hash(), round: 0, step: Step::Propose,
            locked_round: None, locked_id: None, valid_round: None, slot: None,
            justified: false, vc: None, entry: None, pending: None,
            statuses: [Status::Invalid; 3], body_generations: [0; 3],
            next_generation: 1,
            timers: [Timer { active: true, remaining: 100, height: BftHeight64(1), round: 0 }; 4],
            height_remaining: 100, grid_remaining: 10,
            intents: [None; 3], proposal_intent: None, proposal_published: false,
        };
        let vote = Vote::sign(&config, &key(0), VoteContent {
            height: BftHeight64(1), round: 0, kind: VoteKind::Prevote,
            id: Some([7; 32]), signer: 0,
        });
        let mut store = durable::DurableStore::open_buffered(backend, limits).unwrap();
        store.seal_config(&config).unwrap();
        store.write_descriptor(&descriptor).unwrap();
        for slot in 0..3 {
            store.write_body(slot, b"body").unwrap();
        }
        store.flush_publication().unwrap();
        assert_eq!(counts.writes.load(Ordering::Relaxed), 1);
        assert_eq!(counts.bytes.load(Ordering::Relaxed), size as u64);
        for _ in 0..20 {
            descriptor.height_remaining -= 1;
            descriptor.timers[0].remaining -= 1;
            store.write_progress_descriptor(&descriptor).unwrap();
            store.flush().unwrap();
            store.write_region_row(0, 0, Some(vote.clone())).unwrap();
            store.write_own(VoteKind::Prevote, vote.clone()).unwrap();
            store.flush_publication().unwrap();
        }
        assert_eq!(counts.writes.load(Ordering::Relaxed), 1 + 40);
        assert_eq!(counts.bytes.load(Ordering::Relaxed), (size + 40 * layout[0].len()) as u64);
        // Same-length rewrite is still one full body region plus metadata.
        store.write_body(1, b"next").unwrap();
        store.flush().unwrap();
        let copied = size + 41 * layout[0].len() + limits.max_body;
        assert_eq!(counts.bytes.load(Ordering::Relaxed), copied as u64);
        assert_eq!(counts.writes.load(Ordering::Relaxed), 42);
        store.flush().unwrap();
        store.flush_publication().unwrap();
        let reopened = durable::DurableStore::open_buffered(store.into_backend(), limits).unwrap();
        assert_eq!(reopened.body(0), b"body");
        assert_eq!(reopened.body(1), b"next");
        assert_eq!(reopened.body(2), b"body");
        assert_eq!(reopened.descriptor(), Some(&descriptor));
        assert_eq!(counts.writes.load(Ordering::Relaxed), 42);
        assert_eq!(counts.bytes.load(Ordering::Relaxed), copied as u64);
    }

    #[test]
    fn counters_and_nearest_rank_have_explicit_units() {
        assert_eq!(percentiles(&[]), None);
        assert_eq!(
            percentiles(&[1., 2., 3., 4.]).unwrap(),
            Percentiles {
                p50: 2.,
                p95: 4.,
                p99: 4.
            }
        );
        let text = "Inter-| Receive | Transmit\n lo: 9999 99 0 0 0 0 0 0 1234 12 0 0 0 0 0 0\n";
        assert_eq!(
            parse_loopback(text).unwrap(),
            LoopbackCounters {
                tx_bytes: 1234,
                tx_packets: 12
            }
        );
        assert!(parse_loopback("lo: 1").is_err());
        assert_eq!(
            parse_tc(br#"[{"kind":"clsact","bytes":162,"packets":1},{"kind":"netem","drops":1}]"#)
                .unwrap()
                .unwrap(),
            TcCounters {
                pre_impairment_accounted_bytes: 162,
                pre_impairment_packets: 1,
                netem_drops: 1
            }
        );
        assert_eq!(parse_tc(b"[]").unwrap(), None);
    }
    #[test]
    fn barrier_hides_tip_until_all_online_independent_exports() {
        let config = BenchConfig {
            heights: 2,
            warmup: 1,
            headers: 0,
            ..Default::default()
        };
        let mut c = Cohort {
            members: roster(4),
            origin: Instant::now(),
            committed: 0,
            committed_id: ValueId::NIL,
            parents: vec![FatPointerToBftBlock::null(); 4],
            reports: vec![],
            rounds: vec![0; 4],
            round_counts: vec![0; 4],
            last_rounds: vec![None; 4],
            failure: None,
            completed: false,
            measured_start: None,
            measured_end: None,
            sampler: Sampler {
                observers: vec![],
                stores: vec![],
                scope: None,
                deadline: Instant::now() + Duration::from_secs(1),
                metrics: vec![],
            },
            config,
        };
        c.open_height(0.0);
        let body = mock_body(1, FatPointerToBftBlock::null(), 0).unwrap();
        let id = ValueId::from(tfc_body_id(&body.0));
        for i in 0..3 {
            c.decision(i, body.clone(), pointer(4, &[0, 1, 2], 1, id), i as f64 + 1.);
            assert_eq!(c.tip().height, zcash_primitives::bft::BftHeight64(0));
        }
        let mut partial = c.reports[0].clone();
        partial.measured = true;
        let (latencies, counts) = latency_summary(&[partial]);
        assert_eq!(
            counts,
            BTreeMap::from([("first".into(), 1), ("quorum".into(), 1), ("all".into(), 0)])
        );
        assert_eq!(latencies.first.unwrap().p50, 1.);
        assert_eq!(latencies.quorum.unwrap().p50, 3.);
        assert!(latencies.all.is_none());
        assert!(c.measured_start.is_none());
        c.decision(3, body, pointer(4, &[0, 2, 3], 1, id), 4.);
        assert_eq!(c.tip().height, zcash_primitives::bft::BftHeight64(1));
        assert!(c.measured_start.is_some());
        assert_eq!(c.reports[0].quorum_latency_ms, Some(3.));
        assert_eq!(c.reports[0].all_latency_ms, Some(4.));
        assert_eq!(c.reports[1].start_at_ms, 4.);
    }
    #[test]
    fn cancelling_library_future_releases_owned_runtime_and_loopback_sockets() {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let sentinel = tokio::spawn(std::future::pending::<()>());
                let (send, receive) = tokio::sync::oneshot::channel();
                let config = BenchConfig {
                    heights: 2,
                    warmup: 0,
                    headers: 1,
                    max_body: 4096,
                    timeout_secs: 5,
                    host_delay_ms: 1000,
                    ..Default::default()
                };
                let task = tokio::spawn(run_inner(config, move |weak, ports| {
                    let _ = send.send((weak, ports));
                }));
                let (weak, ports) = receive.await.unwrap();
                tokio::time::timeout(Duration::from_secs(2), async {
                    loop {
                        let booted = weak.upgrade().is_some_and(|c| {
                            c.lock()
                                .unwrap()
                                .sampler
                                .stores
                                .iter()
                                .all(|s| s.writes.load(Ordering::Relaxed) > 0)
                        });
                        if booted {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                })
                .await
                .expect("owned nodes booted");
                task.abort();
                assert!(task.await.unwrap_err().is_cancelled());
                tokio::time::timeout(Duration::from_secs(2), async {
                    while weak.upgrade().is_some() {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                    loop {
                        let rebound: io::Result<Vec<_>> = ports
                            .iter()
                            .map(|&port| UdpSocket::bind((Ipv6Addr::LOCALHOST, port)))
                            .collect();
                        if rebound.is_ok() {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                })
                .await
                .expect("cancelled nodes released cohort, transports and sockets");
                assert!(!sentinel.is_finished(), "unrelated task survived");
                sentinel.abort();
                let _ = sentinel.await;
            });
    }
    #[test]
    #[cfg(unix)]
    fn boundary_subprocess_timeout_kills_and_reaps_only_its_child() {
        let mut sentinel = std::process::Command::new("sleep")
            .arg("10")
            .spawn()
            .unwrap();
        let start = Instant::now();
        let error = bounded_output(
            std::process::Command::new("sleep").arg("10"),
            start + Duration::from_millis(20),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(sentinel.try_wait().unwrap().is_none());
        sentinel.kill().unwrap();
        sentinel.wait().unwrap();
        // An inherited writer outliving the direct child must not block EOF.
        let error = bounded_output(
            std::process::Command::new("sh").args(["-c", "sleep 0.1 & exit 0"]),
            Instant::now() + Duration::from_millis(20),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        // Expired counter sampling still retains app/store/lo samples, not an error.
        let sample = Sampler {
            observers: vec![],
            stores: vec![],
            metrics: vec![],
            scope: Some("test".into()),
            deadline: Instant::now(),
        }
        .snapshot(Instant::now())
        .unwrap();
        assert!(sample.loopback.is_some());
        assert!(sample.tc_error.is_some());
    }
}
