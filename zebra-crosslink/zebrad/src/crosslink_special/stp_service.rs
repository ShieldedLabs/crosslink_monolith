//! The node's STP endpoint: discovery of its lightwalletd gRPC server, the visualizer feed
//! and authorized control calls, in the `crosslink_visualizer_link` protocol.
//!
//! Chain data for wallets stays on lightwalletd gRPC; this endpoint only tells a wallet where
//! and how to reach that (port, TLS certificate to pin) and carries what gRPC has no call for.
//!
//! - Identity: the node's STP keypair comes from seed text (`stp.seed`, else a
//!   random seed persisted in the state directory, see [load_or_create_seed]), hashed to the
//!   32-byte STP seed by [seed_from_text]. The resulting STP address is printed at startup.
//! - Viewing (`Hello`, `Discover`, `Viz`) is open to any STP peer. `Control` is only for
//!   peers whose static public key is in `stp.control_keys`; the key is the one
//!   the Noise IK handshake proved (`Event::Connected { address.key }`, set from the
//!   initiator's static key, shielded_transport_pigeon-6.0.0 src/stp.rs:8527, 8687, 4949).
//! - STP messages are unordered and best-effort: a client resends a request that got no
//!   answer, with the same id. Requests of one peer are handled in arrival order by that
//!   peer's task, and control answers are cached by id, so a resent control call is answered
//!   from the cache and never runs twice.

use super::*;

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
use tokio::sync::mpsc;
use tracing::{error, info, warn};


/// The blake3 `derive_key` context that turns the seed text into the 32-byte STP seed.
pub const SEED_HASH_CONTEXT: &str = "crosslink zebrad STP identity seed v1";

/// The file in the state directory holding the generated seed text when the config has none.
pub const SEED_FILE_NAME: &str = "crosslink_stp_seed.txt";

/// Answered control calls remembered per peer, for resends.
const CONTROL_CACHE_LEN: usize = 64;

/// Replies waiting for room in STP's send queue, per service; the oldest go first when full.
const MAX_PENDING_SENDS: usize = 1024;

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
    pub seed: Option<zebra_state::RedactedString>,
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
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut bytes);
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
pub type FinalizerKey = ed25519_zebra::SigningKey;

