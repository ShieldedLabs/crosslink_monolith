//! `zebrad` config-specific shared code for the `zebrad` tests.
//!
//! # Warning
//!
//! Test functions in this file will not be run.
//! This file is only for test library code.

use std::{
    env,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use color_eyre::eyre::Result;
use indexmap::IndexSet;
use tempfile::TempDir;

use zebra_chain::parameters::Network;
use zebra_rpc::config::mining::MinerAddressType;
use zebra_test::command::TestChild;
use zebrad::{
    components::{mempool, sync, tracing, With},
    config::{chain_cache_dir, ZebradConfig},
};

use crate::common::cached_state::DATABASE_FORMAT_CHECK_INTERVAL;

/// Returns a config with:
/// - a Zcash listener on an unused port on IPv4 localhost,
/// - lightwallet_server and STP on free ports of their own,
/// - RPC on an unused port on IPv4 localhost, with cookie auth off,
/// - no initial peers,
/// - an ephemeral state,
/// - the minimum syncer lookahead limit, and
/// - shorter task intervals, to improve test coverage.
///
/// Tests that need live network peers must opt in with [`use_live_peers`].
pub fn default_test_config(net: &Network) -> ZebradConfig {
    const TEST_DURATION: Duration = Duration::from_secs(30);

    let network = zebra_network::Config {
        network: net.clone(),
        // The OS automatically chooses an unused port.
        listen_addr: "127.0.0.1:0".parse().unwrap(),
        initial_mainnet_peers: IndexSet::new(),
        initial_testnet_peers: IndexSet::new(),
        crawl_new_peer_interval: TEST_DURATION,
        // These tests run the legacy network: listening and connecting are what many check.
        legacy_network: true,
        ..zebra_network::Config::default()
    };

    let sync = sync::Config {
        // Avoid downloading unnecessary blocks.
        checkpoint_verify_concurrency_limit: sync::MIN_CHECKPOINT_CONCURRENCY_LIMIT,
        ..sync::Config::default()
    };

    let mempool = mempool::Config {
        eviction_memory_time: TEST_DURATION,
        ..mempool::Config::default()
    };

    let consensus = zebra_consensus::Config::default();

    let force_use_color = env::var("FORCE_USE_COLOR").is_ok();

    let mut tracing = tracing::Config::default();
    tracing.force_use_color = force_use_color;

    let mut state = zebra_state::Config::ephemeral();
    state.debug_validity_check_interval = Some(DATABASE_FORMAT_CHECK_INTERVAL);

    let mut config = ZebradConfig {
        network,
        state,
        sync,
        mempool,
        consensus,
        tracing,
        ..ZebradConfig::default()
    }
    .with(MinerAddressType::Transparent);
    take_own_node_resources(&mut config);
    // A config file without `rpc.listen_addr` loads the built-in 127.0.0.1:8232, which a node
    // running on the same machine may hold, and cookie auth writes to the default cache
    // directory in the user's home. A test node needs neither.
    config.rpc.listen_addr = Some(SocketAddr::from(([127, 0, 0, 1], 0)));
    config.rpc.enable_cookie_auth = false;
    config
}

/// Gives `config` what one node cannot share with another running beside it: a state cache
/// directory and a seed of its own (see `test_node_paths`), as a node locks its seed, and free
/// ports for lightwallet_server and the STP endpoint, which default to ports past the P2P port,
/// 0 in every test. A test that starts another node from a config it has already used calls this
/// again, before that node's own settings.
pub fn take_own_node_resources(config: &mut ZebradConfig) {
    let (cache_dir, seed_file) = test_node_paths();
    config.state.cache_dir = cache_dir;
    config.state.seed_file = Some(seed_file);
    if let Some((grpc, ready)) = zebra_test::net::free_lightwalletd_ports() {
        config.lightwalletd.listen_addr = Some(grpc);
        config.lightwalletd.ready_port = Some(ready);
    }
    config.stp.listen_addr = zebra_test::net::free_stp_addr();
}

/// The state config a node started with `config` runs with: loading appends the chain
/// directory to its cache directory, so a test that opens the node's state, or looks for files
/// it writes there, uses this rather than `config.state`.
pub fn node_state_config(config: &ZebradConfig) -> zebra_state::Config {
    let mut state = config.state.clone();
    state.cache_dir = chain_cache_dir(&config.state.cache_dir);
    state
}

/// Configures `config` to connect to the default DNS seeders for its network.
///
/// Only use this in tests that sync from or connect to live network peers.
pub fn use_live_peers(config: &mut ZebradConfig) {
    let defaults = zebra_network::Config::default();
    config.network.initial_mainnet_peers = defaults.initial_mainnet_peers;
    config.network.initial_testnet_peers = defaults.initial_testnet_peers;
}

/// Returns the default DNS seeders for `network`.
pub fn live_peers(network: &Network) -> IndexSet<String> {
    zebra_network::Config {
        network: network.clone(),
        ..zebra_network::Config::default()
    }
    .initial_peer_hostnames()
}

/// A state cache directory and a seed file of a test node's own, unique to each call, the seed
/// outside the cache. Without them `zebrad` takes the chain's cache and seed in the user's home,
/// which a node running there uses and a test must never touch: it locks that node's seed, and
/// checks an ephemeral node's fresh seed against that node's state. A config cloned for a
/// restart keeps both; a test that sets its own cache directory still sets it.
///
/// Each seed has a directory of its own, as a node keeps its signing image, its lock and its
/// cold key's salt beside the seed. Both directories start empty: a later run whose process
/// reuses this one's id must not find what this run's node left.
fn test_node_paths() -> (PathBuf, PathBuf) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = env::temp_dir().join("zebrad-test-nodes");
    let name = format!("{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let (cache_dir, seed_dir) = (root.join("caches").join(&name), root.join("seeds").join(&name));
    for dir in [&cache_dir, &seed_dir] {
        let _ = std::fs::remove_dir_all(dir);
    }
    std::fs::create_dir_all(&seed_dir).expect("the test seed directory can be made");
    (cache_dir, seed_dir.join("secret.seed"))
}

pub fn persistent_test_config(network: &Network) -> Result<ZebradConfig> {
    let mut config = default_test_config(network);
    config.state.ephemeral = false;
    Ok(config)
}

pub fn external_address_test_config(network: &Network) -> Result<ZebradConfig> {
    let mut config = default_test_config(network);
    config.network.external_addr = Some("127.0.0.1:0".parse()?);
    Ok(config)
}

pub fn testdir() -> Result<TempDir> {
    tempfile::Builder::new()
        .prefix("zebrad_tests")
        .tempdir()
        .map_err(Into::into)
}

/// Get the directory where we have different config files.
pub fn configs_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/configs")
}

