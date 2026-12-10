//! `start` subcommand - entry point for starting a zebra node
//!
//! ## Application Structure
//!
//! A zebra node consists of the following major services and tasks:
//!
//! Peers:
//!  * Peer Connection Pool Service
//!    * primary external interface for outbound requests from this node to remote peers
//!    * accepts requests from services and tasks in this node, and sends them to remote peers
//!  * Peer Discovery Service
//!    * maintains a list of peer addresses, and connection priority metadata
//!    * discovers new peer addresses from existing peer connections
//!    * initiates new outbound peer connections in response to demand from tasks within this node
//!  * Peer Cache Service
//!    * Reads previous peer cache on startup, and adds it to the configured DNS seed peers
//!    * Periodically updates the peer cache on disk from the latest address book state
//!
//! Blocks & Mempool Transactions:
//!  * Consensus Service
//!    * handles all validation logic for the node
//!    * verifies blocks using zebra-chain, then stores verified blocks in zebra-state
//!    * verifies mempool and block transactions using zebra-chain and zebra-script,
//!      and returns verified mempool transactions for mempool storage
//!  * Inbound Service
//!    * primary external interface for inbound peer requests to this node
//!    * handles requests from peers for network data, chain data, and mempool transactions
//!    * spawns download and verify tasks for each gossiped block
//!    * sends gossiped transactions to the mempool service
//!
//! Blocks:
//!  * Sync Task
//!    * runs in the background and continuously queries the network for
//!      new blocks to be verified and added to the local state
//!    * spawns download and verify tasks for each crawled block
//!  * State Service
//!    * contextually verifies blocks
//!    * handles in-memory storage of multiple non-finalized chains
//!    * handles permanent storage of the best finalized chain
//!  * Old State Version Cleanup Task
//!    * deletes outdated state versions
//!  * Block Gossip Task
//!    * runs in the background and continuously queries the state for
//!      newly committed blocks to be gossiped to peers
//!  * Block Notify Task
//!    * if the user has configured a `notify.block_notify_command`, runs that command
//!      whenever the best chain tip changes (Zebra's equivalent of zcashd's `-blocknotify`)
//!  * Progress Task
//!    * logs progress towards the chain tip
//!
//! Block Mining:
//!  * Internal Miner Task
//!    * if the user has configured Zebra to mine blocks, spawns tasks to generate new blocks,
//!      and submits them for verification. This automatically shares these new blocks with peers.
//!
//! Mempool Transactions:
//!  * Mempool Service
//!    * activates when the syncer is near the chain tip
//!    * spawns download and verify tasks for each crawled or gossiped transaction
//!    * handles in-memory storage of unmined transactions
//!  * Queue Checker Task
//!    * runs in the background, polling the mempool to store newly verified transactions
//!  * Transaction Gossip Task
//!    * runs in the background and gossips newly added mempool transactions
//!      to peers
//!
//! Remote Procedure Calls:
//!  * JSON-RPC Service
//!    * answers RPC client requests using the State Service and Mempool Service
//!    * submits client transactions to the node's mempool
//!
//! Zebra also has diagnostic support:
//! * [metrics](https://github.com/ZcashFoundation/zebra/blob/main/book/src/user/metrics.md)
//! * [tracing](https://github.com/ZcashFoundation/zebra/blob/main/book/src/user/tracing.md)
//! * [progress-bar](https://docs.rs/howudoin/0.1.1/howudoin)
//!
//! Some of the diagnostic features are optional, and need to be enabled at compile-time.

use std::sync::Arc;

use abscissa_core::{config, Command, FrameworkError};
use color_eyre::eyre::{eyre, Report};
use futures::FutureExt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use tokio::{pin, select, sync::{oneshot, watch}};
use tower::{builder::ServiceBuilder, util::BoxService, ServiceExt};
use tracing_futures::Instrument;

use zebra_chain::block::genesis::regtest_genesis_block;
use zebra_chain::parameters::is_crosslink_testnet;
use zebra_consensus::router::BackgroundTaskHandles;
use zebra_rpc::{methods::RpcImpl, server::RpcServer, SubmitBlockChannel};

use crate::{
    application::{build_version, user_agent, LAST_WARN_ERROR_LOG_SENDER},
    components::{
        health,
        inbound::{self, InboundSetupData, MAX_INBOUND_RESPONSE_TIME},
        mempool::{self, Mempool},
        notify::{self, BlockNotifyError},
        sync::{self, show_block_chain_progress, VERIFICATION_PIPELINE_SCALING_MULTIPLIER},
        tokio::{RuntimeRun, TokioComponent},
        zcashd_compat, ChainSync, Inbound,
    },
    config::ZebradConfig,
    prelude::*,
};

#[cfg(feature = "internal-miner")]
use crate::components;

use tower::Service;

/// Start the application (default command)
#[derive(Command, Debug, Default, clap::Parser)]
pub struct StartCmd {
    /// Filter strings which override the config file and defaults
    #[clap(help = "tracing filters which override the zebrad.toml config")]
    filters: Vec<String>,

    /// Maximum inbound STP sessions (default: 64).
    #[clap(long)]
    max_stp_inbound_connections: Option<usize>,

    /// Maximum outbound STP sessions, including pending dials (default: 32).
    #[clap(long)]
    max_stp_outbound_connections: Option<usize>,

    /// Aggregate upload pacing for STP DATA packets, in packets per second (default: 10000).
    #[clap(long)]
    stp_upload_pps: Option<u64>,

    /// Aggregate STP DATA download target in packets per second, signalled to senders (default: 10000).
    #[clap(long)]
    stp_download_pps: Option<u64>,

    /// Enable zcashd-compat mode.
    #[clap(long)]
    zcashd_compat: bool,

    /// Continue startup even when zcashd-compat preflight detects minimum hardware shortfalls.
    #[clap(long = "unsafe-low-specs")]
    unsafe_low_specs: bool,
}

/// Warns if Linux TCP slow-start-after-idle is enabled, which significantly
/// reduces single-peer throughput for block propagation.
///
/// See `book/src/user/troubleshooting.md`.
/// Nothing calls this yet; kept so the check can be wired into startup without rewriting it.
#[cfg(target_os = "linux")]
#[allow(dead_code)]
fn check_tcp_slow_start_after_idle() {
    const PATH: &str = "/proc/sys/net/ipv4/tcp_slow_start_after_idle";

    let raw = match std::fs::read_to_string(PATH) {
        Ok(raw) => raw,
        Err(error) => {
            debug!(
                ?error,
                path = PATH,
                "could not read TCP sysctl, skipping check"
            );
            return;
        }
    };

    if raw.trim() == "0" {
        return;
    }

    warn!(
        setting = "net.ipv4.tcp_slow_start_after_idle",
        "TCP slow-start-after-idle is enabled, which resets TCP's congestion window \
         between block requests and significantly reduces single-peer throughput for \
         block propagation. \
         Hint: set `net.ipv4.tcp_slow_start_after_idle=0` via sysctl. \
         See https://zebra.zfnd.org/user/troubleshooting.html#linux-tcp-tuning-for-block-propagation"
    );
}



impl StartCmd {
    /// Extra time Zebra waits for the zcashd-compat supervisor task beyond the
    /// child's `shutdown_grace_period`. The supervisor's `terminate_child` waits
    /// the full grace period before its SIGKILL last resort, so the outer wait
    /// must be strictly longer or aborting the task races the graceful path.
    const ZCASHD_COMPAT_SHUTDOWN_TIMEOUT_MARGIN: std::time::Duration =
        std::time::Duration::from_secs(30);

