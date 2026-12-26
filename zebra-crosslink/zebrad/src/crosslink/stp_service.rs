//! The node's STP endpoint: discovery of its lightwalletd gRPC server, the visualizer feed
//! and authorized control calls, in the `crosslink_visualizer_link` protocol.
//!
//! Chain data for wallets stays on lightwalletd gRPC; this endpoint only tells a wallet where
//! and how to reach that (port, TLS certificate to pin) and carries what gRPC has no call for.
//!
//! - Identity: the node's STP keypair comes from seed text (`stp.seed`, else a
//!   random seed persisted in the state directory, see [load_or_create_seed]), hashed to the
//!   32-byte STP seed by [seed_from_text]. The resulting STP address is printed at startup.
//! - Viewing (`Hello`, `Discover`, `VizSubscribe`) is open to any STP peer. `Control` is only for
//!   peers whose static public key is in `stp.control_keys`; the key is the one
//!   the Noise IK handshake proved (`Event::Connected { address.key }`, set from the
//!   initiator's static key, shielded_transport_pigeon-6.0.0 src/stp.rs:8527, 8687, 4949).
//! - STP messages are unordered and best-effort: a client resends a request that got no
//!   answer, with the same id. Requests of one peer are handled in arrival order by that
//!   peer's task, and control answers are cached by id, so a resent control call is answered
//!   from the cache and never runs twice.
//! - The visualizer feed is pushed ([serve_peer]): a subscribed peer gets a
//!   [crosslink_visualizer_link::VizUpdate] of what changed when the best chain tip, the BFT
//!   decided tip, finality or the PoW peers change, re-read every
//!   [crosslink_visualizer_link::VIZ_REFRESH] for what has no notification, coalesced to one
//!   update per [crosslink_visualizer_link::VIZ_MIN_INTERVAL] and held back while its
//!   unacknowledged updates fill [crosslink_visualizer_link::VIZ_IN_FLIGHT_BUDGET]. A peer has
//!   one update slot: no new update is made while the last one waits for room in STP's queue,
//!   so a slow peer gets fewer, larger updates and never a backlog.

use super::*;

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crosslink_visualizer_link::{
    ClientMsg, ControlCmd, ControlResult, Discovery, FromNode, NodeMsg, ToNode,
    MAX_MESSAGE_SIZE, PROTOCOL_VERSION, STP_APP_PROTOCOL,
};
use shielded_transport_pigeon::pump::Event;
use shielded_transport_pigeon::stp::{
    b64, new_keypair_from_connect_magic1_with_seed, new_pump_with_options, ConnectionKey, Dscp,
    IdentityKeyPair, NetworkThreadOptions, STPAddress,
    CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
};
use tokio::sync::Notify;
use tracing::{error, info, warn};


/// The blake3 `derive_key` context that turns the seed text into the 32-byte STP seed.
pub const SEED_HASH_CONTEXT: &str = "crosslink zebrad STP identity seed v1";

/// The file in the state directory holding the generated seed text when the config has none.
pub const SEED_FILE_NAME: &str = "crosslink_stp_seed.txt";

/// Answered control calls remembered per peer, for resends.
const CONTROL_CACHE_LEN: usize = 64;

/// Hello, Discover and Control requests waiting for one peer's worker. Further ones are
/// dropped until it catches up; the client resends what gets no answer.
const MAX_QUEUED_CALLS: usize = 64;

/// Replies waiting for room in one peer's STP send queue; the oldest go first when full.
const MAX_QUEUED_REPLIES: usize = 64;

/// A peer heard nothing from for this long is dropped. Clients greet every 5 s.
const PEER_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// The `[stp]` section: the node's STP endpoint for wallets (discovery of the gRPC server,
/// the visualizer feed and control calls).
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct StpConfig {
    /// The address and UDP port of the endpoint. Unset: loopback (or every interface with
    /// `lightwalletd.public`) on the P2P port + 10002.
    pub listen_addr: Option<std::net::SocketAddr>,
    /// Seed text of the node's STP identity (any text; hashed with blake3 `derive_key`,
    /// context "crosslink zebrad STP identity seed v1"). Unset: a random seed is generated
    /// once and kept in the state directory as `crosslink_stp_seed.txt`.
    pub seed: Option<zebra_rpc::config::rpc::RedactedString>,
    /// Wallets allowed to make control calls (pause BFT, mining, load a test, export the
    /// chain, finalizer signatures): each an STP address, or its base64 public key, or that key
    /// as hex. Any STP peer may discover and view.
    pub control_keys: Vec<String>,
}

/// Hashes the configured seed text to the STP identity seed:
/// `blake3::derive_key(SEED_HASH_CONTEXT, text.trim().as_bytes())`.
pub fn seed_from_text(text: &str) -> [u8; 32] {
    blake3::derive_key(SEED_HASH_CONTEXT, text.trim().as_bytes())
}

/// The STP keypair for the seed text.
pub fn identity_from_text(text: &str) -> IdentityKeyPair {
    new_keypair_from_connect_magic1_with_seed(
        CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b,
        seed_from_text(text),
    )
    .expect("the Noise IK magic always derives a keypair")
}

/// The seed text: the configured one, else the one persisted at `state_dir/SEED_FILE_NAME`,
/// else a new random one (64 hex characters), written there (mode 0600 on Unix) first.
///
/// It lives in the state directory rather than in the config so the config file is never
/// rewritten, and the node keeps its address as long as it keeps its state.
pub fn load_or_create_seed(configured: Option<&str>, state_dir: &Path) -> std::io::Result<String> {
    if let Some(text) = configured {
        if !text.trim().is_empty() {
            return Ok(text.to_owned());
        }
    }
    let path = state_dir.join(SEED_FILE_NAME);
    match std::fs::read_to_string(&path) {
        Ok(text) if !text.trim().is_empty() => return Ok(text),
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let mut bytes = [0u8; 32];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut bytes);
    let text = hex::encode(bytes);
    std::fs::create_dir_all(state_dir)?;
    write_private(&path, text.as_bytes())?;
    info!("generated a new STP identity seed in {}", path.display());
    Ok(text)
}