/// Given a config file name, return full path to it.
pub fn config_file_full_path(config_file: PathBuf) -> PathBuf {
    let path = configs_dir().join(config_file);
    Path::new(&path).into()
}

/// Returns a `zebrad` config with an OS-assigned RPC port.
///
/// Set `parallel_cpu_threads` to true to auto-configure based on the number of CPU cores.
pub fn os_assigned_rpc_port_config(
    parallel_cpu_threads: bool,
    network: &Network,
) -> Result<ZebradConfig> {
    rpc_port_config(0, parallel_cpu_threads, network)
}

/// Returns a `zebrad` config with the provided RPC port.
///
/// Set `parallel_cpu_threads` to true to auto-configure based on the number of CPU cores.
pub fn rpc_port_config(
    listen_port: u16,
    parallel_cpu_threads: bool,
    network: &Network,
) -> Result<ZebradConfig> {
    let listen_ip = "127.0.0.1".parse().expect("hard-coded IP is valid");
    let zebra_rpc_listener = SocketAddr::new(listen_ip, listen_port);

    // Write a configuration that has the rpc listen_addr option set
    // TODO: split this config into another function?
    let mut config = default_test_config(network);
    config.rpc.listen_addr = Some(zebra_rpc_listener);
    if parallel_cpu_threads {
        // Auto-configure to the number of CPU cores: most users configure this
        config.rpc.parallel_cpu_threads = 0;
    } else {
        // Default config, users who want to detect port conflicts configure this
        config.rpc.parallel_cpu_threads = 1;
    }

    Ok(config)
}