    /// Returns the Zebra P2P address supervised zcashd should `-connect` to.
    ///
    /// Uses `zcashd_compat.p2p_connect_addr` when set, otherwise Zebra's bound
    /// P2P listener, substituting loopback for unspecified addresses so
    /// zcashd gets a dialable target on the same host.
    fn zcashd_compat_p2p_connect_addr(
        config: &ZebradConfig,
        local_listener: SocketAddr,
    ) -> SocketAddr {
        if let Some(addr) = config.zcashd_compat.p2p_connect_addr {
            return addr;
        }

        if local_listener.ip().is_unspecified() {
            // Substitute the loopback address of the same IP family: an
            // IPv6-only listener is not reachable via 127.0.0.1.
            match local_listener.ip() {
                IpAddr::V4(_) => SocketAddr::from(([127, 0, 0, 1], local_listener.port())),
                IpAddr::V6(_) => {
                    SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), local_listener.port())
                }
            }
        } else {
            local_listener
        }
    }

    /// Where lightwallet_server listens, from the `[crosslink]` options. Unset ports default to
    /// the P2P listen port + 10001 (gRPC) and + 10000 (readiness).
    ///
    /// Fails where a default doesn't fit in a port number, where the gRPC port is 0 (the
    /// node's own wallet could not find it), where both ports are the same, or where other hosts
    /// can reach a server that isn't public: serving them is something an operator opts in to.
    /// Starts the node's STP endpoint (see `zebra_crosslink::stp_service`) and prints its
    /// address, which wallets connect to.
    fn start_stp_service(
        config: &ZebradConfig,
        tfl_handle: zebra_crosslink::service::TFLServiceHandle,
        finalizer_key: Option<zebra_crosslink::stp_service::FinalizerKey>,
        grpc_port: u16,
    ) -> Result<zebra_crosslink::stp_service::StpService, String> {
        use zebra_crosslink::stp_service;
        let crosslink = &config.crosslink;
        let listen = match crosslink.stp_listen_addr {
            Some(listen) => listen,
            None => stp_service::default_listen(crosslink.public_lightwallet_server, config.network.listen_addr.port())
                .ok_or_else(|| format!("network.listen_addr port {} is too high for the STP endpoint's \
                                        default port; set crosslink.stp_listen_addr", config.network.listen_addr.port()))?,
        };
        let seed = stp_service::load_or_create_seed(
            crosslink.stp_seed.as_ref().map(|seed| seed.as_str()),
            &config.state.cache_dir,
        ).map_err(|err| format!("STP identity seed in {}: {err}", config.state.cache_dir.display()))?;
        let control_keys = crosslink.stp_control_keys.iter()
            .map(|key| stp_service::parse_client_key(key).map_err(|err| format!("crosslink.stp_control_keys: {err}")))
            .collect::<Result<Vec<_>, _>>()?;
        let discovery = zebra_crosslink::crosslink_link::Discovery {
            grpc_port,
            tls_cert_der: None,
            tls_server_name: zebra_crosslink::crosslink_link::DEFAULT_TLS_SERVER_NAME.to_owned(),
            network: config.network.network.to_string(),
            node_version: env!("CARGO_PKG_VERSION").to_owned(),
        };
        let service = stp_service::spawn(tfl_handle, stp_service::StpSetup {
            keypair: stp_service::identity_from_text(&seed),
            listen,
            control_keys,
            discovery,
            finalizer_key,
        }).map_err(|err| format!("STP endpoint on {listen}: {err}"))?;
        info!("Crosslink STP address: {:?}", service.address);
        println!("Crosslink STP address: {:?}", service.address);
        Ok(service)
    }

    fn lightwallet_server_listen(config: &ZebradConfig) -> Result<crate::lightwalletd::Listen, String> {
        let crosslink = &config.crosslink;
        let p2p_port = config.network.listen_addr.port();
        let past_p2p = |offset: u16, option: &str| {
            p2p_port.checked_add(offset).ok_or_else(|| {
                format!(
                    "network.listen_addr port {p2p_port} is too high for lightwallet_server's \
                     default port, the P2P port + {offset}: set crosslink.{option}"
                )
            })
        };
        let grpc = match crosslink.lightwallet_server_listen_addr {
            Some(addr) => addr,
            None => {
                let ip = if crosslink.public_lightwallet_server { Ipv6Addr::UNSPECIFIED } else { Ipv6Addr::LOCALHOST };
                SocketAddr::from((ip, past_p2p(10001, "lightwallet_server_listen_addr")?))
            }
        };
        let ready_port = match crosslink.lightwallet_server_ready_port {
            Some(port) => port,
            None => past_p2p(10000, "lightwallet_server_ready_port")?,
        };
        if grpc.port() == 0 {
            return Err("crosslink.lightwallet_server_listen_addr needs a port other than 0".to_owned());
        }
        if ready_port == grpc.port() {
            return Err(format!(
                "lightwallet_server's gRPC and readiness ports are both {ready_port}: set \
                 crosslink.lightwallet_server_listen_addr or crosslink.lightwallet_server_ready_port"
            ));
        }
        if !grpc.ip().is_loopback() && !crosslink.public_lightwallet_server {
            return Err(format!(
                "lightwallet_server listens on {grpc}, which other hosts can reach: set \
                 crosslink.public_lightwallet_server = true to serve them"
            ));
        }
        Ok(crate::lightwalletd::Listen { grpc, ready_port })
    }

    /// Returns the default inbound peer IPs that always receive block gossip in
    /// zcashd-compat mode.
    fn zcashd_compat_default_block_gossip_peer_ips() -> Vec<IpAddr> {
        vec![
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(Ipv6Addr::LOCALHOST),
        ]
    }

    /// Returns the supervisor shutdown timeout when zcashd-compat `zcashd` supervision is active.
    ///
    /// This is the configured `shutdown_grace_period` plus a fixed margin, so the
    /// supervisor task always gets to finish its own SIGTERM → grace → SIGKILL
    /// sequence before Zebra gives up on the task.
    fn zcashd_compat_supervisor_shutdown_timeout(
        config: &ZebradConfig,
    ) -> Option<std::time::Duration> {
        (config.zcashd_compat.enabled && config.zcashd_compat.manage_zcashd).then_some(
            config
                .zcashd_compat
                .shutdown_grace_period
                .saturating_add(Self::ZCASHD_COMPAT_SHUTDOWN_TIMEOUT_MARGIN),
        )
    }

    /// Returns `false` so Zebra keeps running if zcashd-compat supervision exits unexpectedly.
    fn zcashd_compat_supervisor_should_exit(
        zcashd_compat_result: Result<Result<(), Report>, tokio::task::JoinError>,
    ) -> bool {
        zcashd_compat::set_supervision_unexpectedly_disabled_metrics();

        match zcashd_compat_result {
            Ok(Ok(())) => {
                warn!(
                    "zcashd-compat supervisor task exited unexpectedly in supervision mode; \
                     continuing without zcashd supervision"
                );
            }
            Ok(Err(err)) => {
                warn!(
                    ?err,
                    "zcashd-compat supervisor task failed in supervision mode; \
                     continuing without zcashd supervision"
                );
            }
            Err(join_err) => {
                warn!(
                    ?join_err,
                    "zcashd-compat supervisor task panicked in supervision mode; \
                     continuing without zcashd supervision"
                );
            }
        }

        false
    }

    async fn ask_gui_for_seed(config: &ZebradConfig, gui: &Arc<std::sync::Mutex<wallet::WalletState>>) -> Result<(), Report> {
        let mut error = String::new();
        loop {
            let mut rx = gui.lock().unwrap().request_seed(std::mem::take(&mut error));
            let entropy = rx.recv().await.ok_or_else(|| eyre!("Wallet setup cancelled"))?;
            match crate::seed::create(config, &entropy) {
                Ok(()) => {
                    gui.lock().unwrap().seed_setup = wallet::SeedSetup::Inactive;
                    return Ok(());
                }
                Err(e) if crate::seed::is_new(config).unwrap_or(false) => {
                    error = format!("Could not save secret.seed: {e:#}");
                }
                Err(e) => return Err(e),
            }
        }
    }

    async fn start(&self) -> Result<(), Report> {

        let config = APPLICATION.config();
        // Keep the GUI wallet on this runtime as well: an independent wallet
        // must not keep calling services on a runtime already being torn down.
        let gui = zebra_crosslink::viz2::gui_wallet_state();
        if let Some(gui) = gui.as_ref() {
            if crate::seed::is_new(&config)? {
                tokio::select! {
                    _ = zebra_chain::shutdown::shutdown_requested() => return Ok(()),
                    result = Self::ask_gui_for_seed(&config, gui) => result?,
                }
            }
        }
        // Resolve migration/errors before starting the wallet, network or database. The
        // handle keeps this identity locked until the node has finished shutting down.
        let seed = crate::seed::load(&config)?;
        let global_seed = seed.bytes;
        *wallet::GLOBAL_SEED.lock().unwrap() = Some(global_seed);
        let wallet_task_handle = if let Some(wallet_state) = gui {
            Some(tokio::spawn(zebra_crosslink::wallet::wallet_main(wallet_state)))
        } else if !config.crosslink.disable_the_headless_wallet {
            let wallet_state = Arc::new(std::sync::Mutex::new(wallet::WalletState::new()));
            Some(tokio::spawn(zebra_crosslink::wallet::wallet_main(wallet_state)))
        } else {
            None
        };
        zebra_crosslink::stp_service::set_mining(config.mining.internal_miner);

        let is_regtest = config.network.network.is_regtest();


        let config = if is_regtest {
            fn add_to_port(mut addr: std::net::SocketAddr, addend: u16) -> std::net::SocketAddr {
                addr.set_port(addr.port() + addend);
                addr
            }
            let nextest_slot: u16 = if let Ok(str) = std::env::var("NEXTEST_TEST_GLOBAL_SLOT") {
                if let Ok(slot) = str.parse::<u16>() {
                    slot
                } else {
                    0
                }
            } else {
                0
            };

            Arc::new(ZebradConfig {
                mempool: mempool::Config {
                    debug_enable_at_height: Some(0),
                    ..config.mempool
                },
                network: zebra_network::config::Config {
                    listen_addr: add_to_port(config.network.listen_addr.clone(), nextest_slot * 7),
                    ..config.network.clone()
                },
                rpc: zebra_rpc::config::rpc::Config {
                    listen_addr: config
                        .rpc
                        .listen_addr
                        .clone()
                        .map(|addr| add_to_port(addr, nextest_slot * 7)),
                    ..config.rpc.clone()
                },
                ..Arc::unwrap_or_clone(config)
            })
        } else if is_crosslink_testnet {
            // debug_enable_at_height: Some(0)
            Arc::new(ZebradConfig {
                // mempool: mempool::Config {
                //     debug_enable_at_height: Some(0),
                //     ..config.mempool
                // },
                mining: zebra_rpc::config::mining::Config {
                    miner_address: Some(config.mining.miner_address.clone().unwrap_or_else(||{
                        #[allow(unused_imports)] // trait method; rustc reports it unused in the lib target
                        use zcash_address::ToAddress;
                        let t_addr = wallet::default_p2pkh_from_entropy(&config.network.network, &global_seed).expect("unable to initialize miner");
                        info!("Miner address unspecified. Mining to {}", wallet::string_from_t_addr(&config.network.network, t_addr));
                        t_addr.to_zcash_address(config.network.network.kind().into())
                    })),
                    // TODO: extra_coinbase_data
                    ..config.mining.clone()
                },
                ..Arc::unwrap_or_clone(config)
            })
        } else {
            config
        };


        info!("initializing node state");
        let (_, max_checkpoint_height) = zebra_consensus::router::init_checkpoint_list(
            config.consensus.clone(),
            &config.network.network,
        );

        if config.zcashd_compat.enabled && !config.network.legacy_network {
            warn!(
                "zcashd_compat is enabled but the legacy network is off: the zcashd sidecar connects \
                 over it, so set network.legacy_network = true"
            );
        }
        let zcashd_compat_block_gossip_peer_ips = if config.zcashd_compat.enabled {
            if config.zcashd_compat.block_gossip_peer_ips.is_empty() {
                // The sidecar privileges (pinned gossip, reserved slot, stall
                // exemption) match on the sidecar's *source* IP. In
                // cross-container/cross-host topologies that source is not
                // loopback, so the default list would silently strip the
                // sidecar of everything this mode provides.
                if config
                    .zcashd_compat
                    .p2p_connect_addr
                    .is_some_and(|addr| !addr.ip().is_loopback())
                {
                    warn!(
                        p2p_connect_addr = ?config.zcashd_compat.p2p_connect_addr,
                        "zcashd_compat.p2p_connect_addr is not loopback, but \
                         zcashd_compat.block_gossip_peer_ips defaults to loopback only; \
                         if the sidecar connects from a non-loopback IP, set \
                         block_gossip_peer_ips to that IP or it will not receive \
                         pinned block gossip"
                    );
                }

                Self::zcashd_compat_default_block_gossip_peer_ips()
            } else {
                config.zcashd_compat.block_gossip_peer_ips.clone()
            }
        } else {
            Vec::new()
        };

        if config.zcashd_compat.enabled {
            // Preflight does blocking filesystem and /proc reads, and can hash
            // the cached zcashd binary, so keep it off the async runtime.
            let preflight_config = config.clone();
            let unsafe_low_specs = self.unsafe_low_specs;
            tokio::task::spawn_blocking(move || {
                zcashd_compat::run_preflight(&preflight_config, unsafe_low_specs)
            })
            .await
            .map_err(|err| eyre!("failed to join zcashd-compat preflight task: {err}"))??;
        }

        let resolved_zcashd_path = if config.zcashd_compat.enabled
            && config.zcashd_compat.manage_zcashd
        {
            let zcashd_compat_config = config.zcashd_compat.clone();
            let state_cache_dir = config.state.cache_dir.clone();
            Some(
                tokio::task::spawn_blocking(move || {
                    zcashd_compat::resolve_zcashd_binary_path(
                        &zcashd_compat_config,
                        &state_cache_dir,
                    )
                })
                .await
                .map_err(|err| eyre!("failed to join managed zcashd binary resolver: {err}"))??,
            )
        } else {
            None
        };

        info!("opening database, this may take a few minutes");

        // `config.state` carries the slashfork schedule (see ZebradConfig::resolve_slashforks),
        // so the state service and BFT, which new_network::sync runs, apply the same rules.
        let state_config = config.state.clone();

        let (state_service, read_only_state_service, latest_chain_tip, chain_tip_change, block_writer) =
            zebra_state::spawn_init(
                state_config,
                &config.network.network,
                max_checkpoint_height,
                config.sync.checkpoint_verify_concurrency_limit
                    * (VERIFICATION_PIPELINE_SCALING_MULTIPLIER + 1),
            )
            .await
            .expect("failed to join the state initialisation task");

        info!("logging database metrics on startup");
        read_only_state_service.log_db_metrics();

        // Drive the finalizer-slashing bond index: catch up the backlog at startup, then keep up live.
        let state = ServiceBuilder::new()
            .buffer(Self::state_buffer_bound())
            .service(state_service);

        info!("initializing network");
        // The service that our node uses to respond to requests by peers. The
        // load_shed middleware ensures that we reduce the size of the peer set
        // in response to excess load.
        //
        // # Security
        //
        // This layer stack is security-sensitive, modifying it can cause hangs,
        // or enable denial of service attacks.
        //
        // See `zebra_network::Connection::drive_peer_request()` for details.
        let (setup_tx, setup_rx) = oneshot::channel();
        let inbound = ServiceBuilder::new()
            .load_shed()
            .buffer(inbound::downloads::MAX_INBOUND_CONCURRENCY)
            .timeout(MAX_INBOUND_RESPONSE_TIME)
            .service(Inbound::new(
                config.sync.full_verify_concurrency_limit,
                setup_rx,
            ));
        // The Crosslink test format delivers wire messages through this same stack, so what it
        // sends meets exactly the layers a real peer's messages do.
        let inbound_for_crosslink = inbound.clone();

        let (peer_set, address_book, misbehavior_sender) =
            zebra_network::init_with_block_gossip_peer_ips(
                config.network.clone(),
                inbound,
                latest_chain_tip.clone(),
                user_agent(),
                zcashd_compat_block_gossip_peer_ips,
            )
            .await;

        // Start health server if configured (after sync_status is available)

        info!("initializing verifiers");
        let (tx_verifier_setup_tx, tx_verifier_setup_rx) = oneshot::channel();
        let (block_verifier_router, tx_verifier, consensus_task_handles, max_checkpoint_height) =
            zebra_consensus::router::init(
                config.consensus.clone(),
                &config.network.network,
                state.clone(),
                tx_verifier_setup_rx,
            )
            .await;

        info!("initializing syncer");
        let (syncer, sync_status) = ChainSync::new(
            &config,
            max_checkpoint_height,
            peer_set.clone(),
            block_verifier_router.clone(),
            state.clone(),
            latest_chain_tip.clone(),
            misbehavior_sender.clone(),
        );

        info!("initializing mempool");
        let (mempool, mempool_transaction_subscriber) = Mempool::new(
            &config.network.network,
            &config.mempool,
            peer_set.clone(),
            state.clone(),
            tx_verifier,
            sync_status.clone(),
            latest_chain_tip.clone(),
            chain_tip_change.clone(),
            misbehavior_sender.clone(),
        );
        let mempool = BoxService::new(mempool);
        let mempool = ServiceBuilder::new()
            .buffer(mempool::downloads::MAX_INBOUND_CONCURRENCY)
            .service(mempool);

        if tx_verifier_setup_tx.send(mempool.clone()).is_err() {
            warn!("error setting up the transaction verifier with a handle to the mempool service");
        };

        info!("fully initializing inbound peer request handler");
        // Fully start the inbound service as soon as possible
        let setup_data = InboundSetupData {
            address_book: address_book.clone(),
            block_download_peer_set: peer_set.clone(),
            block_verifier: block_verifier_router.clone(),
            mempool: mempool.clone(),
            state: state.clone(),
            latest_chain_tip: latest_chain_tip.clone(),
            misbehavior_sender,
        };
        setup_tx
            .send(setup_data)
            .map_err(|_| eyre!("could not send setup data to inbound service"))?;
        // And give it time to clear its queue
        tokio::task::yield_now().await;

        // Create a channel to send mined blocks to the gossip task
        let submit_block_channel = SubmitBlockChannel::new();

        let mempool2 = mempool.clone();
        let block_from_template = Arc::new(std::sync::OnceLock::new());
        let rpc_call = Arc::new(std::sync::OnceLock::new());
        // Where the `export_chain_prefix` RPC writes, beside the state it exports.
        *zebra_crosslink::chain_prefix::CHAIN_PREFIX_DIR.lock().unwrap() =
            Some(config.state.cache_dir.join("chain_prefixes"));

        info!("spawning tfl service task");
        let (tfl_handle, tfl_service_task_handle) = {
            let state = state.clone();
            let read_only_state_service = read_only_state_service.clone();
            zebra_crosslink::service::spawn_new_tfl_service(
                Arc::new(move |req| {
                    let state = state.clone();
                    Box::pin(async move { state.clone().ready().await?.call(req).await })
                }),
                Arc::new(move |req| {
                    let read_only_state_service = read_only_state_service.clone();
                    Box::pin(async move { read_only_state_service.clone().ready().await?.call(req).await })
                }),
                Arc::new(move |req| {
                    let mempool = mempool2.clone();
                    Box::pin(async move { mempool.clone().ready().await?.call(req).await })
                }),
                {
                    let network = config.network.network.clone();
                    Arc::new(move |sender: std::net::SocketAddr, wire: Vec<u8>| {
                        let inbound = inbound_for_crosslink.clone();
                        let network = network.clone();
                        Box::pin(async move {
                            let request = zebra_network::wire::inbound_request_from_wire(
                                &network,
                                &wire,
                                sender.into(),
                            )?;
                            inbound.oneshot(request).await?;
                            Ok(())
                        })
                    })
                },
                block_from_template.clone(),
                rpc_call.clone(),
                config.crosslink.clone(),
                config.network.network.crosslink_parameters(),
                config.network.network.clone(),
            )
        };
        let stp_tfl_handle = tfl_handle.clone();
        let tfl_service = BoxService::new(tfl_handle);
        let tfl_service = ServiceBuilder::new().buffer(1).service(tfl_service);

        // Retain the sole writer's handle: shutdown must wait for its current
        // commit to finish before releasing state or shutting down the runtime.
        // The finalizer key, for finalizer signatures made through the STP control channel.
        let mut stp_finalizer_key = None;
        let new_network_task_handle = {

            let config = Arc::clone(&config);
            let sync_read_state = read_only_state_service.clone();

            // new_network owns the block writer, so it is the only thing that can commit
            // genesis. It does so before waiting for a tip -- otherwise it would wait forever
            // for a block only it can write.
            let genesis_block_for_new_network: Arc<zebra_chain::block::Block> = if is_regtest {
                regtest_genesis_block()
            } else if is_crosslink_testnet {
                use zebra_chain::serialization::ZcashDeserialize;
                let genesis_bytes = include_bytes!("../../../ClT0-genesis.pow");
                Arc::new(zebra_chain::block::Block::zcash_deserialize(&genesis_bytes[..]).expect("hardcoded genesis must be valid"))
            } else {
                panic!("unhandled special-case genesis");
            };
            assert_eq!(genesis_block_for_new_network.hash(), config.network.network.genesis_hash(),
                "genesis hash does not match the configured network genesis; consider editing your config");
            let _sync_block_verifier = block_verifier_router.clone();

            // The finalizer identity: derived from the node seed unless the config names a secret.
            let bft_key_secret = config.crosslink.bft_key_secret().unwrap_or(global_seed);
            let (bft_signing_key, bft_public_key) = wallet::bft::finalizer_key_from_node_secret(&bft_key_secret);
            *wallet::TENDERLINK_PUBLIC_KEY.lock().unwrap() = bft_public_key;
            let finalizer_address = wallet::bft::FinalizerAddress::create(&bft_signing_key);
            info!("finalizer address: {}", finalizer_address.encode());
            *wallet::TENDERLINK_ADDRESS.lock().unwrap() = Some(finalizer_address);
            *wallet::TENDERLINK_SIGNING_KEY.lock().unwrap() = Some(bft_signing_key.clone());
            stp_finalizer_key = Some(bft_signing_key.clone());
            let public_address = config.crosslink.public_address.clone().unwrap_or_else(|| {
                use rand::RngCore;
                format!("127.0.0.1:{}", rand::thread_rng().next_u32() % 45869 + 2000)
            });
            info!("public IP: {}", public_address);
            let bft_launch = zebra_state::new_network::bft::BftLaunch {
                signing_key: bft_signing_key,
                public_address,
                peer_addresses: config.crosslink.bft_peers.clone(),
                // new_network::sync fills this in with the node's shared transport.
                network: None,
            };
            // Transactions relay over the node's own connections, through the mempool.
            let tx_relay_launch = zebra_state::new_network::tx_relay::TxRelayLaunch {
                mempool: mempool.clone(),
                changes: mempool_transaction_subscriber.clone(),
            };
            tokio::task::spawn_blocking(move || {


                // Synchronous verification entry points. Passed as plain fn pointers because
                // zebra-state cannot depend on zebra-consensus (the dependency runs the other
                // way), so new_network cannot call these directly.
                let verify_fns = zebra_state::new_network::VerifyFns {
                    check_header: zebra_consensus::sync_verify::block_check_header,
                    check_body: zebra_consensus::sync_verify::block_check_body,
                    check_cheap: zebra_consensus::sync_verify::block_check_cheap,
                    verify_expensive: zebra_consensus::sync_verify::block_verify_expensive,
                };
                zebra_state::new_network::sync(&config.state, sync_read_state, tokio::runtime::Handle::current(), verify_fns, Some(bft_launch), block_writer, genesis_block_for_new_network, Some(tx_relay_launch))
            })
        };

        // Launch RPC server
        let (rpc_impl, mut rpc_tx_queue_handle) = RpcImpl::new(
            config.network.network.clone(),
            config.mining.clone(),
            config.rpc.debug_force_finished_sync,
            build_version(),
            user_agent(),
            mempool.clone(),
            tfl_service.clone(),
            state.clone(),
            read_only_state_service.clone(),
            block_verifier_router.clone(),
            sync_status.clone(),
            latest_chain_tip.clone(),
            address_book.clone(),
            LAST_WARN_ERROR_LOG_SENDER.subscribe(),
            Some(submit_block_channel.sender()),
        );
        let rpc_impl = rpc_impl
            .with_pow_peers(zebra_state::new_network::POW_PEERS.subscribe())
            .with_end_of_support_height(sync::end_of_support::end_of_support_height(
                &config.network.network,
            ));

        // The internal miner's template-to-block step, without the solver: PoW is disabled on
        // every network the test harness runs.
        {
            use zebra_rpc::methods::RpcServer as _;
            let template_rpc = rpc_impl.clone();
            let _ = block_from_template.set(Arc::new(move || {
                let rpc_impl = template_rpc.clone();
                Box::pin(async move {
                    let template = rpc_impl
                        .get_block_template(None)
                        .await
                        .map_err(|err| format!("getblocktemplate failed: {err:?}"))?
                        .try_into_template()
                        .ok_or("getblocktemplate answered with a proposal, not a template")?;
                    zebra_rpc::proposal_block_from_template(
                        &template,
                        zebra_rpc::client::BlockTemplateTimeSource::CurTime,
                        rpc_impl.network(),
                    )
                    .map_err(|err| format!("the template does not make a block: {err}"))
                }) as std::pin::Pin<Box<dyn std::future::Future<Output = _> + Send>>
            }));

            // The method table the RPC server serves, called in process: no port, but the same
            // dispatch and parameter parsing a client gets.
            let module = rpc_impl.clone().into_rpc();
            let _ = rpc_call.set(Arc::new(move |method: String, params: String| {
                let module = module.clone();
                Box::pin(async move {
                    let method = serde_json::to_string(&method).expect("a string serializes");
                    let request = format!(r#"{{"jsonrpc":"2.0","id":1,"method":{method},"params":{params}}}"#);
                    let (response, _) = module
                        .raw_json_request(&request, 1)
                        .await
                        .map_err(|err| format!("the request is not valid JSON-RPC: {err}"))?;
                    let response: serde_json::Value =
                        serde_json::from_str(&response).map_err(|err| format!("the response is not JSON: {err}"))?;
                    match response.get("error") {
                        Some(error) => Err(error.to_string()),
                        None => Ok(response.get("result").map(ToString::to_string).unwrap_or_default()),
                    }
                }) as std::pin::Pin<Box<dyn std::future::Future<Output = _> + Send>>
            }));
        }

        let rpc_task_handle = if config.rpc.listen_addr.is_some() {
            RpcServer::start(rpc_impl.clone(), config.rpc.clone())
                .await
                .expect("server should start")
        } else {
            tokio::spawn(std::future::pending().in_current_span())
        };

        let zcashd_compat_shutdown_timeout =
            Self::zcashd_compat_supervisor_shutdown_timeout(&config);
        let (zcashd_compat_shutdown_tx, zcashd_compat_shutdown_rx) = watch::channel(false);
        let mut zcashd_compat_task_handle = if let Some(resolved_zcashd_path) = resolved_zcashd_path
        {
            let local_listener = address_book
                .lock()
                .expect("unexpected panic in address book mutex guard")
                .local_listener_socket_addr();
            let supervisor_config = zcashd_compat::SupervisorConfig::new(
                &config.zcashd_compat,
                resolved_zcashd_path,
                &config.state.cache_dir,
                config.network.network.kind(),
                Self::zcashd_compat_p2p_connect_addr(&config, local_listener),
            );

            info!(
                connect = %supervisor_config.zebra_p2p_addr,
                "zcashd-compat mode enabled"
            );

            tokio::spawn(
                zcashd_compat::run_supervisor(supervisor_config, zcashd_compat_shutdown_rx)
                    .in_current_span(),
            )
        } else {
            if config.zcashd_compat.enabled {
                zcashd_compat::set_supervision_config_disabled_metrics();
                info!("zcashd-compat mode enabled: zcashd supervision disabled");
            }

            tokio::spawn(std::future::pending().in_current_span())
        };

        // TODO: Add a shutdown signal and start the server with `serve_with_incoming_shutdown()` if
        //       any related unit tests sometimes crash with memory errors
        let indexer_rpc_task_handle = {
            if let Some(indexer_listen_addr) = config.rpc.indexer_listen_addr {
                info!("spawning indexer RPC server");
                let (indexer_rpc_task_handle, _listen_addr) = zebra_rpc::indexer::server::init(
                    indexer_listen_addr,
                    read_only_state_service.clone(),
                    latest_chain_tip.clone(),
                    mempool_transaction_subscriber.clone(),
                )
                .await
                .map_err(|err| eyre!(err))?;

                indexer_rpc_task_handle
            } else {
                warn!("configure an indexer_listen_addr to start the indexer RPC server");
                tokio::spawn(std::future::pending().in_current_span())
            }
        };

        // Start concurrent tasks which don't add load to other tasks
        info!("spawning block gossip task");
        let block_gossip_task_handle = tokio::spawn(
            sync::gossip_best_tip_block_hashes(
                sync_status.clone(),
                chain_tip_change.clone(),
                peer_set.clone(),
                Some(submit_block_channel.receiver()),
            )
            .in_current_span(),
        );

        info!("spawning block notify task");
        let block_notify_task_handle: tokio::task::JoinHandle<Result<(), BlockNotifyError>> =
            if let Some(command) = config.notify.block_notify_command.clone() {
                tokio::spawn(
                    notify::run_block_notify(
                        command,
                        sync_status.clone(),
                        chain_tip_change.clone(),
                    )
                    .in_current_span(),
                )
            } else {
                tokio::spawn(std::future::pending().in_current_span())
            };

        info!("spawning mempool queue checker task");
        let mempool_queue_checker_task_handle = mempool::QueueChecker::spawn(mempool.clone());

        info!("spawning mempool transaction gossip task");
        let tx_gossip_task_handle = tokio::spawn(
            mempool::gossip_mempool_transaction_id(
                mempool_transaction_subscriber.subscribe(),
                peer_set.clone(),
            )
            .in_current_span(),
        );

        info!("spawning delete old databases task");
        let mut old_databases_task_handle = zebra_state::check_and_delete_old_state_databases(
            &config.state,
            &config.network.network,
        );

        info!("spawning progress logging task");
        let (chain_tip_metrics_sender, chain_tip_metrics_receiver) =
            health::ChainTipMetrics::channel();
        let progress_task_handle = tokio::spawn(
            show_block_chain_progress(
                config.network.network.clone(),
                latest_chain_tip.clone(),
                sync_status.clone(),
                chain_tip_metrics_sender,
            )
            .in_current_span(),
        );

        // Start health server if configured
        info!("initializing health endpoints");
        let (health_task_handle, _) = health::init(
            config.health.clone(),
            config.network.network.clone(),
            chain_tip_metrics_receiver,
            sync_status.clone(),
            zebra_state::new_network::POW_PEERS.subscribe(),
        )
        .await;

        // Spawn never ending end of support task.
        info!("spawning end of support checking task");
        let end_of_support_task_handle = tokio::spawn(
            sync::end_of_support::start(config.network.network.clone(), latest_chain_tip.clone())
                .in_current_span(),
        );

        // Give the inbound service more time to clear its queue,
        // then start concurrent tasks that can add load to the inbound service
        // (by opening more peer connections, so those peers send us requests)
        tokio::task::yield_now().await;

        // The crawler only activates immediately in tests that use mempool debug mode
        info!("spawning mempool crawler task");
        let mempool_crawler_task_handle = mempool::Crawler::spawn(
            &config.mempool,
            peer_set,
            mempool.clone(),
            sync_status.clone(),
            chain_tip_change.clone(),
        );

        info!("spawning syncer task");
        let syncer_task_handle = if is_regtest || is_crosslink_testnet {
            // Genesis is committed by new_network at startup: it owns the block writer, so no
            // one else can. See the genesis handling in `new_network::sync`.
            tokio::spawn(std::future::pending().in_current_span())
        } else {
            tokio::spawn(syncer.sync().in_current_span())
        };

        // And finally, spawn the internal Zcash miner, if it is enabled.
        //
        // TODO: add a config to enable the miner rather than a feature.

        // @Note: We have a GUI toggle that disables mining *inside* the miner task.
        //        This GUI toggle is initialized to the config `internal_miner` bool,
        //        which will ensure mining is off even when the task is alive and well.
        //        We want to allow the GUI to *re-enable* mining if the config had
        //        initialized with mining off, so we *don't* gate this task behind config.

        /* The logic here is hairy when expressed as Rust; the more readable JAI equivalent is this:

            #if Features.Internal_Miner {
                #if Features.Viz_Gui {
                    spawn_miner(); // unconditionally
                } else {
                    if config.internal_miner {
                        spawn_miner();
                    } else {
                        dummy();
                    }
                }
            } else {
                dummy();
            }

        */

        // The miner always runs; the mining switch (`mining.internal_miner` at startup, then
        // the GUI's toggle or the STP `SetMining` control call) decides whether it mines.
        #[cfg(feature = "internal-miner")]
        let miner_task_handle = {
            info!("spawning Zcash miner");
            components::miner::spawn_init(&config.network.network, &config.mining, rpc_impl)
        };

        #[cfg(not(feature = "internal-miner"))]
        // Spawn a dummy miner task which doesn't do anything and never finishes.
        let miner_task_handle: tokio::task::JoinHandle<Result<(), Report>> =
            tokio::spawn(std::future::pending().in_current_span());

        info!("spawned initial Zebra tasks");

        // TODO: put tasks into an ongoing FuturesUnordered and a startup FuturesUnordered?

        // ongoing tasks
        // The managed zcashd sidecar can exit on its own (it is optional and may fail) while
        // Zebra keeps running, so its handle must be fused.
        let mut zcashd_compat_task_finished = false;
        let zcashd_compat_task_handle_fused = (&mut zcashd_compat_task_handle).fuse();
        pin!(zcashd_compat_task_handle_fused);

        pin!(rpc_task_handle);
        pin!(indexer_rpc_task_handle);
        pin!(syncer_task_handle);
        pin!(block_gossip_task_handle);
        pin!(block_notify_task_handle);
        pin!(mempool_crawler_task_handle);
        pin!(mempool_queue_checker_task_handle);
        pin!(tx_gossip_task_handle);
        pin!(tfl_service_task_handle);
        pin!(progress_task_handle);
        pin!(end_of_support_task_handle);
        pin!(miner_task_handle);

        // startup tasks
        let BackgroundTaskHandles {
            mut state_checkpoint_verify_handle,
        } = consensus_task_handles;

        let state_checkpoint_verify_handle_fused = (&mut state_checkpoint_verify_handle).fuse();
        pin!(state_checkpoint_verify_handle_fused);

        let old_databases_task_handle_fused = (&mut old_databases_task_handle).fuse();
        pin!(old_databases_task_handle_fused);

        // Lightwalletd gRPC server, served straight from the read state
        // service and mempool. This is lightwallet_server; it takes over the
        // legacy port, and the wallet connects to it unchanged.
        let lightwalletd_thread_handle = {
            let listen = Self::lightwallet_server_listen(&config).map_err(|err| eyre!(err))?;
            let lwd_port = listen.grpc.port();
            let lwd_ready_port = listen.ready_port;
            let lwd_ctx = crate::lightwalletd::Ctx {
                rt: tokio::runtime::Handle::current(),
                read_state: read_only_state_service.clone(),
                mempool: mempool.clone(),
                tfl: tfl_service.clone(),
                tip: latest_chain_tip.clone(),
                mempool_events: mempool_transaction_subscriber.clone(),
                network: config.network.network.clone(),
            };
            let thread = crate::lightwalletd::lightwalletd_spawn(lwd_ctx, listen);
            *zebra_crosslink::wallet::wallet_main_lightwalletd_port.lock().unwrap() = lwd_port;
            *zebra_crosslink::wallet::wallet_main_lightwalletd_ready_port.lock().unwrap() = lwd_ready_port;
            (thread, lwd_port)
        };
        let (lightwalletd_thread_handle, lwd_port) = lightwalletd_thread_handle;

        // The STP endpoint for wallets: discovery of the gRPC server above, the visualizer
        // feed and authorized control calls.
        let stp_service = Self::start_stp_service(&config, stp_tfl_handle, stp_finalizer_key, lwd_port)
            .map_err(|err| eyre!(err))?;

        // Wait for tasks to finish
        let exit_status = loop {
            let mut exit_when_task_finishes = true;

            let result = select! {
                biased;
                _ = zebra_chain::shutdown::shutdown_requested() => break Ok(()),
                rpc_join_result = &mut rpc_task_handle => {
                    let rpc_server_result = rpc_join_result
                        .expect("unexpected panic in the rpc task");
                    info!(?rpc_server_result, "rpc task exited");
                    Ok(())
                }

                rpc_tx_queue_result = &mut rpc_tx_queue_handle => {
                    rpc_tx_queue_result
                        .expect("unexpected panic in the rpc transaction queue task");
                    info!("rpc transaction queue task exited");
                    Ok(())
                }

                indexer_rpc_join_result = &mut indexer_rpc_task_handle => {
                    let indexer_rpc_server_result = indexer_rpc_join_result
                        .expect("unexpected panic in the indexer task");
                    info!(?indexer_rpc_server_result, "indexer rpc task exited");
                    Ok(())
                }

                sync_result = &mut syncer_task_handle => sync_result
                    .expect("unexpected panic in the syncer task")
                    .map(|_| info!("syncer task exited")),

                block_gossip_result = &mut block_gossip_task_handle => block_gossip_result
                    .expect("unexpected panic in the chain tip block gossip task")
                    .map(|_| info!("chain tip block gossip task exited"))
                    .map_err(|e| eyre!(e)),

                block_notify_result = &mut block_notify_task_handle => block_notify_result
                    .expect("unexpected panic in the block notify task")
                    .map(|_| info!("block notify task exited"))
                    .map_err(|e| eyre!(e)),

                mempool_crawl_result = &mut mempool_crawler_task_handle => mempool_crawl_result
                    .expect("unexpected panic in the mempool crawler")
                    .map(|_| info!("mempool crawler task exited"))
                    .map_err(|e| eyre!(e)),

                mempool_queue_result = &mut mempool_queue_checker_task_handle => mempool_queue_result
                    .expect("unexpected panic in the mempool queue checker")
                    .map(|_| info!("mempool queue checker task exited"))
                    .map_err(|e| eyre!(e)),

                tx_gossip_result = &mut tx_gossip_task_handle => tx_gossip_result
                    .expect("unexpected panic in the transaction gossip task")
                    .map(|_| info!("transaction gossip task exited"))
                    .map_err(|e| eyre!(e)),

                tfl_service_result = &mut tfl_service_task_handle => tfl_service_result
                    .expect("unexpected panic in the tfl service task")
                    .map(|_| info!("tfl service task exited"))
                    .map_err(|e| eyre!(e)),

                // The progress task runs forever, unless it panics.
                // So we don't need to provide an exit status for it.
                progress_result = &mut progress_task_handle => {
                    info!("chain progress task exited");
                    progress_result
                        .expect("unexpected panic in the chain progress task");
                }

                end_of_support_result = &mut end_of_support_task_handle => end_of_support_result
                    .expect("unexpected panic in the end of support task")
                    .map(|_| info!("end of support task exited")),

                // We also expect the state checkpoint verify task to finish.
                state_checkpoint_verify_result = &mut state_checkpoint_verify_handle_fused => {
                    state_checkpoint_verify_result
                        .unwrap_or_else(|_| panic!(
                            "unexpected panic checking previous state followed the best chain"));

                    exit_when_task_finishes = false;
                    Ok(())
                }

                // And the old databases task should finish while Zebra is running.
                old_databases_result = &mut old_databases_task_handle_fused => {
                    old_databases_result
                        .unwrap_or_else(|_| panic!(
                            "unexpected panic deleting old database directories"));

                    exit_when_task_finishes = false;
                    Ok(())
                }

                miner_result = &mut miner_task_handle => miner_result
                    .expect("unexpected panic in the miner task")
                    .map(|_| info!("miner task exited")),

                zcashd_compat_result = &mut zcashd_compat_task_handle_fused => {
                    zcashd_compat_task_finished = true;
                    exit_when_task_finishes =
                        Self::zcashd_compat_supervisor_should_exit(zcashd_compat_result);
                    Ok(())
                },
            };

            // Stop Zebra if a task finished and returned an error,
            // or if an ongoing task exited.
            if let Err(err) = result {
                break Err(err);
            }

            if exit_when_task_finishes {
                break Ok(());
            }
        };

        zebra_chain::shutdown::set_shutting_down();
        info!("exiting Zebra: stopping new work and draining in-flight writes");

        if let Some(wallet_task_handle) = wallet_task_handle {
            // Abort is observed only when the task yields, never during a
            // synchronous write. Await cancellation before closing services.
            wallet_task_handle.abort();
            let _ = wallet_task_handle.await;
        }
        tokio::task::spawn_blocking(move || stp_service.stop())
            .await.expect("STP service join task panicked");
        tokio::task::spawn_blocking(move || lightwalletd_thread_handle.join())
            .await.expect("lightwallet server join task panicked")
            .expect("lightwallet server panicked during shutdown");
        new_network_task_handle.await.expect("block writer panicked during shutdown");

        // ongoing tasks
        rpc_task_handle.abort();
        rpc_tx_queue_handle.abort();
        health_task_handle.abort();
        syncer_task_handle.abort();
        block_gossip_task_handle.abort();
        block_notify_task_handle.abort();
        mempool_crawler_task_handle.abort();
        mempool_queue_checker_task_handle.abort();
        tx_gossip_task_handle.abort();
        tfl_service_task_handle.abort();
        if !tfl_service_task_handle.is_finished() {
            let _ = tfl_service_task_handle.await;
        }
        zebra_crosslink::viz2::finish_service().await;
        progress_task_handle.abort();
        end_of_support_task_handle.abort();
        miner_task_handle.abort();
        if zcashd_compat_task_finished {
            debug!("zcashd-compat supervisor task already exited before shutdown");
        } else if let Some(zcashd_compat_shutdown_timeout) = zcashd_compat_shutdown_timeout {
            info!(
                ?zcashd_compat_shutdown_timeout,
                "requesting zcashd-compat supervisor shutdown"
            );
            if zcashd_compat_shutdown_tx.send(true).is_err() {
                warn!("zcashd-compat supervisor shutdown request was not delivered");
            }
            if tokio::time::timeout(
                zcashd_compat_shutdown_timeout,
                &mut zcashd_compat_task_handle,
            )
            .await
            .is_err()
            {
                warn!(
                    ?zcashd_compat_shutdown_timeout,
                    "zcashd-compat supervisor did not finish before shutdown timeout; \
                     abandoning child process handle"
                );
                // The supervisor spawns zcashd without kill_on_drop, so this
                // abort abandons an already-signalled child rather than
                // SIGKILLing it mid-flush.
                zcashd_compat_task_handle.abort();
            }
        } else {
            debug!("aborting zcashd-compat supervisor task without managed child shutdown");
            zcashd_compat_task_handle.abort();
        }

        // startup tasks
        state_checkpoint_verify_handle.abort();
        old_databases_task_handle.abort();

        info!(
            "exiting Zebra: all tasks have been asked to stop, waiting for remaining tasks to finish"
        );

        exit_status
    }

    /// Returns the bound for the state service buffer,
    /// based on the configurations of the services that use the state concurrently.
    fn state_buffer_bound() -> usize {
        let config = APPLICATION.config();

        // Ignore the checkpoint verify limit, because it is very large.
        //
        // TODO: do we also need to account for concurrent use across services?
        //       we could multiply the maximum by 3/2, or add a fixed constant
        [
            config.sync.download_concurrency_limit,
            config.sync.full_verify_concurrency_limit,
            inbound::downloads::MAX_INBOUND_CONCURRENCY,
            mempool::downloads::MAX_INBOUND_CONCURRENCY,
        ]
        .into_iter()
        .max()
        .unwrap()
    }
}

