//! The standalone wallet program, minus its window: seed, node connection, JSON-RPC server and
//! the wallet engine, on their own threads. The `crosslink-wallet` binary (src/main.rs) runs this
//! with its GUI on the main thread, or alone with `--headless`.

use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use crosslink_visualizer_link::{ControlCmd, ControlResult, RequestToZebra};

use crate::wallet::config::{self, GrpcEndpoint, SeedSource, WalletConfig};
use crate::wallet::link::{self, LinkStatus, NodeLink};
use crate::wallet::{bft, BondKey, FinalizerSigner, TxId, WalletEnv, WalletRpcState, WalletState};

const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(10);
const CONTROL_TIMEOUT: Duration = Duration::from_secs(20);

/// What the hosting binary gets back: the node link (for its GUI's viz bridge), if configured.
pub struct AppHandle {
    pub link: Option<NodeLink>,
    pub rpc: Arc<WalletRpcState>,
}

fn set_status(wallet_state: &Mutex<WalletState>, status: String) {
    let mut lock = wallet_state.lock().unwrap();
    if lock.node.status != status {
        println!("wallet: {status}");
        lock.node.status = status;
    }
}

/// The STP identity is kept in its own file next to the seed, created on first use, so the
/// node operator's allowlist entry for this wallet stays valid across runs (and the link can
/// start before the user has set up a seed).
pub fn load_or_create_stp_identity(path: &Path) -> Result<[u8; 32], String> {
    if path.exists() {
        return config::read_seed_file(path);
    }
    let fresh = config::new_random_seed();
    config::write_seed_file(path, &fresh)?;
    Ok(fresh)
}

pub fn stp_identity_path(config: &WalletConfig) -> PathBuf {
    config.seed_path().with_file_name("stp_identity.key")
}

/// Starts everything but the window. `gui`: a GUI is running and can ask the user for a seed;
/// headless, a missing seed is created and saved.
pub fn start(config: WalletConfig, wallet_state: Arc<Mutex<WalletState>>, gui: bool) -> Result<AppHandle, String> {
    config.validate()?;
    // Building the Orchard proving key takes the first send a long while (over a minute in a
    // debug build), long enough for a fast chain to pass the transaction's expiry height. Build
    // it now, off the sync path; the builder's process-wide cache then has it.
    std::thread::Builder::new().name("orchard-proving-key".into()).spawn(|| {
        let start = std::time::Instant::now();
        zcash_primitives::transaction::builder::cached_orchard_proving_key(orchard::circuit::OrchardCircuitVersion::PostNu6_3);
        println!("wallet: Orchard proving key ready in {:.1} s", start.elapsed().as_secs_f64());
    }).map_err(|e| format!("cannot start the proving key thread: {e}"))?;
    {
        let mut lock = wallet_state.lock().unwrap();
        lock.node.managed = true;
        lock.node.viz_wanted = config.visualizer.enabled;
        lock.node.link_configured = config.server.stp.is_some();
        lock.node.status = "No node configured".to_string();
    }

    let link = match &config.server.stp {
        Some(text) => {
            let address = config::parse_stp_address(text)?;
            let identity_path = stp_identity_path(&config);
            let identity = link::client_identity(&load_or_create_stp_identity(&identity_path)?);
            let link = NodeLink::start(address, identity);
            println!(
                "wallet: STP client key {} (the node operator allowlists this key for control calls; kept in {})",
                link.client_key(),
                identity_path.display()
            );
            wallet_state.lock().unwrap().node.client_key = link.client_key().to_string();
            set_status(&wallet_state, format!("Connecting to node {}", text.trim()));
            Some(link)
        }
        None => None,
    };

    let rpc = WalletRpcState::new();
    let handle = AppHandle { link: link.clone(), rpc: rpc.clone() };

    if !gui && config.visualizer.enabled {
        if let Some(link) = &link {
            log_viz_feed(link.clone());
        }
    }

    let thread_state = wallet_state.clone();
    std::thread::Builder::new()
        .name("wallet-engine".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime");
            runtime.block_on(run(config, thread_state, gui, link, rpc));
        })
        .map_err(|e| format!("cannot start the wallet thread: {e}"))?;
    Ok(handle)
}