/// What the STP service needs from zebrad.
pub struct StpSetup {
    pub keypair: IdentityKeyPair,
    pub listen: SocketAddr,
    /// Client static public keys allowed to make control calls.
    pub control_keys: Vec<Vec<u8>>,
    /// Sent to every `Discover`.
    pub discovery: Discovery,
    /// The node's finalizer (tenderlink signing) key; it never leaves the node.
    pub finalizer_key: Option<ed25519_zebra::SigningKey>,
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
    });
    let service_thread = {
        let stop = stop.clone();
        std::thread::Builder::new().name("stp-service".into()).spawn(move || {
            let (out_tx, mut out_rx) = mpsc::unbounded_channel::<(ConnectionKey, Vec<u8>)>();
            let mut peers: HashMap<ConnectionKey, mpsc::UnboundedSender<Vec<u8>>> = HashMap::new();
            let mut pending: VecDeque<(ConnectionKey, Vec<u8>)> = VecDeque::new();
            while !stop.load(Ordering::Acquire) && !zebra_chain::shutdown::is_shutting_down() {
                let mut busy = false;
                for _ in 0..256 {
                    let Some(event) = endpoint.try_recv() else { break };
                    busy = true;
                    match event {
                        Event::Connected { peer, address, .. } => {
                            info!("STP client connected: {address:?}");
                            peers.insert(peer, spawn_peer(&rt, shared.clone(), peer, address.key, out_tx.clone()));
                        }
                        Event::Disconnected { peer, .. } => {
                            peers.remove(&peer);
                        }
                        Event::Message { peer, data } => match peers.get(&peer) {
                            Some(tx) => {
                                let _ = tx.send(data);
                            }
                            None => warn!("STP message from an unknown connection, dropped"),
                        },
                        Event::ConnectFailed { .. } => {}
                    }
                }
                while let Ok(item) = out_rx.try_recv() {
                    busy = true;
                    if pending.len() >= MAX_PENDING_SENDS {
                        pending.pop_front();
                    }
                    pending.push_back(item);
                }
                while let Some((peer, bytes)) = pending.front_mut() {
                    if !peers.contains_key(peer) {
                        pending.pop_front();
                        continue;
                    }
                    if endpoint.try_send(*peer, 0, Dscp::BestEffort, bytes) {
                        pending.pop_front();
                        busy = true;
                    } else {
                        break;
                    }
                }
                if !busy {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            endpoint.close();
        })?
    };

    Ok(StpService { address, stop, threads: vec![service_thread, pump_thread] })
}

struct Shared {
    handle: NodeHandle,
    control_keys: Vec<Vec<u8>>,
    discovery: Discovery,
    finalizer_key: Option<ed25519_zebra::SigningKey>,
}

fn spawn_peer(
    rt: &tokio::runtime::Handle,
    shared: Arc<Shared>,
    peer: ConnectionKey,
    key: Vec<u8>,
    out: mpsc::UnboundedSender<(ConnectionKey, Vec<u8>)>,
) -> mpsc::UnboundedSender<Vec<u8>> {
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let authorized = shared.control_keys.iter().any(|allowed| *allowed == key);
    rt.spawn(async move {
        let mut viz = VizResponder::new(shared.handle.clone(), shared.handle.params);
        let mut answered: VecDeque<(u64, Vec<u8>)> = VecDeque::new();
        while let Some(data) = rx.recv().await {
            let request: ToNode = match crosslink_visualizer_link::decode(&data) {
                Ok(request) => request,
                Err(err) => {
                    send(&out, peer, 0, NodeMsg::Error(format!("undecodable request: {err:?}")));
                    continue;
                }
            };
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
                ClientMsg::Viz(request) => match viz.respond(&request).await {
                    Some(response) => NodeMsg::Viz(response),
                    None => NodeMsg::Error("no visualizer data yet; ask again".to_owned()),
                },
                ClientMsg::Control(cmd) => {
                    if let Some((_, bytes)) = answered.iter().find(|(done, _)| *done == id) {
                        let _ = out.send((peer, bytes.clone()));
                        continue;
                    }
                    let result = if authorized {
                        control(&shared, cmd).await
                    } else {
                        ControlResult::Unauthorized
                    };
                    if let Some(bytes) = encode(id, NodeMsg::ControlResult(result)) {
                        if answered.len() >= CONTROL_CACHE_LEN {
                            answered.pop_front();
                        }
                        answered.push_back((id, bytes.clone()));
                        let _ = out.send((peer, bytes));
                    }
                    continue;
                }
            };
            send(&out, peer, id, msg);
        }
    });
    tx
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

fn send(out: &mpsc::UnboundedSender<(ConnectionKey, Vec<u8>)>, peer: ConnectionKey, id: u64, msg: NodeMsg) {
    if let Some(bytes) = encode(id, msg) {
        let _ = out.send((peer, bytes));
    }
}

/// Whether the internal miner mines. Set from `mining.internal_miner` at startup and by
/// [ControlCmd::SetMining].
pub static MINING_ENABLED: AtomicBool = AtomicBool::new(false);

async fn control(shared: &Shared, cmd: ControlCmd) -> ControlResult {
    use zcash_primitives::bft;
    match cmd {
        ControlCmd::SetBftPause(pause) => {
            zebra_state::new_network::bft::BFT_PAUSE.store(pause, Ordering::Relaxed);
            ControlResult::Done
        }
        ControlCmd::SetMining(on) => {
            set_mining(on);
            ControlResult::Done
        }
        ControlCmd::LoadTestFormat(bytes) => {
            match load_test_format(shared.handle.clone(), bytes) {
                Ok(()) => ControlResult::Done,
                Err(err) => ControlResult::Failed(err),
            }
        }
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
            Some(key) => ControlResult::FinalizerPubKey(finalizer_pub_key(key)),
            None => ControlResult::Failed("this node has no finalizer key".to_owned()),
        },
        ControlCmd::SignFinalizerRewardConversion { bond_key, amount_zats } => match &shared.finalizer_key {
            Some(key) => {
                let signature = bft::sign_finalizer_reward_conversion(key, &bft::BondKey(bond_key), amount_zats);
                ControlResult::FinalizerRewardConversionSignature {
                    finalizer: finalizer_pub_key(key),
                    signature: signature.0,
                }
            }
            None => ControlResult::Failed("this node has no finalizer key".to_owned()),
        },
    }
}

/// The finalizer's public key id, as the wallet and the BFT roster name it.
pub fn finalizer_pub_key(key: &ed25519_zebra::SigningKey) -> zcash_primitives::bft::PubKeyID {
    zcash_primitives::bft::PubKeyID(<[u8; 32]>::from(ed25519_zebra::VerificationKeyBytes::from(
        ed25519_zebra::VerificationKey::from(key),
    )))
}

/// Turns the internal miner on or off.
pub fn set_mining(on: bool) {
    MINING_ENABLED.store(on, Ordering::Relaxed);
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
}