impl Runnable for StartCmd {
    /// Start the application.
    fn run(&self) {
        info!("Starting zebrad");
        let rt = APPLICATION
            .state()
            .components_mut()
            .get_downcast_mut::<TokioComponent>()
            .expect("TokioComponent should be available")
            .rt
            .take();

        rt.expect("runtime should not already be taken")
            .run(self.start());

        info!("stopping zebrad");
    }
}

impl config::Override<ZebradConfig> for StartCmd {
    // Process the given command line options, overriding settings from
    // a configuration file using explicit flags taken from command-line
    // arguments.
    fn override_config(&self, mut config: ZebradConfig) -> Result<ZebradConfig, FrameworkError> {
        if !self.filters.is_empty() {
            config.tracing.filter = Some(self.filters.join(","));
        }

        if let Some(limit) = self.max_stp_inbound_connections {
            config.state.network_max_stp_inbound_connections = limit;
        }
        if let Some(limit) = self.max_stp_outbound_connections {
            config.state.network_max_stp_outbound_connections = limit;
        }
        if let Some(rate) = self.stp_upload_pps {
            config.state.network_stp_upload_pps = Some(rate);
        }
        if let Some(rate) = self.stp_download_pps {
            config.state.network_stp_download_pps = Some(rate);
        }

        // `--zcashd-compat` is a one-way override that enables zcashd-compat mode.
        // The actual zcashd-compat guardrails are applied below using
        // `config.zcashd_compat.enabled` so CLI and config-file activation share one path.
        if self.zcashd_compat {
            config.zcashd_compat.enabled = true;
        }

        if !config.zcashd_compat.enabled && !config.zcashd_compat.block_gossip_peer_ips.is_empty() {
            return Err(std::io::Error::other(
                "zcashd_compat.block_gossip_peer_ips requires zcashd_compat.enabled = true",
            )
            .into());
        }

        Self::lightwallet_server_listen(&config).map_err(std::io::Error::other)?;

        if config.zcashd_compat.enabled && config.zcashd_compat.manage_zcashd {
            zcashd_compat::reject_peer_selection_extra_args(
                &config.zcashd_compat.zcashd_extra_args,
            )
            .map_err(|err| std::io::Error::other(err.to_string()))?;

            match zcashd_compat::effective_zcashd_source(&config.zcashd_compat) {
                Ok(zcashd_compat::ZcashdBinarySource::Path(path))
                    if !zcashd_compat::is_command_resolvable(Path::new(&path)) =>
                {
                    return Err(std::io::Error::other(format!(
                        "zcashd-compat mode could not resolve zcashd_path={}",
                        path.display()
                    ))
                    .into());
                }
                Ok(_) => {}
                Err(err) => return Err(std::io::Error::other(err.to_string()).into()),
            }
        }

        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use abscissa_core::config::Override;
    use color_eyre::eyre::eyre;

    use super::StartCmd;
    use crate::components::zcashd_compat;
    use crate::config::ZebradConfig;

    fn seed_config(root: &std::path::Path) -> ZebradConfig {
        let mut config = ZebradConfig::default();
        config.state.cache_dir = root.join("cache");
        config.state.ephemeral = true;
        config.crosslink.seed_file = Some(root.join("identity/secret.seed"));
        config
    }

    fn answer_gui(gui: &std::sync::Mutex<wallet::WalletState>, entropy: [u8; 32]) {
        if let wallet::SeedSetup::Waiting { reply, .. } = &gui.lock().unwrap().seed_setup {
            reply.try_send(entropy).unwrap();
        } else { panic!("first startup must wait for setup"); }
    }

    #[tokio::test]
    async fn first_launch_persists_only_the_selected_entropy() {
        let root = tempfile::tempdir().unwrap();
        let config = seed_config(root.path());
        let path = config.crosslink.seed_file.clone().unwrap();
        let gui = std::sync::Arc::new(std::sync::Mutex::new(wallet::WalletState::new()));
        assert!(crate::seed::is_new(&config).unwrap());
        let ask = StartCmd::ask_gui_for_seed(&config, &gui);
        tokio::pin!(ask);
        assert!(futures::poll!(&mut ask).is_pending());
        assert!(!path.exists());
        let selected = std::array::from_fn(|i| i as u8);
        answer_gui(&gui, selected);
        ask.await.unwrap();
        assert!(matches!(gui.lock().unwrap().seed_setup, wallet::SeedSetup::Inactive));
        assert!(!crate::seed::is_new(&config).unwrap());
        assert_eq!(crate::seed::load(&config).unwrap().bytes, selected);
    }

    #[tokio::test]
    async fn first_launch_never_overwrites_another_wallet() {
        let root = tempfile::tempdir().unwrap();
        let config = seed_config(root.path());
        let gui = std::sync::Arc::new(std::sync::Mutex::new(wallet::WalletState::new()));
        let ask = StartCmd::ask_gui_for_seed(&config, &gui);
        tokio::pin!(ask);
        assert!(futures::poll!(&mut ask).is_pending());
        crate::seed::create(&config, &[9; 32]).unwrap();
        answer_gui(&gui, [7; 32]);
        assert!(ask.await.is_err());
        let loaded = crate::seed::load(&config).unwrap().bytes;
        assert_eq!(loaded, [9; 32]);
        let phrase = wallet::phrase_from_entropy(&loaded).to_string();
        assert_eq!(wallet::entropy_from_phrase(&phrase), Ok(loaded));
    }

    /// v20 shipped loading the migrated seed, then looking for one in the old cache place and
    /// making up a new wallet and finalizer key when none was there.
    #[test]
    fn a_migrated_node_runs_with_its_migrated_seed() {
        let root = tempfile::tempdir().unwrap();
        let config = seed_config(root.path());
        let legacy = config.state.cache_dir.join("secret.seed");
        std::fs::create_dir_all(&config.state.cache_dir).unwrap();
        std::fs::write(&legacy, [7; 32]).unwrap();
        std::fs::write(config.state.cache_dir.join("chain-data"), b"state").unwrap();
        crate::seed::migrate(&config).unwrap();
        assert!(!crate::seed::is_new(&config).unwrap());
        assert_eq!(crate::seed::load(&config).unwrap().bytes, [7; 32]);
        assert!(!legacy.exists());
    }

    /// lightwallet_server serves loopback on the P2P port + 10001 and + 10000 by default,
    /// every interface with `public_lightwallet_server`, and what the options say otherwise.
    #[test]
    fn lightwallet_server_listens_where_configured() {
        let mut config = ZebradConfig::default();
        config.network.listen_addr.set_port(18233);
        let listen = StartCmd::lightwallet_server_listen(&config).expect("valid");
        assert_eq!((listen.grpc.to_string(), listen.ready_port), ("[::1]:28234".to_owned(), 28233));

        config.crosslink.public_lightwallet_server = true;
        let listen = StartCmd::lightwallet_server_listen(&config).expect("valid");
        assert_eq!(listen.grpc.to_string(), "[::]:28234");

        config.crosslink.lightwallet_server_listen_addr = Some("192.0.2.7:9067".parse().expect("an address"));
        config.crosslink.lightwallet_server_ready_port = Some(9068);
        let listen = StartCmd::lightwallet_server_listen(&config).expect("valid");
        assert_eq!((listen.grpc.to_string(), listen.ready_port), ("192.0.2.7:9067".to_owned(), 9068));
    }

    /// Over random configs, lightwallet_server reaches other hosts only when public: a server
    /// that isn't public listens on loopback by default and refuses an address other hosts can
    /// reach, and a public one listens on every interface by default and takes any address.
    #[test]
    fn fuzz_lightwallet_server_reaches_other_hosts_only_when_public() {
        let addrs = ["[::1]", "127.0.0.1", "127.3.4.5", "[::]", "0.0.0.0", "192.0.2.7", "[2001:db8::7]"];
        let mut seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| {
            use std::hash::{BuildHasher, Hasher};
            std::collections::hash_map::RandomState::new().build_hasher().finish()
        }) | 1;
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for case in 0..1024 {
            let mut config = ZebradConfig::default();
            config.network.listen_addr.set_port(1 + (next() % 40_000) as u16);
            config.crosslink.public_lightwallet_server = next() % 2 == 0;
            let public = config.crosslink.public_lightwallet_server;
            let chosen = (next() % 2 == 0).then(|| {
                let addr = addrs[(next() % addrs.len() as u64) as usize];
                format!("{addr}:{}", 1 + next() % 1000).parse::<std::net::SocketAddr>().expect("an address")
            });
            config.crosslink.lightwallet_server_listen_addr = chosen;
            let result = StartCmd::lightwallet_server_listen(&config);
            match chosen {
                None => {
                    let listen = result.unwrap_or_else(|e| panic!("case {case}: {e}"));
                    assert_eq!(listen.grpc.ip().is_unspecified(), public, "case {case}: {listen:?}");
                    assert_eq!(listen.grpc.ip().is_loopback(), !public, "case {case}: {listen:?}");
                }
                Some(addr) if addr.ip().is_loopback() || public => {
                    assert_eq!(result.unwrap_or_else(|e| panic!("case {case}: {e}")).grpc, addr, "case {case}");
                }
                Some(addr) => {
                    let error = result.expect_err("refused");
                    assert!(error.contains("other hosts can reach"), "case {case}, {addr}: {error}");
                }
            }
        }
    }

