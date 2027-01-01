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
use tracing::Instrument;

use zebra_chain::{
    block::genesis::regtest_genesis_block,
    parameters::{is_crosslink_testnet, NetworkUpgrade, ShieldedPoolFreezes},
};
use zebra_consensus::router::BackgroundTaskHandles;
use zebra_rpc::{
    config::rpc::StaticCredentialsError, methods::RpcImpl, server::RpcServer, MinerParams,
    SubmitBlockChannel,
};

use crate::{
    application::{build_version, user_agent, LAST_WARN_ERROR_LOG_SENDER},
    components::{
        health,
        inbound::{self, InboundSetupData, MAX_INBOUND_RESPONSE_TIME},
        mempool::{self, config::ShieldedPool, Mempool},
        metrics::node_context,
        notify::{self, BlockNotifyError},
        sync::{
            self, record_tip_block_delay, show_block_chain_progress,
            VERIFICATION_PIPELINE_SCALING_MULTIPLIER,
        },
        tokio::{RuntimeRun, TokioComponent},
        zcashd_compat, ChainSync, Inbound,
    },
    config::ZebradConfig,
    prelude::*,
};

#[cfg(feature = "internal-miner")]
use crate::components;
use crate::crosslink;


/// Start the application (default command)
#[derive(Command, Debug, Default, clap::Parser)]
pub struct StartCmd {
    /// Filter strings which override the config file and defaults
    #[clap(help = "tracing filters which override the zebrad.toml config")]
    filters: Vec<String>,

    /// Maximum distinct endpoints in the BFT address cache (default: 4096, zero disables caching).
    #[clap(long)]
    max_bft_addresses: Option<usize>,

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

    /// Also refuse the transactions of these shielded pools (see `mempool.reject_shielded_pools`).
    #[clap(long, value_delimiter = ',')]
    #[clap(value_parser = |pool: &str| toml::Value::from(pool).try_into::<ShieldedPool>())]
    reject_shielded_pool: Vec<ShieldedPool>,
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



/// Returns an error if `mining.miner_address` has no receiver that the coinbase transaction of a
/// block template can pay, because NU8 closes the Sapling pool to coinbase outputs, because the
/// network doesn't schedule the NU8 activation that lets a coinbase pay a post-quantum receiver,
/// or because `mempool.reject_shielded_pools` leaves none.
fn check_miner_address_receivers(config: &ZebradConfig) -> Result<(), FrameworkError> {
    // Zebra starts without miner parameters when the miner address is missing or invalid.
    let network = &config.network.network;
    let Ok(miner_params) = MinerParams::new(network, config.mining.clone()) else {
        return Ok(());
    };

    // ZIP 219 forbids Sapling outputs in coinbase transactions from NU8, and asks block template
    // software to reject a Sapling-only miner address with a clear error.
    if let Some(nu8) = NetworkUpgrade::Nu8
        .activation_height(network)
        .filter(|_| miner_params.is_sapling_only(network))
    {
        return Err(std::io::Error::other(format!(
            "mining.miner_address has no receiver other than Sapling that a block template can \
             pay, and coinbase transactions can't pay into the Sapling pool from NU8 (ZIP 219), \
             which activates at height {} on {network}. Use a unified address with an Orchard or \
             transparent receiver",
            nu8.0,
        ))
        .into());
    }

    let has_receiver = |pools: &[ShieldedPool]| miner_params.has_receiver_outside(pools, network);

    // Only a V7 coinbase transaction, from NU8, can pay a post-quantum (PQ) P2SH receiver
    // (ZIP 273), so no block template on a network that doesn't schedule NU8 can pay an address
    // whose only other receivers it can't pay either.
    if miner_params.pq_receiver().is_some()
        && NetworkUpgrade::Nu8.activation_height(network).is_none()
        && !has_receiver(&[])
    {
        return Err(std::io::Error::other(format!(
            "mining.miner_address has no receiver other than a post-quantum (PQ) receiver that a \
             block template can pay, and only V7 coinbase transactions can pay one (ZIP 273), \
             from NU8, which {network} doesn't schedule. Use a unified address with an Orchard \
             receiver beside the PQ receiver",
        ))
        .into());
    }

    // An address that no block template can pay without the list is not this check's to refuse.
    if has_receiver(&config.mempool.reject_shielded_pools) || !has_receiver(&[]) {
        return Ok(());
    }

    let pools = config.mempool.reject_shielded_pools.iter();
    Err(std::io::Error::other(format!(
        "mempool.reject_shielded_pools lists {}, which leaves mining.miner_address without a \
         receiver that a block template can pay. Use a miner address with a transparent \
         receiver, or remove a pool from the list",
        pools
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", "),
    ))
    .into())
}