/// Reads a server's bound listen address from a test child's logs.
pub fn read_listen_addr_from_logs(
    child: &mut TestChild<TempDir>,
    expected_msg: &str,
) -> Result<SocketAddr> {
    let line = child.expect_stdout_line_matches(expected_msg)?;
    parse_listen_addr(&line, expected_msg)
}

/// Parses a bound listen address from a matching server startup log line.
pub fn parse_listen_addr(line: &str, expected_msg: &str) -> Result<SocketAddr> {
    let (_, after_msg) = line
        .split_once(expected_msg)
        .ok_or_else(|| color_eyre::eyre::eyre!("missing {expected_msg:?} in {line:?}"))?;
    let address = line
        .split_ascii_whitespace()
        .find_map(|field| field.strip_prefix("addr="))
        .unwrap_or(after_msg)
        .trim_start();
    // The P2P listener's line has no `addr=` field of its own, only its span's request for port 0
    // (`span.0.field.addr=127.0.0.1:0`), so the address is the message's tail, which runs on into
    // its closing quote and the span fields. It ends at the first character no address holds.
    let end = address
        .find(|c: char| !(c.is_ascii_hexdigit() || matches!(c, '.' | ':' | '[' | ']' | '%')))
        .unwrap_or(address.len());
    Ok(address[..end].parse()?)
}

#[cfg(test)]
mod tests {
    use super::parse_listen_addr;

    /// The P2P listener's log line names the bound address only in its message, followed by the
    /// closing quote and the span's fields, one of which is the configured `addr=` with port 0.
    #[test]
    fn listen_addr_parses_from_the_p2p_listener_line() {
        let line = r#"ts=2026-12-24T14:19:30.587Z level=INFO event=tracing.message target=zebra_network::peer_set::initialize message="Opened Zcash protocol endpoint at 127.0.0.1:56218" span.0.name=open_listener span.0.field.addr=127.0.0.1:0"#;
        let addr = parse_listen_addr(line, "Opened Zcash protocol endpoint at ").expect("an address");
        assert_eq!(addr.to_string(), "127.0.0.1:56218");
    }

    /// As `listen_addr_parses_from_the_p2p_listener_line`, for the RPC listener's line, which
    /// carries the bound address in an `addr=` field too, for an IPv6 address, and for a caller
    /// whose expected message stops before the space.
    #[test]
    fn listen_addr_parses_from_the_p2p_listener_line_control() {
        let line = r#"ts=2026-12-24T14:19:30.887Z level=INFO event=rpc.listening target=zebra_rpc::server message="Opened RPC endpoint at 127.0.0.1:56239" addr=127.0.0.1:56239"#;
        let addr = parse_listen_addr(line, "Opened RPC endpoint at ").expect("an address");
        assert_eq!(addr.to_string(), "127.0.0.1:56239");
        let line = r#"message="Opened Zcash protocol endpoint at [::1]:18344" span.0.field.addr=[::1]:0"#;
        let addr = parse_listen_addr(line, "Opened Zcash protocol endpoint at ").expect("an address");
        assert_eq!(addr.to_string(), "[::1]:18344");
        let addr = parse_listen_addr(line, "Opened Zcash protocol endpoint at").expect("an address");
        assert_eq!(addr.to_string(), "[::1]:18344");
    }
}