    /// A config lightwallet_server could not serve is refused when it loads, before start.
    #[test]
    fn unservable_lightwallet_server_configs_are_refused() {
        let cmd = StartCmd::default();
        let refused = |change: &dyn Fn(&mut ZebradConfig), needle: &str| {
            let mut config = ZebradConfig::default();
            change(&mut config);
            let error = StartCmd::lightwallet_server_listen(&config).expect_err("refused");
            assert!(error.contains(needle), "{error}");
            assert!(cmd.override_config(config).expect_err("refused at load").to_string().contains(needle));
        };
        // the defaults past the P2P port don't fit in a port number
        refused(&|c| c.network.listen_addr.set_port(55535), "lightwallet_server_listen_addr");
        refused(
            &|c| {
                c.network.listen_addr.set_port(55536);
                c.crosslink.lightwallet_server_listen_addr = Some("[::1]:9067".parse().expect("an address"));
            },
            "lightwallet_server_ready_port",
        );
        refused(&|c| c.crosslink.lightwallet_server_listen_addr = Some("[::1]:0".parse().expect("an address")), "other than 0");
        refused(
            &|c| {
                c.crosslink.lightwallet_server_listen_addr = Some("[::1]:9067".parse().expect("an address"));
                c.crosslink.lightwallet_server_ready_port = Some(9067);
            },
            "both 9067",
        );
        // other hosts can reach it, and it isn't public
        for addr in ["192.0.2.7:9067", "[::]:9067", "0.0.0.0:9067"] {
            refused(
                &|c| c.crosslink.lightwallet_server_listen_addr = Some(addr.parse().expect("an address")),
                "other hosts can reach",
            );
        }

        // the highest P2P port whose defaults fit
        let mut config = ZebradConfig::default();
        config.network.listen_addr.set_port(55534);
        assert_eq!(StartCmd::lightwallet_server_listen(&config).expect("valid").grpc.port(), u16::MAX);
    }