/// Writes a file only its owner can read.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Reads one `stp.control_keys` entry: a client's whole STP address
/// (`[ip]:port:<b64 magic1>:<b64 key>`), its base64 public key alone (the last field of the
/// address), or the key as 64 hex characters.
pub fn parse_client_key(text: &str) -> Result<Vec<u8>, String> {
    let text = text.trim();
    if let Some(address) = STPAddress::parse(text) {
        return Ok(address.key);
    }
    // Hex first: 64 hex characters are valid base64 too.
    if text.len() == 64 {
        if let Ok(key) = hex::decode(text) {
            return Ok(key);
        }
    }
    let magic = b64(&CONNECT_MAGIC1_Noise_IK_25519_ChaChaPoly_BLAKE2b.to_le_bytes()[..6]);
    if let Some(address) = STPAddress::parse(&format!("[::]:1:{magic}:{text}")) {
        return Ok(address.key);
    }
    Err(format!(
        "{text:?} is not an STP address, a base64 STP public key or 64 hex characters"
    ))
}

/// The STP address clients use for a node listening on `listen` with `keypair`. An IPv4 IP is
/// written IPv4-mapped, as STP addresses are.
pub fn stp_address(listen: SocketAddr, keypair: &IdentityKeyPair) -> STPAddress {
    let ip = match listen.ip() {
        IpAddr::V4(ip) => ip.to_ipv6_mapped(),
        IpAddr::V6(ip) => ip,
    };
    STPAddress::from(ip, listen.port(), keypair)
}

/// The STP address lines zebrad prints at startup, for a node listening on `listen` with
/// `keypair`. A wildcard `listen` IP is no address a wallet can dial, so then the first line has
/// `public_ip` (`network.external_addr`'s IP) in its place, or a `[<public-ip>]` placeholder and
/// a hint when that is unset, and a second line gives the loopback form for wallets on this host.
pub fn printed_addresses(listen: SocketAddr, public_ip: Option<IpAddr>, keypair: &IdentityKeyPair) -> Vec<String> {
    if !listen.ip().is_unspecified() {
        return vec![format!("Crosslink STP address: {:?}", stp_address(listen, keypair))];
    }
    let port = listen.port();
    let local = format!("{:?}", stp_address(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port), keypair));
    let public = match public_ip.filter(|ip| !ip.is_unspecified()) {
        Some(ip) => format!("{:?}", stp_address(SocketAddr::new(ip, port), keypair)),
        None => {
            let (_, rest) = local.split_once(']').expect("an STP address starts with [ip]");
            format!("[<public-ip>]{rest} (replace <public-ip> with this host's public IP address, \
                     or set network.external_addr)")
        }
    };
    vec![
        format!("Crosslink STP address: {public}"),
        format!("Crosslink STP address on this host: {local}"),
    ]
}

/// The node's finalizer (tenderlink) signing key.
#[derive(Clone)]
pub struct FinalizerKey {
    /// The identity's hot keys and the cold key that certifies them.
    pub keys: zebra_state::new_network::bft::NodeFinalizerKeys,
    /// The network's genesis block hash, which a hot-key certificate names.
    pub chain_id: [u8; 32],
}

/// What the STP service needs from zebrad.
pub struct StpSetup {
    pub keypair: IdentityKeyPair,
    pub listen: SocketAddr,
    /// Client static public keys allowed to make control calls.
    pub control_keys: Vec<Vec<u8>>,
    /// Sent to every `Discover`.
    pub discovery: Discovery,
    /// The node's finalizer keys; they never leave the node.
    pub finalizer_key: Option<FinalizerKey>,
    /// The best chain tip, whose changes push visualizer updates.
    pub latest_chain_tip: zebra_state::LatestChainTip,
}