/// On SIGINT or SIGTERM, says goodbye to the node (so a restarted wallet is served at once
/// rather than after the node times the old connection out), then exits as the signal would.
#[cfg(unix)]
async fn disconnect_on_signal(link: NodeLink) {
    use tokio::signal::unix::{signal, SignalKind};
    let (Ok(mut int), Ok(mut term)) = (signal(SignalKind::interrupt()), signal(SignalKind::terminate())) else {
        return;
    };
    let code = tokio::select! {
        _ = int.recv() => 130,
        _ = term.recv() => 143,
    };
    let _ = tokio::task::spawn_blocking(move || link.disconnect()).await;
    std::process::exit(code);
}

async fn run(config: WalletConfig, wallet_state: Arc<Mutex<WalletState>>, gui: bool, link: Option<NodeLink>, rpc: Arc<WalletRpcState>) {
    if let Some(link) = &link {
        tokio::spawn(follow_node_controls(link.clone(), wallet_state.clone()));
        #[cfg(unix)]
        tokio::spawn(disconnect_on_signal(link.clone()));
    }

    if let Some(listen) = config.rpc.listen.or_else(|| (!gui).then(|| config::DEFAULT_RPC_LISTEN.parse().unwrap())) {
        let ctx = crate::wallet::rpc::RpcContext { rpc: rpc.clone(), wallet_state: wallet_state.clone(), faucet: config.rpc.faucet };
        match crate::wallet::rpc::serve(listen, ctx).await {
            Ok(bound) => println!(
                "wallet: JSON-RPC on http://{bound}{}",
                if config.rpc.faucet { " (with requestfaucetdonation)" } else { "" }
            ),
            Err(e) => eprintln!("wallet: {e}"),
        }
    }

    let seed = match obtain_seed(&config, &wallet_state, gui).await {
        Ok(seed) => seed,
        Err(e) => {
            eprintln!("wallet: {e}");
            set_status(&wallet_state, format!("Wallet stopped: {e}"));
            return;
        }
    };

    let grpc = match grpc_endpoint(&config, link.as_ref(), &wallet_state).await {
        Some(endpoint) => endpoint,
        None => {
            // No node: the wallet stays up (the GUI usable, the RPC answering warm-up errors).
            std::future::pending::<()>().await;
            unreachable!()
        }
    };
    let grpc = match grpc.tonic_endpoint() {
        Ok(e) => e,
        Err(e) => {
            set_status(&wallet_state, format!("Bad node gRPC settings: {e}"));
            std::future::pending::<()>().await;
            unreachable!()
        }
    };

    let finalizer: Option<Arc<dyn FinalizerSigner>> = link.clone().map(|link| Arc::new(NodeFinalizer::new(link)) as _);
    crate::wallet::wallet_main_env(wallet_state, WalletEnv { seed, grpc, finalizer, rpc, faucet: config.rpc.faucet }).await;
}

async fn obtain_seed(config: &WalletConfig, wallet_state: &Arc<Mutex<WalletState>>, gui: bool) -> Result<[u8; 32], String> {
    let seed_path = config.seed_path();
    // Migration is for the default setup only: an explicit seed_file that does not exist yet is
    // a new wallet, not the node's (a test or a second wallet must not pick up the user's keys).
    let node_seed = if config.seed_file.is_none() { config::node_default_seed_path() } else { None };
    let (seed, source) = config::load_or_migrate_seed(&seed_path, node_seed.as_deref())?;
    match source {
        SeedSource::WalletFile(p) => println!("wallet: seed from {}", p.display()),
        SeedSource::MigratedFromNode { from, to } => println!(
            "wallet: this wallet had no seed; copied the node's seed {} to {} (one time). The wallet uses its own copy from now on; the node keeps its file for its own keys.",
            from.display(),
            to.display()
        ),
        SeedSource::Missing => {}
    }
    if let Some(seed) = seed {
        return Ok(seed);
    }
    if !gui {
        let seed = config::new_random_seed();
        config::write_seed_file(&seed_path, &seed)?;
        println!("wallet: created a new wallet seed in {} -- back this file up", seed_path.display());
        return Ok(seed);
    }
    // The GUI's seed setup flow: create, or restore from a phrase.
    let mut error = String::new();
    loop {
        let mut rx = wallet_state.lock().unwrap().request_seed(error.clone());
        let Some(seed) = rx.recv().await else {
            return Err("seed setup was closed".into());
        };
        match config::write_seed_file(&seed_path, &seed) {
            Ok(()) => {
                // Closes the GUI's setup screen; nothing else leaves `Saving`.
                wallet_state.lock().unwrap().seed_setup = crate::wallet::SeedSetup::Inactive;
                println!("wallet: saved the new wallet seed to {}", seed_path.display());
                return Ok(seed);
            }
            Err(e) => error = e,
        }
    }
}