    #[test]
    fn stp_flags_override_only_explicit_settings() {
        use clap::Parser;

        let mut config = ZebradConfig::default();
        assert_eq!(config.state.network_max_stp_inbound_connections, 64);
        assert_eq!(config.state.network_max_stp_outbound_connections, 32);
        assert_eq!(config.state.network_stp_upload_pps, Some(10_000));
        assert_eq!(config.state.network_stp_download_pps, Some(10_000));
        config.state.network_max_stp_inbound_connections = 20;
        config.state.network_stp_upload_pps = Some(120);
        config.state.network_stp_download_pps = Some(600);

        let cmd = StartCmd::try_parse_from(["start", "--stp-upload-pps", "450"]).unwrap();
        let config = cmd.override_config(config).unwrap();
        assert_eq!(config.state.network_max_stp_inbound_connections, 20);
        assert_eq!(config.state.network_max_stp_outbound_connections, 32);
        assert_eq!(config.state.network_stp_upload_pps, Some(450));
        assert_eq!(config.state.network_stp_download_pps, Some(600));

        let cmd = StartCmd::try_parse_from([
            "start", "--max-stp-inbound-connections", "48", "--max-stp-outbound-connections", "16",
            "--stp-download-pps", "2000",
        ]).unwrap();
        let config = cmd.override_config(config).unwrap();
        assert_eq!(config.state.network_max_stp_inbound_connections, 48);
        assert_eq!(config.state.network_max_stp_outbound_connections, 16);
        assert_eq!(config.state.network_stp_upload_pps, Some(450));
        assert_eq!(config.state.network_stp_download_pps, Some(2000));
    }