/// The running STP service. Dropping it does not stop it; call [StpService::stop].
pub struct StpService {
    pub address: STPAddress,
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl StpService {
    /// Stops the pump and the service loop, and waits for them.
    pub fn stop(self) {
        self.stop.store(true, Ordering::Release);
        for thread in self.threads {
            let _ = thread.join();
        }
    }
}

/// Starts the endpoint on `setup.listen`: a thread runs STP's pump, another its endpoint, and
/// each connected peer gets a task on the current tokio runtime.
pub fn spawn(handle: NodeHandle, setup: StpSetup) -> std::io::Result<StpService> {
    let address = stp_address(setup.listen, &setup.keypair);
    // STP 6.0 binds one address only on Linux (elsewhere new_pump_with_options panics
    // "binding a specific address ... is only supported on Linux"); other systems listen on
    // every interface. Viewing is open to any peer anyway, and control is authorized by key.
    let bind_ip = match setup.listen.ip() {
        ip if ip.is_unspecified() => None,
        ip if cfg!(target_os = "linux") => Some(ip),
        ip => {
            warn!("STP endpoint: binding {ip} alone needs Linux; listening on every interface, port {}",
                  setup.listen.port());
            None
        }
    };
    let (mut pump, mut endpoint) = new_pump_with_options(
        vec![setup.keypair.clone()],
        setup.listen.port(),
        None,
        // As tenderlink (tenderlink/src/lib.rs SharedTransport::new).
        (1_000_000, 512 * 1024, 256 * 1024 * 1024),
        MAX_MESSAGE_SIZE,
        NetworkThreadOptions {
            application_protocols: vec![STP_APP_PROTOCOL],
            send_queue_count: 1,
            bind_ip,
            ..Default::default()
        },
    );
    let stop = Arc::new(AtomicBool::new(false));
    let rt = tokio::runtime::Handle::current();

    let pump_thread = {
        let stop = stop.clone();
        std::thread::Builder::new().name("stp-pump".into()).spawn(move || {
            // run_for parks on the socket when idle; the slice bounds how long stop waits.
            while !stop.load(Ordering::Acquire) {
                pump.run_for(Duration::from_millis(50));
            }
        })?
    };

    let shared = Arc::new(Shared {
        handle,
        control_keys: setup.control_keys,
        discovery: setup.discovery,
        finalizer_key: setup.finalizer_key,
        latest_chain_tip: setup.latest_chain_tip,
        cold_requests: PendingColdRequests::default(),
    });
    let service_thread = {
        let stop = stop.clone();
        std::thread::Builder::new().name("stp-service".into()).spawn(move || {
            // Each peer has its own queues and worker, so a slow or vanished peer holds up
            // only itself. Dropping a Peer stops its worker.
            let mut peers: HashMap<ConnectionKey, Peer> = HashMap::new();
            let mut last_sweep = Instant::now();
            while !stop.load(Ordering::Acquire) && !zebra_chain::shutdown::is_shutting_down() {
                let mut busy = false;
                for _ in 0..256 {
                    let Some(event) = endpoint.try_recv() else { break };
                    busy = true;
                    match event {
                        Event::Connected { peer, address, .. } => {
                            info!("STP client connected: {address:?}");
                            peers.insert(peer, Peer::spawn(&rt, shared.clone(), address.key));
                        }
                        Event::Disconnected { peer, reason } => {
                            if peers.remove(&peer).is_some() {
                                info!("STP client disconnected: {reason:?}");
                            }
                        }
                        Event::Message { peer, data } => {
                            let Some(state) = peers.get_mut(&peer) else {
                                warn!("STP message from an unknown connection, dropped");
                                continue;
                            };
                            state.last_heard = Instant::now();
                            match crosslink_visualizer_link::decode::<ToNode>(&data) {
                                Ok(ToNode { msg: ClientMsg::Disconnect, .. }) => {
                                    peers.remove(&peer);
                                    endpoint.try_disconnect(peer);
                                    info!("STP client disconnected: it said goodbye");
                                }
                                Ok(request) => state.queues.push(request),
                                Err(err) => state.queues.reply(0, NodeMsg::Error(format!("undecodable request: {err:?}"))),
                            }
                        }
                        Event::ConnectFailed { .. } => {}
                    }
                }
                if last_sweep.elapsed() >= Duration::from_secs(1) {
                    last_sweep = Instant::now();
                    peers.retain(|peer, state| {
                        let alive = state.last_heard.elapsed() < PEER_IDLE_TIMEOUT;
                        if !alive {
                            endpoint.try_disconnect(*peer);
                            info!("STP client disconnected: silent for {} s", PEER_IDLE_TIMEOUT.as_secs());
                        }
                        alive
                    });
                }
                for (peer, state) in &peers {
                    let mut outbox = state.queues.outbox.lock().expect("unpoisoned");
                    while let Some(bytes) = outbox.front_mut() {
                        if endpoint.try_send(*peer, 0, Dscp::BestEffort, bytes) {
                            outbox.pop_front();
                            busy = true;
                        } else {
                            break;
                        }
                    }
                    if outbox.is_empty() {
                        let mut slot = state.queues.viz_out.lock().expect("unpoisoned");
                        if let Some(bytes) = slot.as_mut() {
                            if endpoint.try_send(*peer, 0, Dscp::BestEffort, bytes) {
                                *slot = None;
                                busy = true;
                                // the worker may be waiting for the slot
                                state.queues.wake.notify_one();
                            }
                        }
                    }
                }
                if !busy {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            drop(peers);
            endpoint.close();
        })?
    };

    Ok(StpService { address, stop, threads: vec![service_thread, pump_thread] })
}

struct Shared {
    handle: NodeHandle,
    control_keys: Vec<Vec<u8>>,
    discovery: Discovery,
    finalizer_key: Option<FinalizerKey>,
    latest_chain_tip: zebra_state::LatestChainTip,
    cold_requests: PendingColdRequests,
}

/// How many prepared cold sign requests a node keeps unanswered; the oldest goes first.
const MAX_PENDING_COLD_REQUESTS: usize = 16;

/// The cold sign requests this node prepared and has not had answered, newest last, at most
/// [MAX_PENDING_COLD_REQUESTS]: a response names its request only by digest. A restart forgets
/// them, and preparing again makes the same request, which the same response answers.
#[derive(Default)]
struct PendingColdRequests(std::sync::Mutex<Vec<zcash_primitives::bft::cold_sign::ColdSignRequest>>);

impl PendingColdRequests {
    /// Keeps `request` as the newest, once; past the bound the oldest is forgotten.
    fn remember(&self, request: zcash_primitives::bft::cold_sign::ColdSignRequest) {
        let mut pending = self.0.lock().unwrap();
        pending.retain(|held| *held != request);
        pending.push(request);
        if pending.len() > MAX_PENDING_COLD_REQUESTS {
            pending.remove(0);
        }
    }

    /// The kept request whose digest is `digest`.
    fn find(&self, digest: &[u8; 32]) -> Option<zcash_primitives::bft::cold_sign::ColdSignRequest> {
        self.0.lock().unwrap().iter().find(|held| held.digest() == *digest).cloned()
    }

    /// Forgets `request`, now answered.
    fn forget(&self, request: &zcash_primitives::bft::cold_sign::ColdSignRequest) {
        self.0.lock().unwrap().retain(|held| held != request);
    }
}

/// The visualizer subscription messages of one peer not yet taken by its worker. Each says
/// what the peer wants now, so only the newest of a kind matters.
#[derive(Default)]
struct VizInbox {
    /// The newest `VizSubscribe` (`Some`) or `VizUnsubscribe` (`None`).
    subscription: Option<Option<(crosslink_visualizer_link::RequestToZebra, u64, u64)>>,
    /// The newest acknowledgement, (stream, seq).
    ack: Option<(u64, u64)>,
}

/// Requests of one peer waiting for its worker.
#[derive(Default)]
struct Inbox {
    closed: bool,
    /// Hello, Discover and Control, in arrival order, at most [MAX_QUEUED_CALLS].
    calls: VecDeque<ToNode>,
    viz: VizInbox,
}

impl Inbox {
    fn push(&mut self, request: ToNode) {
        if self.closed {
            return;
        }
        match request.msg {
            ClientMsg::VizSubscribe { request, stream, seq } => {
                self.viz.subscription = Some(Some((request, stream, seq)));
                self.note_ack(stream, seq);
            }
            ClientMsg::VizUnsubscribe => self.viz.subscription = Some(None),
            ClientMsg::VizAck { stream, seq } => self.note_ack(stream, seq),
            _ if self.calls.len() >= MAX_QUEUED_CALLS => {}
            _ => self.calls.push_back(request),
        }
    }

    fn note_ack(&mut self, stream: u64, seq: u64) {
        match self.viz.ack {
            Some((s, newest)) if s == stream && newest >= seq => {}
            _ => self.viz.ack = Some((stream, seq)),
        }
    }

    /// The next call, in arrival order.
    fn pop(&mut self) -> Option<ToNode> {
        self.calls.pop_front()
    }
}

/// What a peer's worker and the service loop share.
#[derive(Default)]
struct PeerQueues {
    inbox: Mutex<Inbox>,
    wake: Notify,
    /// Encoded replies waiting for room in STP's send queue, at most [MAX_QUEUED_REPLIES].
    outbox: Mutex<VecDeque<Vec<u8>>>,
    /// The visualizer update waiting for room in STP's send queue, sent after the replies.
    /// The worker makes the next one only once this is taken.
    viz_out: Mutex<Option<Vec<u8>>>,
}

impl PeerQueues {
    /// A worker can stay in the same poll after abort. Serialize synchronous
    /// control effects with disconnect, including calls it has already popped.
    fn while_connected(&self, apply: impl FnOnce() -> ControlResult) -> ControlResult {
        let inbox = self.inbox.lock().expect("unpoisoned");
        if inbox.closed {
            return ControlResult::Failed("peer disconnected".into());
        }
        apply()
    }

    /// Whether the peer is still connected. A command that signs checks this before its key
    /// signs, off the worker, as well as after through [PeerQueues::while_connected], so a call
    /// popped after disconnect makes no key sign. A disconnect while the key signs is caught
    /// only after it.
    fn connected(&self) -> bool {
        !self.inbox.lock().expect("unpoisoned").closed
    }

    fn push(&self, request: ToNode) {
        self.inbox.lock().expect("unpoisoned").push(request);
        self.wake.notify_one();
    }

    fn pop_call(&self) -> Option<ToNode> {
        self.inbox.lock().expect("unpoisoned").pop()
    }

    fn take_viz(&self) -> VizInbox {
        std::mem::take(&mut self.inbox.lock().expect("unpoisoned").viz)
    }

    fn reply_bytes(&self, bytes: Vec<u8>) {
        let mut outbox = self.outbox.lock().expect("unpoisoned");
        if outbox.len() >= MAX_QUEUED_REPLIES {
            outbox.pop_front();
        }
        outbox.push_back(bytes);
    }

    fn reply(&self, id: u64, msg: NodeMsg) {
        if let Some(bytes) = encode(id, msg) {
            self.reply_bytes(bytes);
        }
    }
}

/// A connected peer: its queues, its worker task and when it was last heard from.
struct Peer {
    queues: Arc<PeerQueues>,
    worker: tokio::task::JoinHandle<()>,
    last_heard: Instant,
}

impl Drop for Peer {
    /// A peer that is gone gets no more work done: whatever it had queued is dropped with it.
    fn drop(&mut self) {
        *self.queues.inbox.lock().expect("unpoisoned") = Inbox { closed: true, ..Inbox::default() };
        self.worker.abort();
    }
}

impl Peer {
    fn spawn(rt: &tokio::runtime::Handle, shared: Arc<Shared>, key: Vec<u8>) -> Peer {
        let queues = Arc::new(PeerQueues::default());
        let worker = rt.spawn(serve_peer(shared, key, queues.clone()));
        Peer { queues, worker, last_heard: Instant::now() }
    }
}

/// A peer's visualizer subscription.
struct Subscription {
    request: crosslink_visualizer_link::RequestToZebra,
    encoder: crosslink_visualizer_link::DeltaEncoder,
    pacer: crosslink_visualizer_link::PushPacer,
    /// Send the inspection even if unchanged: the client asked for it again.
    resend_inspection: bool,
}

/// What a subscription is pushed on: the node's change notifications.
struct VizChanges {
    tip: zebra_state::LatestChainTip,
    decided: tokio::sync::watch::Receiver<Option<Arc<zebra_state::new_network::bft::DecidedTip>>>,
    fin: tokio::sync::watch::Receiver<Option<(ZebBlockHeight, ZebBlockHash)>>,
    peers: tokio::sync::watch::Receiver<Vec<zebra_state::new_network::PowPeer>>,
}

impl VizChanges {
    fn new(shared: &Shared) -> Self {
        VizChanges {
            tip: shared.latest_chain_tip.clone(),
            decided: zebra_state::new_network::bft::decided_tip_rx(),
            fin: zebra_state::new_network::fin::fin_change_rx(),
            peers: zebra_state::new_network::POW_PEERS.subscribe(),
        }
    }

    /// Returns at the next change. A closed channel never returns.
    async fn changed(&mut self) {
        use zebra_chain::chain_tip::ChainTip;
        async fn watch<T>(rx: &mut tokio::sync::watch::Receiver<T>) {
            if rx.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
        tokio::select! {
            result = self.tip.best_tip_changed() => {
                if result.is_err() {
                    std::future::pending::<()>().await;
                }
            }
            () = watch(&mut self.decided) => {}
            () = watch(&mut self.fin) => {}
            () = watch(&mut self.peers) => {}
        }
    }

    /// Marks everything seen, so only later changes wake.
    fn mark_seen(&mut self) {
        use zebra_chain::chain_tip::ChainTip;
        self.tip.mark_best_tip_seen();
        self.decided.mark_unchanged();
        self.fin.mark_unchanged();
        self.peers.mark_unchanged();
    }
}

/// Answers one peer's calls in arrival order and pushes its visualizer subscription, until its
/// [Peer] is dropped.
async fn serve_peer(shared: Arc<Shared>, key: Vec<u8>, queues: Arc<PeerQueues>) {
    use crosslink_visualizer_link::{DeltaEncoder, PushPacer, PushStep, INSPECTION_KEY};
    let authorized = shared.control_keys.iter().any(|allowed| *allowed == key);
    let mut viz = VizResponder::new(shared.handle.clone(), shared.handle.params);
    let mut answered: VecDeque<(u64, Vec<u8>)> = VecDeque::new();
    let mut subscription: Option<Subscription> = None;
    let mut changes = VizChanges::new(&shared);
    loop {
        while let Some(request) = queues.pop_call() {
            answer_call(&shared, authorized, &queues, &mut answered, request).await;
        }

        let inbox = queues.take_viz();
        match inbox.subscription {
            Some(None) => subscription = None,
            Some(Some((request, stream, seq))) => match subscription.as_mut() {
                Some(sub) => {
                    if format!("{:?}", sub.request) != format!("{request:?}") {
                        sub.resend_inspection = request.want_to_inspect_block != sub.request.want_to_inspect_block
                            || sub.resend_inspection;
                        sub.request = request;
                        sub.pacer.mark_dirty();
                    }
                    // A client that holds less than it acknowledged (nothing, or another
                    // stream) restarts from a full snapshot. One that has acknowledged nothing
                    // yet gets one anyway: a resubscription while the first, large update is
                    // still on its way must not send a second.
                    if sub.encoder.acked_holds().is_some() && (stream != sub.encoder.stream() || seq == 0) {
                        sub.encoder.reset();
                        sub.pacer.mark_dirty();
                    }
                }
                None => {
                    changes.mark_seen();
                    subscription = Some(Subscription {
                        request,
                        encoder: DeltaEncoder::new(rand::random::<u64>() | 1),
                        pacer: PushPacer::new(),
                        resend_inspection: false,
                    });
                }
            },
            None => {}
        }
        if let (Some((stream, seq)), Some(sub)) = (inbox.ack, subscription.as_mut()) {
            // An acknowledgement of another stream is from before this subscription: the
            // client holds nothing of this one, which is what the encoder assumes until it
            // acknowledges an update of it.
            if stream == sub.encoder.stream() {
                sub.encoder.on_ack(stream, seq);
            }
        }

        let mut wait_until = None;
        if let Some(sub) = subscription.as_mut() {
            let now = Instant::now();
            let slot_busy = queues.viz_out.lock().expect("unpoisoned").is_some();
            match sub.pacer.next(now, sub.encoder.in_flight_bytes(now)) {
                // the service loop wakes the worker when it takes the slot
                PushStep::Snapshot { .. } if slot_busy => {}
                PushStep::Snapshot { always } => {
                    changes.mark_seen();
                    viz.set_client_holds(sub.encoder.acked_holds());
                    let snapshot = viz.respond(&sub.request).await;
                    let now = Instant::now();
                    let mut sent = false;
                    if let Some(snapshot) = snapshot {
                        let force: &[_] = if sub.resend_inspection { &[INSPECTION_KEY] } else { &[] };
                        if let Some(update) = sub.encoder.encode(&snapshot, force, always, now) {
                            let seq = update.seq;
                            if let Some(bytes) = encode(0, NodeMsg::VizUpdate(update)) {
                                sub.encoder.note_sent(seq, bytes.len(), now);
                                *queues.viz_out.lock().expect("unpoisoned") = Some(bytes);
                                sent = true;
                            }
                        }
                        sub.resend_inspection = false;
                    }
                    sub.pacer.did_read(now, sent);
                    continue;
                }
                PushStep::WaitUntil(at) => wait_until = Some(at),
            }
        }

        let subscribed = subscription.is_some();
        let sleep = tokio::time::sleep_until(wait_until.unwrap_or_else(Instant::now).into());
        tokio::select! {
            // a push since the checks above left a permit, so this returns at once
            () = queues.wake.notified() => {}
            () = changes.changed(), if subscribed => {
                if let Some(sub) = subscription.as_mut() {
                    sub.pacer.mark_dirty();
                }
            }
            () = sleep, if wait_until.is_some() => {}
        }
    }
}

/// Answers one Hello, Discover or Control call.
async fn answer_call(
    shared: &Shared,
    authorized: bool,
    queues: &PeerQueues,
    answered: &mut VecDeque<(u64, Vec<u8>)>,
    request: ToNode,
) {
    let id = request.id;
    let msg = match request.msg {
        ClientMsg::Hello { protocol_version } => {
            if protocol_version != PROTOCOL_VERSION {
                NodeMsg::Error(format!(
                    "protocol version {protocol_version} unsupported; this node speaks {PROTOCOL_VERSION}"
                ))
            } else {
                NodeMsg::Hello { protocol_version: PROTOCOL_VERSION }
            }
        }
        ClientMsg::Discover => NodeMsg::Discovery(shared.discovery.clone()),
        // The service loop handles Disconnect and the inbox the subscription messages; they
        // never reach here.
        ClientMsg::Disconnect | ClientMsg::VizSubscribe { .. } | ClientMsg::VizAck { .. } | ClientMsg::VizUnsubscribe => {
            return
        }
        ClientMsg::Control(cmd) => {
            if let Some((_, bytes)) = answered.iter().find(|(done, _)| *done == id) {
                queues.reply_bytes(bytes.clone());
                return;
            }
            let result = if authorized { control(shared, queues, cmd).await } else { ControlResult::Unauthorized };
            if let Some(bytes) = encode(id, NodeMsg::ControlResult(result)) {
                if answered.len() >= CONTROL_CACHE_LEN {
                    answered.pop_front();
                }
                answered.push_back((id, bytes.clone()));
                queues.reply_bytes(bytes);
            }
            return;
        }
    };
    queues.reply(id, msg);
}

fn encode(id: u64, msg: NodeMsg) -> Option<Vec<u8>> {
    match crosslink_visualizer_link::encode(&FromNode { id, msg }) {
        Ok(bytes) => Some(bytes),
        Err(err) => {
            error!("STP reply {id} not sent: {err:?}");
            None
        }
    }
}

/// Whether the internal miner mines. Set from `mining.internal_miner` at startup and by
/// [ControlCmd::SetMining].
pub(crate) static MINING_ENABLED: std::sync::LazyLock<tokio::sync::watch::Sender<bool>> =
    std::sync::LazyLock::new(|| tokio::sync::watch::channel(false).0);

async fn control(shared: &Shared, queues: &PeerQueues, cmd: ControlCmd) -> ControlResult {
    use zcash_primitives::bft;
    match cmd {
        ControlCmd::SetBftPause(pause) => queues.while_connected(|| {
            zebra_state::new_network::bft::pause_proposals(pause);
            ControlResult::Done
        }),
        ControlCmd::SetMining(on) => queues.while_connected(|| {
            set_mining(on);
            ControlResult::Done
        }),
        ControlCmd::LoadTestFormat(bytes) => match prepare_test_format(shared.handle.clone(), bytes) {
            Ok(start) => queues.while_connected(|| {
                start();
                ControlResult::Done
            }),
            Err(err) => ControlResult::Failed(err),
        },
        ControlCmd::ExportChainPrefix => {
            let call = shared.handle.call.clone();
            let params = shared.handle.params;
            match call.read_state(zebra_state::ReadRequest::CrosslinkChainPrefix(None)).await {
                Ok(zebra_state::ReadResponse::CrosslinkChainPrefix(Ok(prefix))) => {
                    let bytes = tokio::task::spawn_blocking(move || {
                        prefix_tf(&params, &prefix, zebra_state::BftCutoff::Supported)
                            .write_to_bytes()
                    })
                    .await;
                    match bytes {
                        Ok(bytes) if bytes.len() + 1024 <= MAX_MESSAGE_SIZE => ControlResult::ChainPrefix(bytes),
                        Ok(bytes) => ControlResult::Failed(format!(
                            "the chain prefix is {} bytes, over the {MAX_MESSAGE_SIZE}-byte message limit",
                            bytes.len()
                        )),
                        Err(err) => ControlResult::Failed(format!("serialization failed: {err}")),
                    }
                }
                other => ControlResult::Failed(format!("could not read the chain: {other:?}")),
            }
        }
        ControlCmd::FinalizerPubKey => match &shared.finalizer_key {
            Some(key) => ControlResult::FinalizerPubKey(key.keys.identity()),
            None => ControlResult::Failed("this node has no finalizer key".to_owned()),
        },
        // The identity's current hot key signs: the one its best chain last published, which is
        // the key consensus checks a conversion against at the next block.
        ControlCmd::SignFinalizerRewardConversion { bond_key, amount_zats } => match &shared.finalizer_key {
            Some(key) => {
                let identity = key.keys.identity();
                let published = match shared.handle.call.clone().read_state(zebra_state::ReadRequest::PublishedHotKey(identity)).await {
                    Ok(zebra_state::ReadResponse::PublishedHotKey(published)) => published,
                    other => return ControlResult::Failed(format!("could not read the published hot key: {other:?}")),
                };
                let Some(published) = published else {
                    return ControlResult::Failed(format!("finalizer {identity} has published no hot key, so nothing can authorize a conversion"));
                };
                if key.keys.hot_keys.public_key(published.key_version).as_ref() != Some(&published.hot_key) {
                    return ControlResult::Failed(format!(
                        "this node does not hold hot key version {} that finalizer {identity} last published",
                        published.key_version
                    ));
                }
                let last_conversion = match shared.handle.call.clone().read_state(zebra_state::ReadRequest::LastRewardConversion(identity)).await {
                    Ok(zebra_state::ReadResponse::LastRewardConversion(last_conversion)) => last_conversion,
                    other => return ControlResult::Failed(format!("could not read the finalizer's last conversion: {other:?}")),
                };
                let msg = bft::finalizer_reward_conversion_msg(&key.chain_id, identity, &bft::BondKey(bond_key), amount_zats, last_conversion);
                let hot_keys = key.keys.hot_keys.clone();
                if !queues.connected() {
                    return ControlResult::Failed("peer disconnected".into());
                }
                match tokio::task::spawn_blocking(move || hot_keys.sign(published.key_version, bft::FINALIZER_REWARD_CONVERSION_CONTEXT, &msg)).await {
                    Ok(Ok(signature)) => queues.while_connected(|| ControlResult::FinalizerRewardConversionSignature {
                        finalizer: identity,
                        last_conversion: last_conversion.into(),
                        signature: signature.as_bytes().to_vec(),
                    }),
                    Ok(Err(error)) => ControlResult::Failed(format!("the hot key did not sign: {error:?}")),
                    Err(error) => ControlResult::Failed(format!("signing the conversion stopped: {error}")),
                }
            }
            None => ControlResult::Failed("this node has no finalizer key".to_owned()),
        },
        ControlCmd::PrepareHotKeyCertificate { key_version } => match &shared.finalizer_key {
            // Off the async worker: preparing derives the hot key it certifies.
            Some(key) => match {
                let keys = key.keys.clone();
                tokio::task::spawn_blocking(move || keys.prepare_hot_key_certificate(key_version))
                    .await
                    .unwrap_or_else(|error| Err(format!("preparing the certificate stopped: {error}")))
            } {
                Ok(request) => {
                    let zcash_primitives::bft::cold_sign::ColdSignKind::HotKeyCertificate(unsigned) = &request.kind;
                    // The fingerprint the request's summary shows, for the operator to compare.
                    tracing::info!(
                        name: "finalizer.cold_sign_request",
                        identity = %key.keys.identity(),
                        key_version,
                        hot_key_fingerprint = %hex::encode(zcash_primitives::bft::cold_sign::hot_key_fingerprint(&unsigned.hot_key)),
                        request = %hex::encode(request.digest()),
                        "prepared a hot-key certificate's cold sign request",
                    );
                    let bytes = request.to_bytes();
                    queues.while_connected(|| {
                        shared.cold_requests.remember(request);
                        ControlResult::ColdSignRequest(bytes)
                    })
                }
                Err(error) => ControlResult::Failed(error),
            },
            None => ControlResult::Failed("this node has no finalizer key".to_owned()),
        },
        ControlCmd::SignColdRequestWithNodeKey(bytes) => match &shared.finalizer_key {
            // The node's own cold key (PoC shortcut S5) signs off the async worker, as every node
            // signature is, and only a request the node prepares, for one of its own hot keys.
            Some(key) => {
                let Some(request) = zcash_primitives::bft::cold_sign::ColdSignRequest::from_bytes(&bytes) else {
                    return ControlResult::Failed("the cold sign request does not parse".to_owned());
                };
                let keys = key.keys.clone();
                if !queues.connected() {
                    return ControlResult::Failed("peer disconnected".into());
                }
                match tokio::task::spawn_blocking(move || keys.sign_own_cold_request(&request)).await {
                    Ok(Ok(response)) => queues.while_connected(|| ControlResult::ColdSignResponse(response.to_bytes())),
                    Ok(Err(error)) => ControlResult::Failed(error),
                    Err(error) => ControlResult::Failed(format!("signing the request stopped: {error}")),
                }
            }
            None => ControlResult::Failed("this node has no finalizer key".to_owned()),
        },
        ControlCmd::SubmitColdSigned(bytes) => match &shared.finalizer_key {
            Some(key) => {
                let Some(response) = zcash_primitives::bft::cold_sign::ColdSignResponse::from_bytes(&bytes) else {
                    return ControlResult::Failed("the cold sign response does not parse".to_owned());
                };
                let Some(request) = shared.cold_requests.find(&response.request_digest) else {
                    return ControlResult::Failed(format!(
                        "this node prepared no request {} (or forgot it, on a restart): prepare it again",
                        hex::encode(response.request_digest)
                    ));
                };
                queues.while_connected(|| match key.keys.submit_cold_signed(&request, &response) {
                    Ok(certificate) => {
                        shared.cold_requests.forget(&request);
                        tracing::info!(
                            name: "finalizer.hot_key_certificate",
                            identity = %key.keys.identity(),
                            key_version = certificate.key_version,
                            scheme = ?certificate.hot_key.scheme(),
                            "took a cold-signed hot-key certificate; this node co-signs with that key once the certificate is in its best chain, until its roster names it",
                        );
                        ControlResult::HotKeyCertificate(certificate.to_bytes())
                    }
                    Err(error) => ControlResult::Failed(error),
                })
            }
            None => ControlResult::Failed("this node has no finalizer key".to_owned()),
        },
    }
}

/// Turns the internal miner on or off.
pub fn set_mining(on: bool) {
    // An off/on cycle invalidates older work even if the final value is the same.
    MINING_ENABLED.send_if_modified(|enabled| std::mem::replace(enabled, on) != on);
}

/// The default STP listen address: loopback, or every interface when lightwallet_server is
/// public, on the P2P port + 10002.
pub fn default_listen(public: bool, p2p_port: u16) -> Option<SocketAddr> {
    let ip: IpAddr = if public { Ipv6Addr::UNSPECIFIED.into() } else { Ipv4Addr::LOCALHOST.into() };
    Some(SocketAddr::new(ip, p2p_port.checked_add(10002)?))
}

/// Where the seed and TLS files live: zebrad's state cache directory.
pub fn state_dir(cache_dir: &Path) -> PathBuf {
    cache_dir.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_key_forms() {
        let kp = identity_from_text("client");
        let address = stp_address("127.0.0.1:1234".parse().unwrap(), &kp);
        let text = format!("{address:?}");
        assert_eq!(parse_client_key(&text).unwrap(), kp.public);
        let b64_key = text.rsplit(':').next().unwrap();
        assert_eq!(parse_client_key(b64_key).unwrap(), kp.public);
        assert_eq!(parse_client_key(&hex::encode(&kp.public)).unwrap(), kp.public);
        assert!(parse_client_key("nonsense").is_err());
    }

    #[test]
    fn printed_addresses_for_wildcard_listen() {
        let kp = identity_from_text("node");
        let key = format!("{:?}", stp_address("127.0.0.1:1".parse().unwrap(), &kp));
        let tail = key.split_once("]:1").unwrap().1;
        assert_eq!(printed_addresses("10.0.0.5:18235".parse().unwrap(), None, &kp),
                   vec![format!("Crosslink STP address: [::ffff:10.0.0.5]:18235{tail}")]);
        let local = format!("Crosslink STP address on this host: [::ffff:127.0.0.1]:18235{tail}");
        for (public, shown) in [("203.0.113.7", "::ffff:203.0.113.7"), ("2001:db8::7", "2001:db8::7")] {
            let lines = printed_addresses("[::]:18235".parse().unwrap(), Some(public.parse().unwrap()), &kp);
            assert_eq!(lines, vec![format!("Crosslink STP address: [{shown}]:18235{tail}"), local.clone()]);
            let printed = lines[0].strip_prefix("Crosslink STP address: ").unwrap();
            assert_eq!(STPAddress::parse(printed).unwrap().key, kp.public);
        }
        let lines = printed_addresses("0.0.0.0:18235".parse().unwrap(), Some("0.0.0.0".parse().unwrap()), &kp);
        assert!(lines[0].starts_with(&format!("Crosslink STP address: [<public-ip>]:18235{tail} (replace <public-ip>")),
                "{lines:?}");
        assert_eq!(lines[1], local);
        assert!(STPAddress::parse(lines[1].rsplit(' ').next().unwrap()).is_some());
    }

    fn request(id: u64, msg: ClientMsg) -> ToNode {
        ToNode { id, msg }
    }

    fn subscribe(stream: u64, seq: u64) -> ClientMsg {
        ClientMsg::VizSubscribe { request: crosslink_visualizer_link::RequestToZebra::_0(), stream, seq }
    }

    #[test]
    fn inbox_keeps_only_the_newest_subscription_and_ack() {
        let mut inbox = Inbox::default();
        for seq in 1..=100 {
            inbox.push(request(0, subscribe(5, seq)));
            inbox.push(request(0, ClientMsg::VizAck { stream: 5, seq: seq + 1 }));
        }
        // an older acknowledgement arriving late does not move it back
        inbox.push(request(0, ClientMsg::VizAck { stream: 5, seq: 7 }));
        inbox.push(request(200, ClientMsg::Discover));
        inbox.push(request(201, ClientMsg::Hello { protocol_version: PROTOCOL_VERSION }));
        let order: Vec<u64> = std::iter::from_fn(|| inbox.pop()).map(|r| r.id).collect();
        assert_eq!(order, vec![200, 201], "calls in order; the subscription messages are not calls");
        let viz = std::mem::take(&mut inbox.viz);
        assert!(matches!(viz.subscription, Some(Some((_, 5, 100)))));
        assert_eq!(viz.ack, Some((5, 101)));
        // an unsubscription after the subscription wins; another stream's ack replaces
        inbox.push(request(0, subscribe(6, 0)));
        inbox.push(request(0, ClientMsg::VizUnsubscribe));
        assert!(matches!(inbox.viz.subscription, Some(None)));
        assert_eq!(inbox.viz.ack, Some((6, 0)));
    }

    #[tokio::test]
    async fn disconnect_discards_queued_and_already_popped_controls() {
        let queues = Arc::new(PeerQueues::default());
        let peer = Peer {
            queues: queues.clone(),
            worker: tokio::spawn(std::future::pending()),
            last_heard: Instant::now(),
        };
        queues.push(request(1, ClientMsg::Control(ControlCmd::SetMining(true))));
        queues.push(request(2, ClientMsg::Control(ControlCmd::SetBftPause(true))));
        assert_eq!(queues.pop_call().unwrap().id, 1);
        assert!(matches!(queues.while_connected(|| ControlResult::Done), ControlResult::Done));
        drop(peer);
        assert!(queues.pop_call().is_none());
        let _ = queues.while_connected(|| panic!("disconnected worker applied a control"));
    }

    #[test]
    fn inbox_bounds_calls() {
        let mut inbox = Inbox::default();
        for id in 0..(MAX_QUEUED_CALLS as u64 + 10) {
            inbox.push(request(id, ClientMsg::Discover));
        }
        assert_eq!(inbox.calls.len(), MAX_QUEUED_CALLS);
        assert_eq!(inbox.pop().unwrap().id, 0, "the oldest calls stay; the overflow is dropped");
    }

    #[test]
    fn outbox_drops_the_oldest_replies() {
        let queues = PeerQueues::default();
        for n in 0..(MAX_QUEUED_REPLIES + 5) {
            queues.reply_bytes(vec![n as u8]);
        }
        let outbox = queues.outbox.lock().unwrap();
        assert_eq!(outbox.len(), MAX_QUEUED_REPLIES);
        assert_eq!(outbox.front().unwrap()[0], 5);
    }

    #[tokio::test]
    async fn worker_wakes_for_a_request_pushed_before_it_waits() {
        let queues = Arc::new(PeerQueues::default());
        queues.push(request(7, ClientMsg::Discover));
        assert_eq!(queues.pop_call().unwrap().id, 7);
        // the push left a permit: the wait after the pop returns at once
        tokio::time::timeout(Duration::from_secs(1), queues.wake.notified()).await.unwrap();
        let waiter = tokio::spawn({
            let queues = queues.clone();
            async move {
                queues.wake.notified().await;
                queues.pop_call().unwrap().id
            }
        });
        tokio::task::yield_now().await;
        queues.push(request(8, ClientMsg::Discover));
        assert_eq!(tokio::time::timeout(Duration::from_secs(1), waiter).await.unwrap().unwrap(), 8);
    }

    #[test]
    fn seed_is_stable_and_persisted() {
        assert_eq!(seed_from_text("abc"), seed_from_text(" abc\n"));
        assert_ne!(seed_from_text("abc"), seed_from_text("abd"));
        let dir = std::env::temp_dir().join(format!("stp-seed-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = load_or_create_seed(None, &dir).unwrap();
        assert_eq!(load_or_create_seed(None, &dir).unwrap(), first);
        assert_eq!(load_or_create_seed(Some("configured"), &dir).unwrap(), "configured");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A request with a cold key of `n`'s bytes for a hot key of version `version`: enough for the
    /// table, which only compares requests and their digests.
    fn cold_request(n: u8, version: u64) -> zcash_primitives::bft::cold_sign::ColdSignRequest {
        use zcash_primitives::bft::{hot_key::{UnsignedHotKeyCertificate, NODE_HOT_KEY_SCHEME}, scheme::{ColdPublicKey, SecretKey, BLINCS_PUBLIC_KEY_BYTES}};
        zcash_primitives::bft::cold_sign::ColdSignRequest::hot_key_certificate(UnsignedHotKeyCertificate {
            chain_id: [1; 32],
            key_version: version,
            hot_key: SecretKey::derive(NODE_HOT_KEY_SCHEME, &[2; 32], 0).unwrap().public_key(),
            cold_key: ColdPublicKey::Blincs([n; BLINCS_PUBLIC_KEY_BYTES]),
            intent_commitment: [3; 32],
        })
    }

    /// A response finds its request by digest; preparing again keeps one copy as the newest; past
    /// the bound the oldest goes; an answered request is forgotten.
    #[test]
    fn pending_cold_requests_are_found_by_digest_and_bounded() {
        let pending = PendingColdRequests::default();
        let first = cold_request(0, 0);
        pending.remember(first.clone());
        assert_eq!(pending.find(&first.digest()), Some(first.clone()));
        assert_eq!(pending.find(&cold_request(0, 1).digest()), None);

        for version in 1..MAX_PENDING_COLD_REQUESTS as u64 {
            pending.remember(cold_request(0, version));
        }
        // Prepared again, the first is the newest, so the next one past the bound drops the
        // second instead.
        pending.remember(first.clone());
        assert_eq!(pending.0.lock().unwrap().len(), MAX_PENDING_COLD_REQUESTS);
        pending.remember(cold_request(1, 0));
        assert_eq!(pending.find(&first.digest()), Some(first.clone()));
        assert_eq!(pending.find(&cold_request(0, 1).digest()), None);
        assert_eq!(pending.0.lock().unwrap().len(), MAX_PENDING_COLD_REQUESTS);

        pending.forget(&first);
        assert_eq!(pending.find(&first.digest()), None);
    }
}