async fn grpc_endpoint(config: &WalletConfig, link: Option<&NodeLink>, wallet_state: &Arc<Mutex<WalletState>>) -> Option<GrpcEndpoint> {
    if let Some(grpc) = &config.server.grpc {
        return match GrpcEndpoint::from_config(grpc, config.server.ca_cert.as_deref(), config.server.tls_server_name.as_deref()) {
            Ok(e) => {
                set_status(wallet_state, format!("Syncing from {}", e.target.uri()));
                Some(e)
            }
            Err(e) => {
                set_status(wallet_state, format!("Bad server.grpc: {e}"));
                None
            }
        };
    }
    let Some(link) = link else {
        set_status(wallet_state, "No node configured".to_string());
        return None;
    };
    loop {
        let l = link.clone();
        match tokio::task::spawn_blocking(move || l.discover(DISCOVERY_TIMEOUT)).await.expect("discovery task") {
            Ok(d) => {
                match GrpcEndpoint::from_discovery(link.address(), &d) {
                    Ok(e) => {
                        println!(
                            "wallet: node {} on {} offers gRPC at {} ({})",
                            d.node_version,
                            d.network,
                            e.target.uri(),
                            if e.trust.is_some() { "TLS, certificate pinned from discovery" } else { "plain text, loopback" }
                        );
                        set_status(wallet_state, format!("Connected; syncing from {}", e.target.uri()));
                        return Some(e);
                    }
                    Err(e) => {
                        set_status(wallet_state, format!("Cannot use the node's gRPC: {e}"));
                        return None;
                    }
                }
            }
            Err(e) => {
                set_status(wallet_state, format!("Waiting for node: {e}"));
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
}

/// Keeps the GUI's view of the link current and carries out its toggles.
async fn follow_node_controls(link: NodeLink, wallet_state: Arc<Mutex<WalletState>>) {
    let mut next_finalizer_ask = std::time::Instant::now();
    loop {
        let connected = link.status() == LinkStatus::Connected;
        if connected && std::time::Instant::now() >= next_finalizer_ask && wallet_state.lock().unwrap().node.finalizer.is_none() {
            // For the GUI's "your finalizer" rows; also tells the user early if not allowlisted.
            next_finalizer_ask = std::time::Instant::now() + Duration::from_secs(60);
            let l = link.clone();
            let result = tokio::task::spawn_blocking(move || l.control(ControlCmd::FinalizerPubKey, CONTROL_TIMEOUT)).await.expect("control task");
            let mut lock = wallet_state.lock().unwrap();
            match result {
                Ok(ControlResult::FinalizerPubKey(key)) => lock.node.finalizer = Some(key),
                Ok(_) => {}
                Err(e) => {
                    if lock.node.control_error != e {
                        println!("wallet: node control: {e}");
                    }
                    lock.node.control_error = e;
                }
            }
        }
        let (viz_wanted, mining_request) = {
            let mut lock = wallet_state.lock().unwrap();
            lock.node.link_connected = connected;
            lock.node.viz_live = connected && lock.node.viz_wanted;
            (lock.node.viz_wanted, lock.node.mining_request.take())
        };
        if link.viz_enabled() != viz_wanted {
            link.set_viz_enabled(viz_wanted);
            println!("wallet: visualizer feed {}", if viz_wanted { "on" } else { "off" });
        }
        if let Some(on) = mining_request {
            let l = link.clone();
            let result = tokio::task::spawn_blocking(move || l.control(ControlCmd::SetMining(on), CONTROL_TIMEOUT)).await.expect("control task");
            let mut lock = wallet_state.lock().unwrap();
            match result {
                Ok(_) => {
                    lock.node.mining = on;
                    lock.node.control_error.clear();
                }
                Err(e) => {
                    println!("wallet: set mining {on}: {e}");
                    lock.node.control_error = e;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Headless with the visualizer on: there is no screen, so the feed is summarized in the log.
fn log_viz_feed(link: NodeLink) {
    let (tx, rx) = mpsc::sync_channel(16);
    link.set_viz_sink(tx);
    std::thread::Builder::new()
        .name("wallet-viz-log".into())
        .spawn(move || {
            let mut last_print = std::time::Instant::now() - Duration::from_secs(60);
            loop {
                link.send_viz(RequestToZebra::_0());
                if let Ok(resp) = rx.recv_timeout(Duration::from_secs(1)) {
                    if last_print.elapsed() >= Duration::from_secs(5) {
                        last_print = std::time::Instant::now();
                        println!(
                            "wallet: viz feed: PoW tip {} finalized {} PoS tip {} | {} BFT peers, {} PoW peers | ironwood pool {} zats, {} roster members",
                            resp.bc_tip_height,
                            resp.bc_finalized_tip_height,
                            resp.bft_tip_height,
                            resp.peer_strings.len(),
                            resp.pow_peer_count,
                            resp.ironwood_pool_balance,
                            resp.bc_tip_roster.len()
                        );
                    }
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        })
        .expect("viz log thread");
}

/// The node's finalizer, asked over the link: its key once, a signature per conversion.
struct NodeFinalizer {
    link: NodeLink,
    key: Mutex<Option<bft::PubKeyID>>,
}

impl NodeFinalizer {
    fn new(link: NodeLink) -> Self { NodeFinalizer { link, key: Mutex::new(None) } }
}

impl FinalizerSigner for NodeFinalizer {
    fn finalizer(&self) -> Result<bft::PubKeyID, String> {
        if let Some(key) = *self.key.lock().unwrap() {
            return Ok(key);
        }
        match self.link.control(ControlCmd::FinalizerPubKey, CONTROL_TIMEOUT)? {
            ControlResult::FinalizerPubKey(key) => {
                *self.key.lock().unwrap() = Some(key);
                Ok(key)
            }
            _ => Err("the node answered FinalizerPubKey with something else".into()),
        }
    }

    fn sign_reward_conversion(&self, bond_key: &BondKey, amount_zats: u64) -> Result<(TxId, bft::scheme::TaggedSignature), String> {
        let expected = self.finalizer()?;
        match self.link.control(ControlCmd::SignFinalizerRewardConversion { bond_key: bond_key.0, amount_zats }, CONTROL_TIMEOUT)? {
            ControlResult::FinalizerRewardConversionSignature { finalizer, last_conversion, signature } => {
                if finalizer != expected {
                    return Err("the node signed as a different finalizer than it reported".into());
                }
                bft::scheme::TaggedSignature::from_bytes(&signature)
                    .map(|signature| (TxId::from_bytes(last_conversion), signature))
                    .ok_or_else(|| "the node's conversion signature is no tagged signature".to_string())
            }
            _ => Err("the node answered SignFinalizerRewardConversion with something else".into()),
        }
    }

    /// The node prepares the request, its own cold key signs it (PoC shortcut S5), and the node
    /// completes it: the three steps any custody of the cold key goes through.
    fn sign_hot_key_certificate(&self, key_version: u64) -> Result<bft::hot_key::HotKeyCertificate, String> {
        let request = match self.link.control(ControlCmd::PrepareHotKeyCertificate { key_version }, CONTROL_TIMEOUT)? {
            ControlResult::ColdSignRequest(bytes) => bft::cold_sign::ColdSignRequest::from_bytes(&bytes)
                .ok_or_else(|| "the node's cold sign request does not parse".to_string())?,
            _ => return Err("the node answered PrepareHotKeyCertificate with something else".into()),
        };
        request.check().map_err(|error| format!("the node's cold sign request is refused: {error}"))?;
        let response = match self.link.control(ControlCmd::SignColdRequestWithNodeKey(request.to_bytes()), CONTROL_TIMEOUT)? {
            ControlResult::ColdSignResponse(bytes) => bytes,
            _ => return Err("the node answered SignColdRequestWithNodeKey with something else".into()),
        };
        match self.link.control(ControlCmd::SubmitColdSigned(response), CONTROL_TIMEOUT)? {
            ControlResult::HotKeyCertificate(bytes) => bft::hot_key::HotKeyCertificate::from_bytes(&bytes)
                .ok_or_else(|| "the node's hot-key certificate does not parse".to_string()),
            _ => Err("the node answered SubmitColdSigned with something else".into()),
        }
    }
}