    #[test]
    fn zcashd_compat_flag_enables_mode() {
        let cmd = StartCmd { zcashd_compat: true, ..Default::default() };
        let mut config = ZebradConfig::default();
        config.zcashd_compat.manage_zcashd = false;

        let config = cmd
            .override_config(config)
            .expect("zcashd-compat override config should succeed");

        assert!(config.zcashd_compat.enabled);
    }

    #[test]
    fn zcashd_compat_config_enables_mode() {
        let cmd = StartCmd::default();
        let mut config = ZebradConfig::default();
        config.zcashd_compat.enabled = true;
        config.zcashd_compat.manage_zcashd = false;

        let config = cmd
            .override_config(config)
            .expect("zcashd-compat override config should succeed");

        assert!(config.zcashd_compat.enabled);
    }

    #[test]
    fn block_gossip_peer_ips_require_zcashd_compat() {
        let cmd = StartCmd::default();
        let mut config = ZebradConfig::default();
        config.zcashd_compat.block_gossip_peer_ips =
            vec![std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)];

        let error = cmd
            .override_config(config)
            .expect_err("block gossip peers should require zcashd-compat");

        assert!(
            error
                .to_string()
                .contains("zcashd_compat.block_gossip_peer_ips requires"),
            "error should explain the zcashd-compat requirement: {error}"
        );
    }

    #[test]
    fn zcashd_compat_config_rejects_peer_selection_extra_args() {
        let cmd = StartCmd::default();
        let mut config = ZebradConfig::default();
        config.zcashd_compat.enabled = true;
        config.zcashd_compat.manage_zcashd = true;
        config.zcashd_compat.zcashd_source = zcashd_compat::ConfigZcashdBinarySource::Embedded;
        config.zcashd_compat.zcashd_extra_args = vec!["-addnode=1.2.3.4".to_string()];

        let error = cmd
            .override_config(config)
            .expect_err("peer-selection extra args should be rejected");
        assert!(
            error.to_string().contains("peer-selection"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn zcashd_compat_manage_zcashd_requires_resolvable_path() {
        let cmd = StartCmd { zcashd_compat: true, ..Default::default() };
        let mut config = ZebradConfig::default();
        config.zcashd_compat.manage_zcashd = true;
        config.zcashd_compat.zcashd_path = Some("/definitely/missing/zcashd-compat".into());

        let error = cmd
            .override_config(config)
            .expect_err("zcashd-compat override should fail for an unresolvable zcashd path");

        assert!(
            error
                .to_string()
                .contains("zcashd-compat mode could not resolve zcashd_path"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn zcashd_compat_path_source_requires_explicit_path() {
        let cmd = StartCmd { zcashd_compat: true, ..Default::default() };
        let mut config = ZebradConfig::default();
        config.zcashd_compat.manage_zcashd = true;
        config.zcashd_compat.zcashd_source = zcashd_compat::ConfigZcashdBinarySource::Path;
        config.zcashd_compat.zcashd_path = None;

        let error = cmd
            .override_config(config)
            .expect_err("path source should require explicit zcashd_path");
        assert!(
            error.to_string().contains("zcashd_source=path"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn zcashd_compat_embedded_source_allows_missing_local_path() {
        let cmd = StartCmd { zcashd_compat: true, ..Default::default() };
        let mut config = ZebradConfig::default();
        config.zcashd_compat.manage_zcashd = true;
        config.zcashd_compat.zcashd_source = zcashd_compat::ConfigZcashdBinarySource::Embedded;
        config.zcashd_compat.zcashd_path = None;

        cmd.override_config(config)
            .expect("embedded source should be validated at runtime, not override-time");
    }

    #[test]
    fn zcashd_compat_config_manage_zcashd_requires_resolvable_path() {
        let cmd = StartCmd::default();
        let mut config = ZebradConfig::default();
        config.zcashd_compat.enabled = true;
        config.zcashd_compat.manage_zcashd = true;
        config.zcashd_compat.zcashd_path = Some("/definitely/missing/zcashd-compat".into());

        let error = cmd
            .override_config(config)
            .expect_err("zcashd-compat config should fail for an unresolvable zcashd path");

        assert!(
            error
                .to_string()
                .contains("zcashd-compat mode could not resolve zcashd_path"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn zcashd_compat_supervisor_shutdown_timeout_matches_config() {
        let mut config = ZebradConfig::default();

        config.zcashd_compat.enabled = true;
        config.zcashd_compat.manage_zcashd = true;
        config.zcashd_compat.shutdown_grace_period = std::time::Duration::from_secs(42);
        assert_eq!(
            StartCmd::zcashd_compat_supervisor_shutdown_timeout(&config),
            Some(
                std::time::Duration::from_secs(42)
                    + StartCmd::ZCASHD_COMPAT_SHUTDOWN_TIMEOUT_MARGIN
            ),
            "outer supervisor wait must exceed the child grace period so task \
             abort cannot preempt graceful termination",
        );

        config.zcashd_compat.manage_zcashd = false;
        assert_eq!(
            StartCmd::zcashd_compat_supervisor_shutdown_timeout(&config),
            None
        );

        config.zcashd_compat.enabled = false;
        config.zcashd_compat.manage_zcashd = true;
        assert_eq!(
            StartCmd::zcashd_compat_supervisor_shutdown_timeout(&config),
            None
        );
    }

    #[test]
    fn zcashd_compat_supervisor_ok_exit_does_not_exit_zebra() {
        assert!(!StartCmd::zcashd_compat_supervisor_should_exit(Ok(Ok(()))));
    }

    #[test]
    fn zcashd_compat_supervisor_error_does_not_exit_zebra() {
        assert!(!StartCmd::zcashd_compat_supervisor_should_exit(Ok(Err(
            eyre!("simulated zcashd supervisor runtime failure"),
        ))));
    }

    #[tokio::test]
    async fn zcashd_compat_supervisor_panic_does_not_exit_zebra() {
        let join_err = tokio::spawn(async {
            panic!("simulated zcashd supervisor panic");
        })
        .await
        .expect_err("task should panic");

        assert!(!StartCmd::zcashd_compat_supervisor_should_exit(Err(
            join_err
        )));
    }
}