/// Logs a warning if a shielded pool freeze leaves `mining.miner_address` without a receiver
/// that a block template can pay from the freeze height, because the frozen pools, alone or with
/// the pools in `mempool.reject_shielded_pools`, have all its shielded receivers.
///
/// From that height, `getblocktemplate` returns an error instead of a template.
fn warn_if_frozen_pools_leave_miner_address_without_receiver(
    config: &ZebradConfig,
    shielded_pool_freezes: &ShieldedPoolFreezes,
) {
    let network = &config.network.network;
    let Ok(miner_params) = MinerParams::new(network, config.mining.clone()) else {
        return;
    };
    let rejected_pools = &config.mempool.reject_shielded_pools;

    if let Some((height, pools, is_rejection_needed)) = miner_params
        .first_height_frozen_pools_leave_without_receiver(
            network,
            shielded_pool_freezes,
            rejected_pools,
        )
    {
        let join = |pools: &[ShieldedPool]| {
            pools
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let (with_rejected, or_rejected) = if is_rejection_needed {
            (
                format!(
                    ", with the pools in mempool.reject_shielded_pools ({}),",
                    join(rejected_pools)
                ),
                " or rejected",
            )
        } else {
            (String::new(), "")
        };
        warn!(
            height = ?height,
            "the frozen shielded pools ({}){with_rejected} leave mining.miner_address without a \
             receiver that a block template can pay from height {}, so getblocktemplate will fail \
             from that height. Use a unified address with a transparent receiver, or a receiver in \
             a pool that isn't frozen{or_rejected}",
            join(&pools),
            height.0,
        );
    }
}

/// Report credential configuration errors while preserving panic diagnostics for other RPC failures.
fn rpc_startup_error(error: tower::BoxError) -> Report {
    match error.downcast::<StaticCredentialsError>() {
        Ok(credentials_error) => Report::new(*credentials_error),
        Err(error) => panic!("server should start: {error:?}"),
    }
}

/// A Regtest listen address moved 7 ports per nextest slot, so tests running at once on fixed
/// ports don't collide. Port 0 asks the OS for a free port, which needs no move, and moved it
/// would name a fixed port below 1024 that only root may bind. Two nodes of one test, which
/// share a slot, still need ports of their own.
fn regtest_slot_addr(mut addr: std::net::SocketAddr, nextest_slot: u16) -> std::net::SocketAddr {
    if addr.port() != 0 {
        addr.set_port(addr.port() + nextest_slot * 7);
    }
    addr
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

    /// Where lightwallet_server listens, from the `[lightwalletd]` options. Unset ports default to
    /// the P2P listen port + 10001 (gRPC) and + 10000 (readiness).
    ///
    /// Fails where a default doesn't fit in a port number, where the gRPC port is 0 (the
    /// node's own wallet could not find it), where both ports are the same, or where other hosts
    /// can reach a server that isn't public: serving them is something an operator opts in to.
    /// Starts the node's STP endpoint (see `crate::crosslink::StpService`) and prints
    /// its address, which wallets connect to.
    fn start_stp_service(
        config: &ZebradConfig,
        node_handle: crosslink::NodeHandle,
        finalizer_key: Option<crosslink::FinalizerKey>,
        grpc_port: u16,
        grpc_tls: Option<&crate::grpc_tls::GrpcTls>,
        latest_chain_tip: zebra_state::LatestChainTip,
    ) -> Result<crosslink::StpService, String> {
        use crate::crosslink as stp_service;
        let stp = &config.stp;
        let listen = match stp.listen_addr {
            Some(listen) => listen,
            None => stp_service::default_listen(config.lightwalletd.public, config.network.listen_addr.port())
                .ok_or_else(|| format!("network.listen_addr port {} is too high for the STP endpoint's \
                                        default port; set stp.listen_addr", config.network.listen_addr.port()))?,
        };
        let seed = stp_service::load_or_create_seed(
            stp.seed.as_ref().map(|seed| seed.as_str()),
            &config.state.cache_dir,
        ).map_err(|err| format!("STP identity seed in {}: {err}", config.state.cache_dir.display()))?;
        let control_keys = stp.control_keys.iter()
            .map(|key| stp_service::parse_client_key(key).map_err(|err| format!("stp.control_keys: {err}")))
            .collect::<Result<Vec<_>, _>>()?;
        let discovery = crosslink_visualizer_link::Discovery {
            // The port wallets reach: a forwarded one when the operator advertises it.
            grpc_port: config.lightwalletd.advertised_port.unwrap_or(grpc_port),
            tls_cert_der: grpc_tls.map(|tls| tls.pinned_cert_der.clone()),
            tls_server_name: grpc_tls.map_or(crosslink_visualizer_link::DEFAULT_TLS_SERVER_NAME.to_owned(),
                                             |tls| tls.server_name.clone()),
            network: config.network.network.to_string(),
            node_version: env!("CARGO_PKG_VERSION").to_owned(),
        };
        let keypair = stp_service::identity_from_text(&seed);
        let printed = stp_service::printed_addresses(
            listen, config.network.external_addr.map(|addr| addr.ip()), &keypair);
        let service = stp_service::spawn(node_handle, stp_service::StpSetup {
            keypair,
            listen,
            control_keys,
            discovery,
            finalizer_key,
            latest_chain_tip,
        }).map_err(|err| format!("STP endpoint on {listen}: {err}"))?;
        for line in printed {
            info!("{line}");
            println!("{line}");
        }
        Ok(service)
    }

    /// The addresses the node is configured with, which its self-signed gRPC certificate names
    /// beside the defaults (see `crate::grpc_tls::self_signed_names`): where gRPC listens, where
    /// the STP endpoint and P2P listen, and the P2P external address.
    fn self_signed_tls_names(config: &ZebradConfig, listen: &crate::lightwalletd::Listen) -> Vec<String> {
        [Some(listen.grpc), config.stp.listen_addr, Some(config.network.listen_addr), config.network.external_addr]
            .into_iter()
            .flatten()
            .map(|addr| addr.ip().to_string())
            .collect()
    }

    fn lightwallet_server_listen(config: &ZebradConfig) -> Result<crate::lightwalletd::Listen, String> {
        let lwd = &config.lightwalletd;
        let p2p_port = config.network.listen_addr.port();
        let past_p2p = |offset: u16, option: &str| {
            p2p_port.checked_add(offset).ok_or_else(|| {
                format!(
                    "network.listen_addr port {p2p_port} is too high for lightwallet_server's \
                     default port, the P2P port + {offset}: set lightwalletd.{option}"
                )
            })
        };
        let grpc = match lwd.listen_addr {
            Some(addr) => addr,
            None => {
                let ip = if lwd.public { Ipv6Addr::UNSPECIFIED } else { Ipv6Addr::LOCALHOST };
                SocketAddr::from((ip, past_p2p(10001, "listen_addr")?))
            }
        };
        let ready_port = match lwd.ready_port {
            Some(port) => port,
            None => past_p2p(10000, "ready_port")?,
        };
        if grpc.port() == 0 {
            return Err("lightwalletd.listen_addr needs a port other than 0".to_owned());
        }
        if ready_port == grpc.port() {
            return Err(format!(
                "lightwallet_server's gRPC and readiness ports are both {ready_port}: set \
                 lightwalletd.listen_addr or lightwalletd.ready_port"
            ));
        }
        if !grpc.ip().is_loopback() && !lwd.public {
            return Err(format!(
                "lightwallet_server listens on {grpc}, which other hosts can reach: set \
                 lightwalletd.public = true to serve them"
            ));
        }
        // Plain text only where no other host can listen in. Loopback is always served beside
        // `grpc`, so `grpc` itself must be loopback.
        if lwd.plaintext && !grpc.ip().is_loopback() {
            return Err(format!(
                "lightwalletd.plaintext: refusing to serve gRPC in plain text on {grpc}, \
                 which other hosts can reach; plain text is for loopback only"
            ));
        }
        Ok(crate::lightwalletd::Listen { grpc, ready_port, tls: None })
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

    async fn start(&self) -> Result<(), Report> {

        let config = APPLICATION.config();
        config.state.validate_public_peer_policy().map_err(|err| eyre!(err))?;
        if config.state.network_public_peer_policy.is_none() && !config.state.network_initial_peers.is_empty() {
            tracing::warn!("Legacy seed rotation has no provisioned 90-second fresh packet bound. Joint public peer policy is disabled");
        }
        config.state.check_public_peer_storage(&config.network.network)?;
        let bft_payload_mode = config.state.bft_payload_mode().map_err(|err| eyre!(err))?;
        // Resolve migration/errors before starting the network or database. The
        // handle keeps this identity locked until the node has finished shutting down.
        let seed = crate::seed::load(&config)?;
        let global_seed = seed.bytes;
        crosslink::set_mining(config.mining.internal_miner);

        let is_regtest = config.network.network.is_regtest();


        let config = if is_regtest {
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
                    ..config.mempool.clone()
                },
                network: zebra_network::config::Config {
                    listen_addr: regtest_slot_addr(config.network.listen_addr, nextest_slot),
                    ..config.network.clone()
                },
                rpc: zebra_rpc::config::rpc::Config {
                    listen_addr: config
                        .rpc
                        .listen_addr
                        .clone()
                        .map(|addr| regtest_slot_addr(addr, nextest_slot)),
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
                        let t_addr = crate::components::miner::default_p2pkh_from_entropy(&config.network.network, &global_seed).expect("unable to initialize miner");
                        info!("Miner address unspecified. Mining to {}", crate::components::miner::string_from_t_addr(&config.network.network, t_addr));
                        zcash_keys::address::Receiver::Transparent(t_addr).to_zcash_address(config.network.network.kind().into())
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
        let (checkpoint_list, max_checkpoint_height) =
            zebra_consensus::router::init_checkpoint_list(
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

        // The state, the verifiers, and block templates must apply the same shielded pool freeze
        // heights. `override_config()` has already refused the configured heights that this
        // release rejects.
        let shielded_pool_freezes = config
            .consensus
            .shielded_pool_freezes(&config.network.network)?;
        for (pool, freeze) in shielded_pool_freezes.iter() {
            info!(
                %pool,
                height = ?freeze.height,
                source = %freeze.source,
                "the {pool} pool is frozen from height {}",
                freeze.height.0,
            );
        }
        // Blocks from new_network are verified by plain functions that carry no configuration.
        zebra_consensus::sync_verify::set_shielded_pool_freezes(shielded_pool_freezes);
        warn_if_frozen_pools_leave_miner_address_without_receiver(&config, &shielded_pool_freezes);

        info!("opening database, this may take a few minutes");

        if config.state.disable_shipped_slashforks {
            warn!(
                "state.disable_shipped_slashforks is set: this node ignores the {} slash fork(s) \
                 built into this release and applies only those in state.slashforks. Nodes that \
                 apply a slash fork this node ignores follow a different chain",
                zebra_chain::parameters::shipped_slashforks().len(),
            );
        }

        // `config.state` carries the slashfork schedule (see ZebradConfig::resolve_slashforks),
        // so the state service and BFT, which new_network::sync runs, apply the same rules.
        let state_config = config.state.clone();

        let (state_service, read_only_state_service, latest_chain_tip, chain_tip_change, block_writer) =
            zebra_state::spawn_init(
                state_config,
                &config.network.network,
                max_checkpoint_height,
                shielded_pool_freezes,
                config.sync.checkpoint_verify_concurrency_limit
                    * (VERIFICATION_PIPELINE_SCALING_MULTIPLIER + 1),
            )
            .await
            .expect("failed to join the state initialisation task");

        info!("logging database metrics on startup");
        read_only_state_service.log_db_metrics();

        // Zebra doesn't verify the blocks that it already has, so check that they follow the
        // freezes before syncing on top of them. The check skips the blocks up to a checkpoint
        // in the full checkpoint list that the stored chain has.
        read_only_state_service
            .check_stored_chain_shielded_pool_freezes(
                shielded_pool_freezes,
                checkpoint_list.clone(),
            )
            .await?;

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
            .service(
                Inbound::new(config.sync.full_verify_concurrency_limit, setup_rx)
                    .with_compact_relay(
                        config.network.network.clone(),
                        read_only_state_service.clone(),
                    ),
            );
        // The Crosslink test format delivers wire messages through this same stack, so what it
        // sends meets exactly the layers a real peer's messages do.
        let inbound_for_crosslink = inbound.clone();

        let (peer_set, address_book, misbehavior_sender, block_advertiser) =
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
            read_only_state_service.clone(),
            latest_chain_tip.clone(),
            misbehavior_sender.clone(),
        );

        info!("initializing mempool");
        let (mempool, mempool_transaction_subscriber, mempool_transaction_verified) = Mempool::new(
            &config.network.network,
            &config.mempool,
            peer_set.background_service(),
            state.clone(),
            tx_verifier,
            sync_status.clone(),
            latest_chain_tip.clone(),
            chain_tip_change.clone(),
            misbehavior_sender.clone(),
        );

        // Subscribe as soon as possible to not miss any events
        let mempool_change_receiver = mempool_transaction_subscriber.subscribe();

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
            block_download_peer_set: peer_set.background_service(),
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
        *crate::crosslink::chain_prefix::CHAIN_PREFIX_DIR.lock().unwrap() =
            Some(config.state.cache_dir.join("chain_prefixes"));
        let crosslink_node = crate::crosslink::NodeHandle {
            call: crate::crosslink::NodeCalls {
                state_service: state.clone(),
                read_state_service: read_only_state_service.clone(),
                mempool_service: mempool2,
                inbound_wire: {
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
                block_from_template: block_from_template.clone(),
                rpc_call: rpc_call.clone(),
            },
            slashforks: config.state.slashforks.clone(),
            params: config.network.network.crosslink_parameters(),
            network: config.network.network.clone(),
            evidence_dir: crate::crosslink::evidence::evidence_dir(&config.state.cache_dir),
            finalizer_hot_keys: Default::default(),
        };
        crate::crosslink::start(crosslink_node.clone());
        let node_hot_keys = crosslink_node.finalizer_hot_keys.clone();
        let stp_node_handle = crosslink_node.clone();

        // The finalizer key, for finalizer signatures made through the STP control channel.
        let mut stp_finalizer_key = None;
        // Retain the sole writer's handle: shutdown must wait for its current
        // commit to finish before releasing state or shutting down the runtime.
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

            // The finalizer identity on this chain, derived from the node seed. Deriving the
            // identity grinds its intent secret, unless the config names a counter that passes. The
            // version-0 hot key is made here too, so tenderlink never waits for it.
            let chain_id = config.network.network.genesis_hash().0;
            let intent_counter = config.state.explicit_bft_intent_counter;
            info!("making the finalizer's cold key and hot key, which takes seconds on every core");
            let finalizer_keys = tokio::task::spawn_blocking(move || {
                let keys = zebra_state::new_network::bft::NodeFinalizerKeys::from_secret_counted(&global_seed, chain_id, intent_counter);
                keys.hot_keys.public_key(0);
                keys
            })
            .await?;
            let _ = node_hot_keys.set(finalizer_keys.hot_keys.clone());
            let finalizer_address = zcash_primitives::bft::FinalizerAddress::of(&finalizer_keys.cold_identity);
            info!(name: "finalizer.address", address = %finalizer_address.encode(zcash_protocol::consensus::Parameters::network_type(&config.network.network)));
            stp_finalizer_key = Some(crosslink::FinalizerKey {
                keys: finalizer_keys.clone(),
                chain_id: config.network.network.genesis_hash().0,
            });
            let public_address = config.state.bft_public_address.clone().unwrap_or_else(|| {
                use rand::Rng;
                format!("127.0.0.1:{}", rand::rng().next_u32() % 45869 + 2000)
            });
            info!("public IP: {}", public_address);
            let bft_launch = zebra_state::new_network::bft::BftLaunch {
                max_bft_addresses: config.state.network_max_bft_addresses,
                payload_mode: bft_payload_mode,
                hot_keys: finalizer_keys.hot_keys.clone(),
                public_address,
                // new_network::sync fills this in with the node's shared transport.
                network: None,
                image_path: zebra_state::new_network::signing_image::image_path_for_seed(&crate::seed::path(&config)?),
                evidence_log: Some(crate::crosslink::evidence::detected_log(&config.state.cache_dir)),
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
                    check_copy: zebra_consensus::sync_verify::block_check_copy,
                    check_cheap: zebra_consensus::sync_verify::block_check_cheap,
                    verify_expensive: zebra_consensus::sync_verify::block_verify_expensive,
                };
                zebra_state::new_network::sync(&config.state, sync_read_state, tokio::runtime::Handle::current(), verify_fns, Some(bft_launch), block_writer, genesis_block_for_new_network, Some(tx_relay_launch))
            })
        };

        // Launch RPC server
        let (rpc_impl, mut rpc_tx_queue_handle) = RpcImpl::new_with_options(
            config.network.network.clone(),
            config.mining.clone(),
            config.rpc.debug_force_finished_sync,
            build_version(),
            user_agent(),
            mempool.clone(),
            state.clone(),
            read_only_state_service.clone(),
            block_verifier_router.clone(),
            sync_status.clone(),
            latest_chain_tip.clone(),
            address_book.clone(),
            LAST_WARN_ERROR_LOG_SENDER.subscribe(),
            Some(submit_block_channel.sender()),
            config.mempool.reject_shielded_pools.clone(),
        );
        let rpc_impl = rpc_impl
            .with_pow_peers(zebra_state::new_network::POW_PEERS.subscribe())
            .with_end_of_support_height(sync::end_of_support::end_of_support_height(
                &config.network.network,
            ))
            .with_shielded_pool_freezes(shielded_pool_freezes)
            .with_crosslink_tooling({
                let export_node = crosslink_node.clone();
                let evidence_node = crosslink_node.clone();
                let issuance_node = crosslink_node.clone();
                zebra_rpc::methods::CrosslinkTooling {
                    export_chain_prefix: Arc::new(move |max_height, cutoff| {
                        let node = export_node.clone();
                        Box::pin(async move { crate::crosslink::chain_prefix::export_from_node(&node, max_height, cutoff).await })
                    }),
                    export_bft_evidence: Arc::new(move || {
                        let node = evidence_node.clone();
                        Box::pin(async move { crate::crosslink::evidence::export_from_node(&node).await })
                    }),
                    total_issuance_from_key: Arc::new(move |ufvks, first_height, last_height| {
                        let node = issuance_node.clone();
                        Box::pin(async move { crate::crosslink::total_issuance_from_key(node, ufvks, first_height, last_height).await })
                    }),
                }
            });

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
                    // Observe the returned RPC object, including its actual parent,
                    // citation, long-poll identifier and display-order default roots.
                    // A returned template is not a mined or accepted block.
                    network_trace::finality::feedback(|| format!("Template {}", serde_json::json!({
                        "parent": template.previous_block_hash().to_string(),
                        "longpollid": template.long_poll_id().to_string(),
                        "height": template.height(),
                        "defaultroots": template.default_roots(),
                        "citation": template.fat_pointer_to_tfc.points_at_block_hash().to_string(),
                        "citation_height": template.fat_pointer_to_tfc.get_vote_template().height.0,
                        "citation_round": template.fat_pointer_to_tfc.get_vote_template().round,
                        "fat_pointer_digest": hex::encode(zebra_chain::block::fat_pointer_digest(&template.fat_pointer_to_tfc)),
                    })));
                    let block = zebra_rpc::proposal_block_from_template(
                        &template,
                        zebra_rpc::client::BlockTemplateTimeSource::CurTime,
                        rpc_impl.network(),
                    )
                    .map_err(|err| format!("the template does not make a block: {err}"))?;
                    network_trace::finality::feedback(|| format!("TemplateBlock {}", serde_json::json!({
                        "longpollid": template.long_poll_id().to_string(),
                        "hash": block.hash().to_string(),
                        "parent": block.header.previous_block_hash.to_string(),
                        "height": block.coinbase_height().map(|height| height.0),
                    })));
                    Ok(block)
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
                .map_err(rpc_startup_error)?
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

        let lightwalletd_rpc_task_handle = {
            if let Some(lightwalletd_listen_addr) = config.rpc.lightwalletd_listen_addr {
                info!("spawning lightwalletd gRPC server");
                let (lightwalletd_rpc_task_handle, _listen_addr) =
                    zebra_rpc::lightwalletd::server::init(
                        lightwalletd_listen_addr,
                        rpc_impl.clone(),
                        read_only_state_service.clone(),
                        mempool.clone(),
                        latest_chain_tip.clone(),
                        mempool_transaction_subscriber.clone(),
                        config.network.network.clone(),
                    )
                    .await
                    .map_err(|err| eyre!(err))?;

                lightwalletd_rpc_task_handle
            } else {
                tokio::spawn(std::future::pending().in_current_span())
            }
        };

        // Start concurrent tasks which don't add load to other tasks
        info!("spawning block gossip task");
        let block_gossip_task_handle = tokio::spawn(
            sync::gossip_best_tip_block_hashes(
                sync_status.clone(),
                chain_tip_change.clone(),
                block_advertiser,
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
        let mempool_queue_checker_task_handle =
            mempool::QueueChecker::spawn(mempool.clone(), mempool_transaction_verified);

        info!("spawning mempool transaction gossip task");
        let tx_gossip_task_handle = tokio::spawn(
            mempool::gossip_mempool_transaction_id(mempool_change_receiver, peer_set.clone())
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
                config.health.ready_max_tip_age,
            )
            .in_current_span(),
        );

        // Like the health endpoint, this task only reports metrics, so Zebra doesn't stop when it exits.
        info!("spawning tip block delay metrics task");
        node_context::set_network(&config.network.network);
        let tip_delay_task_handle =
            tokio::spawn(record_tip_block_delay(chain_tip_change.clone()).in_current_span());

        // Like the tip block delay task, this task only reports metrics.
        info!("spawning process memory metrics task");
        let process_memory_task_handle =
            tokio::spawn(crate::components::metrics::record_process_memory().in_current_span());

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
            tokio::spawn(syncer.follow_new_network().in_current_span())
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
        pin!(lightwalletd_rpc_task_handle);
        pin!(syncer_task_handle);
        pin!(block_gossip_task_handle);
        pin!(block_notify_task_handle);
        pin!(mempool_crawler_task_handle);
        pin!(mempool_queue_checker_task_handle);
        pin!(tx_gossip_task_handle);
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
        // legacy port, and wallets connect to it unchanged.
        let lightwalletd_thread_handle = {
            let mut listen = Self::lightwallet_server_listen(&config).map_err(|err| eyre!(err))?;
            let lwd = &config.lightwalletd;
            let grpc_tls = if lwd.plaintext {
                info!("lightwallet_server: gRPC in plain text on loopback, as configured");
                None
            } else {
                Some(crate::grpc_tls::configured(
                    lwd.tls_cert_file.as_ref(),
                    lwd.tls_key_file.as_ref(),
                    lwd.tls_server_name.as_ref(),
                    &config.state.cache_dir,
                    &Self::self_signed_tls_names(&config, &listen),
                ).map_err(|err| eyre!(err))?)
            };
            listen.tls = grpc_tls.as_ref().map(|tls| tls.server_config.clone());
            let lwd_port = listen.grpc.port();
            let lwd_ctx = crate::lightwalletd::Ctx {
                rt: tokio::runtime::Handle::current(),
                read_state: read_only_state_service.clone(),
                mempool: mempool.clone(),
                tip: latest_chain_tip.clone(),
                mempool_events: mempool_transaction_subscriber.clone(),
                network: config.network.network.clone(),
            };
            let thread = crate::lightwalletd::lightwalletd_spawn(lwd_ctx, listen);
            (thread, lwd_port, grpc_tls)
        };
        let (lightwalletd_thread_handle, lwd_port, grpc_tls) = lightwalletd_thread_handle;

        // The STP endpoint for wallets: discovery of the gRPC server above, the visualizer
        // feed and authorized control calls.
        let stp_service = Self::start_stp_service(&config, stp_node_handle, stp_finalizer_key, lwd_port, grpc_tls.as_ref(), latest_chain_tip.clone())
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

                lightwalletd_rpc_join_result = &mut lightwalletd_rpc_task_handle => {
                    let lightwalletd_rpc_server_result = lightwalletd_rpc_join_result
                        .expect("unexpected panic in the lightwalletd gRPC task");
                    info!(?lightwalletd_rpc_server_result, "lightwalletd gRPC task exited");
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
                            "unexpected panic in checkpoint validation or Orchard tree precomputation"));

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
        tip_delay_task_handle.abort();
        process_memory_task_handle.abort();
        syncer_task_handle.abort();
        block_gossip_task_handle.abort();
        block_notify_task_handle.abort();
        mempool_crawler_task_handle.abort();
        mempool_queue_checker_task_handle.abort();
        tx_gossip_task_handle.abort();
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

        config.state.proof_program = crate::certificate_proofs::program();

        if let Some(limit) = self.max_bft_addresses {
            config.state.network_max_bft_addresses = limit;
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
        let pools = &mut config.mempool.reject_shielded_pools;
        pools.extend(&self.reject_shielded_pool);
        check_miner_address_receivers(&config)?;

        config
            .consensus
            .shielded_pool_freezes(&config.network.network)
            .map_err(|error| std::io::Error::other(error.to_string()))?;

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

    /// A Regtest listen address on port 0 keeps port 0 under any nextest slot, so the OS
    /// still chooses a free port.
    #[test]
    fn regtest_port_zero_stays_zero_under_a_nextest_slot() {
        let addr: std::net::SocketAddr = "127.0.0.1:0".parse().expect("an address");
        assert_eq!(super::regtest_slot_addr(addr, 13), addr);
    }

    /// As `regtest_port_zero_stays_zero_under_a_nextest_slot`, with a fixed port: it moves 7
    /// ports per slot.
    #[test]
    fn regtest_port_zero_stays_zero_under_a_nextest_slot_control() {
        let addr: std::net::SocketAddr = "127.0.0.1:18344".parse().expect("an address");
        assert_eq!(super::regtest_slot_addr(addr, 13).to_string(), "127.0.0.1:18435");
        assert_eq!(super::regtest_slot_addr(addr, 0), addr);
    }

    /// lightwallet_server serves loopback on the P2P port + 10001 and + 10000 by default,
    /// every interface with `lightwalletd.public`, and what the options say otherwise.
    #[test]
    fn lightwallet_server_listens_where_configured() {
        let mut config = ZebradConfig::default();
        config.network.listen_addr.set_port(18233);
        let listen = StartCmd::lightwallet_server_listen(&config).expect("valid");
        assert_eq!((listen.grpc.to_string(), listen.ready_port), ("[::1]:28234".to_owned(), 28233));

        config.lightwalletd.public = true;
        let listen = StartCmd::lightwallet_server_listen(&config).expect("valid");
        assert_eq!(listen.grpc.to_string(), "[::]:28234");

        config.lightwalletd.listen_addr = Some("192.0.2.7:9067".parse().expect("an address"));
        config.lightwalletd.ready_port = Some(9068);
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
            config.lightwalletd.public = next() % 2 == 0;
            let public = config.lightwalletd.public;
            let chosen = (next() % 2 == 0).then(|| {
                let addr = addrs[(next() % addrs.len() as u64) as usize];
                format!("{addr}:{}", 1 + next() % 1000).parse::<std::net::SocketAddr>().expect("an address")
            });
            config.lightwalletd.listen_addr = chosen;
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
        refused(&|c| c.network.listen_addr.set_port(55535), "lightwalletd.listen_addr");
        refused(
            &|c| {
                c.network.listen_addr.set_port(55536);
                c.lightwalletd.listen_addr = Some("[::1]:9067".parse().expect("an address"));
            },
            "lightwalletd.ready_port",
        );
        refused(&|c| c.lightwalletd.listen_addr = Some("[::1]:0".parse().expect("an address")), "other than 0");
        refused(
            &|c| {
                c.lightwalletd.listen_addr = Some("[::1]:9067".parse().expect("an address"));
                c.lightwalletd.ready_port = Some(9067);
            },
            "both 9067",
        );
        // other hosts can reach it, and it isn't public
        for addr in ["192.0.2.7:9067", "[::]:9067", "0.0.0.0:9067"] {
            refused(
                &|c| c.lightwalletd.listen_addr = Some(addr.parse().expect("an address")),
                "other hosts can reach",
            );
        }
        // plain-text gRPC only on loopback
        for addr in ["[::]:9067", "192.0.2.7:9067"] {
            refused(
                &|c| {
                    c.lightwalletd.public = true;
                    c.lightwalletd.plaintext = true;
                    c.lightwalletd.listen_addr = Some(addr.parse().expect("an address"));
                },
                "refusing to serve gRPC in plain text",
            );
        }
        let mut config = ZebradConfig::default();
        config.lightwalletd.plaintext = true;
        StartCmd::lightwallet_server_listen(&config).expect("plain text on loopback");

        // the highest P2P port whose defaults fit
        let mut config = ZebradConfig::default();
        config.network.listen_addr.set_port(55534);
        assert_eq!(StartCmd::lightwallet_server_listen(&config).expect("valid").grpc.port(), u16::MAX);
    }

    #[test]
    fn stp_flags_override_only_explicit_settings() {
        use clap::Parser;

        let mut config = ZebradConfig::default();
        assert_eq!(config.state.network_max_bft_addresses, 4096);
        config.state.network_max_bft_addresses = 512;
        assert_eq!(config.state.network_max_stp_inbound_connections, 128);
        assert_eq!(config.state.network_max_stp_outbound_connections, 128);
        assert_eq!(config.state.network_stp_upload_pps, Some(10_000));
        assert_eq!(config.state.network_stp_download_pps, Some(10_000));
        config.state.network_max_stp_inbound_connections = 20;
        config.state.network_stp_upload_pps = Some(120);
        config.state.network_stp_download_pps = Some(600);

        let cmd = StartCmd::try_parse_from(["start", "--stp-upload-pps", "450"]).unwrap();
        let config = cmd.override_config(config).unwrap();
        assert_eq!(config.state.network_max_stp_inbound_connections, 20);
        assert_eq!(config.state.network_max_stp_outbound_connections, 128);
        assert_eq!(config.state.network_stp_upload_pps, Some(450));
        assert_eq!(config.state.network_stp_download_pps, Some(600));
        assert_eq!(config.state.network_max_bft_addresses, 512);

        let cmd = StartCmd::try_parse_from([
            "start", "--max-bft-addresses", "2048", "--max-stp-inbound-connections", "48", "--max-stp-outbound-connections", "16",
            "--stp-download-pps", "2000",
        ]).unwrap();
        let config = cmd.override_config(config).unwrap();
        assert_eq!(config.state.network_max_bft_addresses, 2048);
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

    /// Zebra refuses to start with a configured shielded pool freeze height at or below the last
    /// checkpoint, including when checkpoint sync is off, and starts with a higher one.
    #[test]
    fn configured_shielded_pool_freeze_heights_are_checked_at_startup() {
        for checkpoint_sync in [true, false] {
            let mut config = ZebradConfig::default();
            config.consensus.checkpoint_sync = checkpoint_sync;
            let max_checkpoint = config.network.network.checkpoint_list().max_height();

            config.consensus.shielded_pool_freeze_heights.ironwood = Some(max_checkpoint);
            let error = StartCmd::default()
                .override_config(config.clone())
                .expect_err("the height is at the last checkpoint");
            let error = format!("{error:?}");
            assert!(
                error.contains("consensus.shielded_pool_freeze_heights.ironwood")
                    && error.contains("at or below the last checkpoint"),
                "{error}"
            );

            config.consensus.shielded_pool_freeze_heights.ironwood = max_checkpoint + 1;
            let config = StartCmd::default()
                .override_config(config)
                .expect("the height is above the last checkpoint");
            let freezes = config
                .consensus
                .shielded_pool_freezes(&config.network.network)
                .expect("the height is valid");
            assert_eq!(
                freezes.heights().collect::<Vec<_>>(),
                [(max_checkpoint + 1).unwrap()]
            );
        }
    }

    /// Zebra refuses to start when `mempool.reject_shielded_pools`, with the pools that
    /// `--reject-shielded-pool` adds to it, leaves `mining.miner_address` without a receiver to pay.
    #[test]
    fn rejected_shielded_pools_need_a_miner_address_receiver_outside_them() {
        use zebra_chain::parameters::{
            testnet::ConfiguredActivationHeights,
            Network,
            NetworkKind::{self, Mainnet},
            NetworkUpgrade,
        };
        use zebra_rpc::config::mining::{default_miner_address, MinerAddressType};

        use crate::components::mempool::config::ShieldedPool::{self, Ironwood, Orchard, Sapling};

        // Unified addresses with only an Orchard receiver, and with an Orchard and a Sapling one.
        const ORCHARD: &str = "u1hmfjpqdxaec3mvqypl7fkqcy53u438csydljpuepsfs7jx6sjwyznuzlna8qsslj3tg6sn9ua4q653280aqv4m2fjd4csptwxq3fjpwy";
        const SHIELDED: &str = "u1447hfyu2pd04u5tpxzwt383pnvlvkscun86qjaduvpnk34w2j83usfuyd68s5l7h03x6q5hl0dncgl0js73h5wcw8phcurtp6mue5kegek20me0cql39xh666gn0pp2qv8lcdvvgsqwy5ameux6usxuq88ds0wht0kzu75275cg56cw2";
        let unified = default_miner_address(Mainnet, &MinerAddressType::Unified);
        let sapling = default_miner_address(Mainnet, &MinerAddressType::Sapling);
        // A Sapling receiver is paid only on a network that doesn't schedule NU8 (ZIP 219).
        let pays_sapling = NetworkUpgrade::Nu8
            .activation_height(&Network::Mainnet)
            .is_none();

        let cases: [(Option<&str>, &[ShieldedPool], bool); 8] = [
            (None, &[Sapling, Orchard, Ironwood], true),
            (Some(unified), &[Sapling, Orchard, Ironwood], true),
            (Some(sapling), &[Orchard, Ironwood], pays_sapling),
            (Some(sapling), &[Sapling], false),
            (Some(ORCHARD), &[Sapling, Orchard], true),
            (Some(ORCHARD), &[Ironwood], false),
            (Some(SHIELDED), &[Orchard, Ironwood], pays_sapling),
            (Some(SHIELDED), &[Sapling, Ironwood], false),
        ];
        for (address, pools, starts) in cases {
            let mut config = ZebradConfig::default();
            config.mining.miner_address = address.map(|address| address.parse().unwrap());
            config.mempool.reject_shielded_pools = pools.to_vec();

            let result = StartCmd::default().override_config(config);
            assert_eq!(result.is_ok(), starts, "{address:?}, {pools:?}: {result:?}");
        }

        // An Orchard receiver is paid into the Orchard pool on a network that never activates
        // NU6.3, and into the Ironwood pool on a network that does.
        const REGTEST_ORCHARD: &str = "uregtest1pszqlgxaf5w8mu2yd9uygg8cswp0ec4f7eejqnqc35tztw4tk0sxnt3pym2f3s2872cy2ruuc5n8y9cen5q6ngzlmzu8ztrjesv8zm9j";
        let heights = |nu6_3| ConfiguredActivationHeights {
            nu6_2: Some(1),
            nu6_3,
            ..Default::default()
        };
        for (nu6_3, pool, starts) in [
            (None, Ironwood, true),
            (None, Orchard, false),
            (Some(10), Orchard, true),
            (Some(10), Ironwood, false),
        ] {
            let mut config = ZebradConfig::default();
            config.network.network = Network::new_regtest(heights(nu6_3).into());
            config.mining.miner_address = Some(REGTEST_ORCHARD.parse().unwrap());
            config.mempool.reject_shielded_pools = vec![pool];

            let result = StartCmd::default().override_config(config);
            assert_eq!(result.is_ok(), starts, "{nu6_3:?}, {pool:?}: {result:?}");
        }

        // ZIP 219 closes the Sapling pool to coinbase outputs from NU8, so a network that schedules
        // NU8 refuses a miner address with only a Sapling receiver, whatever the list.
        let sapling = default_miner_address(NetworkKind::Regtest, &MinerAddressType::Sapling);
        let unified = default_miner_address(NetworkKind::Regtest, &MinerAddressType::Unified);
        let heights = |nu8| ConfiguredActivationHeights {
            nu7: Some(5),
            nu8,
            ..Default::default()
        };
        for (nu8, address, starts) in [
            (None, sapling, true),
            (Some(10), sapling, false),
            (Some(10), unified, true),
        ] {
            let mut config = ZebradConfig::default();
            config.network.network = Network::new_regtest(heights(nu8).into());
            config.mining.miner_address = Some(address.parse().unwrap());

            let result = StartCmd::default().override_config(config);
            assert_eq!(result.is_ok(), starts, "{nu8:?}, {address}: {result:?}");
            if let Err(error) = result {
                let error = format!("{error:?}");
                assert!(
                    error.contains("at height 10") && error.contains("(ZIP 219)"),
                    "{error}"
                );
            }
        }

        // An address that no block template can pay without the list is not refused for the list:
        // a default Regtest never activates NU5, so it never pays an Orchard receiver.
        let mut config = ZebradConfig::default();
        config.network.network = Network::new_regtest(Default::default());
        config.mining.miner_address = Some(REGTEST_ORCHARD.parse().unwrap());
        config.mempool.reject_shielded_pools = vec![Sapling];
        assert!(StartCmd::default().override_config(config).is_ok());

        let parse = |flags: &str| <StartCmd as clap::Parser>::try_parse_from(flags.split(' '));
        let mut config = ZebradConfig::default();
        config.mining.miner_address = Some(SHIELDED.parse().unwrap());
        let flags = "start --reject-shielded-pool orchard,sapling --reject-shielded-pool ironwood";
        // The error names the pools as the config and the flag do.
        let error = parse(flags).unwrap().override_config(config).unwrap_err();
        let error = format!("{error:?}");
        assert!(
            error.contains("lists orchard, sapling, ironwood, which"),
            "{error}"
        );
        assert!(parse("start --reject-shielded-pool sprout").is_err());
    }

    /// `--reject-shielded-pool` adds to the pools that `mempool.reject_shielded_pools` already
    /// lists, also when both name a pool, and the startup check sees the pools of both. A
    /// transparent miner address starts with every pool listed.
    #[test]
    fn reject_shielded_pool_flag_adds_to_the_configured_pools() {
        use zebra_chain::parameters::NetworkKind::Mainnet;
        use zebra_rpc::config::mining::{default_miner_address, MinerAddressType};

        use crate::components::mempool::config::ShieldedPool::{self, Ironwood, Orchard, Sapling};

        // A unified address with an Orchard and a Sapling receiver, and no transparent one.
        const SHIELDED: &str = "u1447hfyu2pd04u5tpxzwt383pnvlvkscun86qjaduvpnk34w2j83usfuyd68s5l7h03x6q5hl0dncgl0js73h5wcw8phcurtp6mue5kegek20me0cql39xh666gn0pp2qv8lcdvvgsqwy5ameux6usxuq88ds0wht0kzu75275cg56cw2";
        let unified = default_miner_address(Mainnet, &MinerAddressType::Unified);
        let transparent = default_miner_address(Mainnet, &MinerAddressType::Transparent);

        let start = |flags: &str, address: &str, pools: &[ShieldedPool]| {
            let mut config = ZebradConfig::default();
            config.mining.miner_address = Some(address.parse().unwrap());
            config.mempool.reject_shielded_pools = pools.to_vec();
            <StartCmd as clap::Parser>::try_parse_from(flags.split(' '))
                .unwrap()
                .override_config(config)
        };

        // Sapling is in the config and in the flag.
        let config = start(
            "start --reject-shielded-pool sapling,ironwood",
            unified,
            &[Sapling],
        )
        .expect("the unified address has a transparent receiver");
        let pools = config.mempool.reject_shielded_pools;
        assert!(
            pools.contains(&Sapling) && pools.contains(&Ironwood),
            "{pools:?}"
        );
        assert!(!pools.contains(&Orchard), "{pools:?}");

        // The Orchard receiver can still be paid into Ironwood until the flag rejects it.
        assert!(start("start", SHIELDED, &[Sapling]).is_ok());
        let error = start(
            "start --reject-shielded-pool ironwood",
            SHIELDED,
            &[Sapling],
        )
        .expect_err("no receiver is left");
        let error = format!("{error:?}");
        assert!(error.contains("lists sapling, ironwood, which"), "{error}");

        assert!(start("start", transparent, &[Sapling, Orchard, Ironwood]).is_ok());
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

    /// Startup refuses a miner address whose only receiver is a post-quantum (PQ) receiver on a
    /// network that doesn't schedule NU8, because only a V7 coinbase transaction can pay one. It
    /// accepts the address on a network that schedules NU8.
    #[test]
    fn startup_refuses_a_pq_only_miner_address_without_nu8() {
        use zebra_chain::{
            parameters::{testnet::ConfiguredActivationHeights, Network, NetworkKind},
            transparent::{pq_address, PqScheme},
        };

        let pq_only = |kind| pq_address::encode(kind, PqScheme::BONSAI.to_u8(), &[7; 32]);
        let config = |network: Network, address: String| {
            let mut config = ZebradConfig::default();
            config.mining.miner_address = Some(address.parse().expect("the address parses"));
            config.network.network = network;
            config
        };

        let regtest = |nu8| {
            Network::new_regtest(
                ConfiguredActivationHeights {
                    nu7: Some(1),
                    nu8,
                    ..Default::default()
                }
                .into(),
            )
        };

        let error = super::check_miner_address_receivers(&config(
            regtest(None),
            pq_only(NetworkKind::Regtest),
        ))
        .expect_err("the network doesn't schedule NU8")
        .to_string();
        assert!(error.contains("(ZIP 273)"), "{error}");

        super::check_miner_address_receivers(&config(
            regtest(Some(2)),
            pq_only(NetworkKind::Regtest),
        ))
        .expect("a coinbase pays the PQ receiver from NU8");
    }
}
