//! Test-format-based tests

#![cfg(test)]

#[path = "crosslink/native_repair.rs"]
mod native_repair;

use chrono::{DateTime, Utc};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};

use zcash_keys::address::Address;
use zcash_primitives::bft::{BftHeight, BftHeight64, BlockHeight64, VoteNamespace};
use zcash_primitives::transaction::TxId;
use zebra_chain::{
    block::{
        fat_pointer_history::{History, Layer, Leaf},
        merkle, Block, TFC, TFCAndFatPointerToIt,
        Certificate, FatPointerToTFC, PROTOTYPE_PARAMETERS, PubKeyID,
        Hash as BlockHash, Header as BlockHeader, Height as BlockHeight,
    },
    fmt::HexDebug,
    history_tree::HistoryTree,
    orchard,
    parameters::{Network, NetworkUpgrade},
    sapling,
    serialization::*,
    transaction::{IronwoodCoin, IronwoodCoins, LockTime, Transaction},
    work::{self, difficulty::CompactDifficulty},
};
use zebrad::crosslink::test_format::*;
use zebra_state::crosslink::*;
use zebra_state::new_network::bft::TFC_VERSION;
use zebrad::application::CROSSLINK_TEST_CONFIG_OVERRIDE;
use zebrad::config::ZebradConfig;

macro_rules! function_name {
    () => {{
        fn f() {}
        fn type_name_of<T>(_: T) -> &'static str {
            std::any::type_name::<T>()
        }
        let name = type_name_of(f);
        name.strip_suffix("::f")
            .unwrap()
            .split("::")
            .last()
            .unwrap()
    }};
}

/// Set the global state TEST_NAME
pub fn set_test_name(name: &'static str) {
    // Every test body calls this first, before building any blocks, so the time from here to
    // `test_start` is the scenario's setup.
    // Scenario construction uses Rayon before Zebrad starts. Initialize the shared pool with
    // the same stack size as the node so large imported signing images do not run on Rayon's
    // default small stacks in node-backed tests.
    static CPU_POOL: std::sync::Once = std::sync::Once::new();
    CPU_POOL.call_once(|| {
        let pool = rayon::ThreadPoolBuilder::new()
            .thread_name(|thread_index| format!("rayon {thread_index}"))
            .stack_size(16 * 1024 * 1024)
            .build_global();
        if let Err(error) = pool {
            assert!(
                std::error::Error::source(&error).is_none(),
                "could not initialize test Rayon pool: {error}"
            );
        }
    });
    zebrad::crosslink::test_timing::mark_setup_begin();
    *zebrad::crosslink::TEST_NAME.lock().unwrap() = name;
}

/// Crosslink Test entrypoint
pub fn test_start() {
    start_with_slashfork(None);
}

fn start_with_slashfork(rule: Option<zebra_chain::parameters::SlashForkConfig>) {
    zebrad::crosslink::test_timing::mark_boot_begin();
    // init globals
    {
        // Consensus parameters are fixed when the network is built, so they are read from the test
        // file here, before the node boots.
        let bytes = match zebrad::crosslink::test_format::test_life_dir() {
            // A life runs the input its driver ran, not the one the test function built again:
            // a generator draws a fresh seed in each process, and its input would resume at the
            // driver's instruction on the driver's state.
            Some(dir) => {
                let path = dir.join(zebrad::crosslink::test_format::TEST_LIFE_INPUT_FILE);
                let bytes = std::fs::read(&path).unwrap_or_else(|err| panic!("{} reads: {err}", path.display()));
                *zebrad::crosslink::TEST_INSTR_PATH.lock().unwrap() = None;
                *zebrad::crosslink::TEST_INSTR_BYTES.lock().unwrap() = bytes.clone();
                bytes
            }
            None => {
                let path = zebrad::crosslink::TEST_INSTR_PATH.lock().unwrap().clone();
                match path {
                    Some(path) => std::fs::read(path).unwrap_or_default(),
                    None => zebrad::crosslink::TEST_INSTR_BYTES.lock().unwrap().clone(),
                }
            }
        };
        if zebrad::crosslink::test_format::bytes_restart(&bytes) && zebrad::crosslink::test_format::test_life_dir().is_none() {
            run_lives(&bytes);
        }
        let crosslink = crosslink_parameters_for_test(&bytes);
        zebrad::crosslink::test_format::resume_life_clock();
        // A life after a RESTART that carried a node config runs with it instead of the file's.
        let node_config = zebrad::crosslink::test_format::test_life_dir()
            .and_then(|dir| zebrad::crosslink::test_format::read_life_carry(&dir).node_config)
            .unwrap_or_else(|| node_config_for_test(&bytes));
        *CROSSLINK_TEST_CONFIG_OVERRIDE.lock().unwrap() = {
            let mut base = ZebradConfig::default();
            base.network.network = test_network(&crosslink, &node_config);
            if !node_config.is_empty() {
                let file: ZebradConfig = toml::from_str(&node_config).expect("a test file's node config parses as zebrad.toml");
                base.state.slashforks = file.state.slashforks;
                base.state.disable_shipped_slashforks = file.state.disable_shipped_slashforks;
                base.state.network_checkpoint = file.state.network_checkpoint;
                base.state.bft_payload_mode = file.state.bft_payload_mode;
            }
            // Runs a scenario with the node sending its proposals in another tenderlink payload mode, as
            // `state.bft_payload_mode` takes it, e.g. "outlined" or "merkle:102400". Synthetic peers
            // still send their proposals inline (`tenderlink::engine::runtime::proposal_packet`), so
            // no scenario has the node receive an outlined or Merkle proposal.
            if let Ok(mode) = std::env::var("CROSSLINK_TEST_PAYLOAD_MODE") {
                base.state.bft_payload_mode = mode;
            }
            base.state.slashforks.extend(rule);
            // As ZebradConfig::load does, which this config skips.
            base.resolve_slashforks();
            base.state.ephemeral = true;
            // Each test node takes free ports for lightwallet_server and STP: their defaults, past
            // the P2P port, are the same in every test.
            if let Some((grpc, ready)) = zebra_test::net::free_lightwalletd_ports() {
                base.lightwalletd.listen_addr = Some(grpc);
                base.lightwalletd.ready_port = Some(ready);
            }
            base.stp.listen_addr = zebra_test::net::free_stp_addr().or(base.stp.listen_addr);
            // Never read or create the operator's real wallet seed from a test node.
            let seed_root = zebrad::crosslink::test_life_dir().unwrap_or_else(|| {
                tempfile::Builder::new().prefix("crosslink-test-identity-").tempdir().unwrap().keep()
            });
            let seed_file = seed_root.join("identity/secret.seed");
            // A finalizer identity the test knows, so a scenario can bond to the node and the BFT
            // instructions can find it on the roster.
            let observer = *zebrad::crosslink::TEST_NAME.lock().unwrap() == "crosslink_branch_feedback_observer";
            let observer_seed = synthetic_finalizer_seed(0);
            let secret = zebrad::crosslink::test_finalizer_secret(if observer {
                observer_seed.as_bytes()
            } else {
                native_repair::observer_seed().unwrap_or(zebrad::crosslink::TEST_NODE_FINALIZER_SEED.as_bytes())
            });
            if !seed_file.exists() {
                std::fs::create_dir_all(seed_file.parent().unwrap()).unwrap();
                std::fs::write(&seed_file, secret).unwrap();
            }
            base.state.seed_file = Some(seed_file);
            // The counter the test data keeps for this secret, which the node would otherwise grind for.
            base.state.explicit_bft_intent_counter =
                zebrad::crosslink::test_format::fixture_intent_counter(&secret, base.network.network.genesis_hash().0);
            base.state.cache_dir = seed_root.join("state");
            if let Some((address, directory)) = TEST_HTTP_RPC_CONFIG.lock().unwrap().clone() {
                base.rpc.listen_addr = Some(address);
                base.rpc.cookie_dir = directory;
                base.rpc.enable_cookie_auth = true;
            }
            if let Some(dir) = zebrad::crosslink::test_format::test_life_dir() {
                // A restarting test's lives share one state, and the node keeps one identity, as
                // across a restart.
                base.state.ephemeral = false;
                base.state.cache_dir = dir.join("state");
                base.state.network_identity_seed_string = Some("crosslink test node".to_string());
                // Every non-finalized block is backed up as it commits, not every 5 s, so a restart
                // keeps all of them, the same in every run.
                base.state.should_backup_non_finalized_state = true;
                base.state.debug_skip_non_finalized_state_backup_task = true;
                watch_the_driver();
            }
            if let Some(port) = *TEST_NATIVE_STP_PORT.lock().unwrap() {
                base.state.network_local_port = port;
                base.state.network_bind_ip = Some(std::net::Ipv6Addr::LOCALHOST.into());
                base.state.network_identity_seed_string = Some(TEST_NATIVE_STP_SEED.to_string());
            }
            native_repair::configure(&mut base);
            // getblocktemplate refuses to build a coinbase without one (LOAD_POW from the template). The
            // test miner's key, so scenarios can spend what the node's templates pay out.
            base.mining.miner_address = Some(
                TestKey::new(b"crosslink test miner")
                    .address()
                    .encode(&base.network.network)
                    .parse()
                    .expect("an encoded address parses"),
            );

            Some(std::sync::Arc::new(base))
        };
        *zebrad::crosslink::TEST_MODE.lock().unwrap() = true;
        *zebrad::crosslink::TEST_CHECK_ASSERT.lock().unwrap() = 0;
        *zebrad::crosslink::TEST_SHUTDOWN_FN.lock().unwrap() = || {
            zebrad::crosslink::dump_test_instrs();
            // APPLICATION.shutdown(abscissa_core::Shutdown::Graceful);
            std::process::exit(*zebrad::crosslink::TEST_FAILED.lock().unwrap());
        }
    }

    use zebrad::application::{ZebradApp, APPLICATION};

    // boot
    let os_args: Vec<_> = std::env::args_os().collect();
    // panic!("OS args: {:?}", os_args);
    let args: Vec<std::ffi::OsString> = vec![
        os_args[0].clone(),
        zebrad::commands::EntryPoint::default_cmd_as_str().into(),
    ];
    // println!("args: {:?}", args);

    // Mirrors `zebrad::application::boot`.
    zebrad::application::run_node(move || ZebradApp::run_command(&APPLICATION, args));
}

/// The harness parameters with the prototype's from-chain bootstrap instead of `Supplied`, for
/// the one test that exercises the bootstrap gate. Sigma stays the harness's pinned value, since
/// the scenes are built for it (see `HARNESS_PARAMETERS`).
const BOOTSTRAP_HARNESS_PARAMETERS: zcash_primitives::bft::ZcashCrosslinkParameters =
    zcash_primitives::bft::ZcashCrosslinkParameters {
        bootstrap: PROTOTYPE_PARAMETERS.bootstrap,
        finality_wait: PROTOTYPE_PARAMETERS.finality_wait,
        ..HARNESS_PARAMETERS
    };

/// The directory a restarting test's driver runs its lives in, when the caller names one; a new
/// directory in the temp directory otherwise.
const TEST_LIVES_DIR_ENV: &str = "CROSSLINK_TEST_LIVES_DIR";

/// Runs a test file with a RESTART as lives (see `test_format`'s # Restarts): this test again, in
/// a new process for each life, on one directory, until a life ends other than at a RESTART, whose
/// exit code is the test's. With CROSSLINK_FUZZ_COVERAGE, each life writes its own edges and the
/// test's are all of them; an aborting life writes them just before it aborts (TEST_BEFORE_ABORT).
fn run_lives(bytes: &[u8]) -> ! {
    use zebrad::crosslink::test_format::{read_life_carry, TEST_LIFE_DIR_ENV};
    // The fuzzer names the directory, so it can delete one whose driver it killed.
    let dir = std::env::var_os(TEST_LIVES_DIR_ENV).map(PathBuf::from).unwrap_or_else(|| {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_nanos());
        std::env::temp_dir().join(format!("crosslink-lives-{}-{nanos}", std::process::id()))
    });
    std::fs::create_dir_all(&dir).expect("the lives directory creates");
    let input = dir.join(zebrad::crosslink::test_format::TEST_LIFE_INPUT_FILE);
    std::fs::write(&input, bytes).unwrap_or_else(|err| panic!("{} writes: {err}", input.display()));
    let exe = std::env::current_exe().expect("the test binary path");
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let coverage = std::env::var_os("CROSSLINK_FUZZ_COVERAGE").map(PathBuf::from);
    let mut edges = std::collections::BTreeSet::new();
    let code = loop {
        let restarts = read_life_carry(&dir).restarts;
        let mut life = std::process::Command::new(&exe);
        life.args(&args).env(TEST_LIFE_DIR_ENV, &dir);
        let life_coverage = coverage.as_ref().map(|path| path.with_extension(format!("life{restarts}")));
        if let Some(path) = &life_coverage {
            life.env("CROSSLINK_FUZZ_COVERAGE", path);
        }
        let status = life.status().expect("a life of the test runs");
        if let Some(path) = &life_coverage {
            let bytes = std::fs::read(path).unwrap_or_default();
            edges.extend(bytes.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])));
            let _ = std::fs::remove_file(path);
        }
        let carry = read_life_carry(&dir);
        if carry.restarts > restarts {
            if carry.wipe_state {
                std::fs::remove_dir_all(dir.join("state")).expect("the state deletes");
            }
            if carry.drop_signing_image {
                // Beside the seed test_start gives a life. Neither file exists if the node never
                // signed, which leaves the next life as the deletion would.
                use zebra_state::new_network::signing_image::{image_path_for_seed, JOURNAL_FILE_NAME};
                let image = image_path_for_seed(&dir.join("identity/secret.seed"));
                for path in [image.with_file_name(JOURNAL_FILE_NAME), image] {
                    if let Err(err) = std::fs::remove_file(&path) {
                        assert_eq!(err.kind(), std::io::ErrorKind::NotFound, "{} deletes", path.display());
                    }
                }
            }
            if let Some(height) = carry.lose_from {
                lose_backed_up_blocks(&dir.join("state"), height);
            }
            continue;
        }
        break status.code().unwrap_or(101);
    };
    if let Some(path) = &coverage {
        let bytes: Vec<u8> = edges.iter().flat_map(|edge| edge.to_le_bytes()).collect();
        let _ = std::fs::write(path, bytes);
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::process::exit(code);
}

/// Deletes the non-finalized backup's blocks at `from` and above, under the state directory `state`,
/// so the next life comes back without them. A backup file is named by its block's hash and holds
/// the block after 9 bytes (a deferred pool amount and a payout flag; see zebra-state's backup).
fn lose_backed_up_blocks(state: &std::path::Path, from: u32) {
    fn walk(dir: &std::path::Path, from: u32) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, from);
                continue;
            }
            let named_by_hash = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.len() == 64 && n.bytes().all(|b| b.is_ascii_hexdigit()));
            let in_backup = path.components().any(|c| c.as_os_str() == "non_finalized_state");
            if !named_by_hash || !in_backup {
                continue;
            }
            let height = std::fs::read(&path)
                .ok()
                .and_then(|bytes| Block::zcash_deserialize_with_signatures(bytes.get(9..)?).ok())
                .and_then(|block| block.coinbase_height());
            if height.is_some_and(|height| height.0 >= from) {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    walk(state, from);
}

/// In a life of a restarting test, ends this process if its driver goes: a fuzz campaign that gives
/// up on an input kills the driver, and the life would otherwise run on with the node.
fn watch_the_driver() {
    #[cfg(unix)]
    {
        let driver = std::os::unix::process::parent_id();
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if std::os::unix::process::parent_id() != driver {
                std::process::exit(101);
            }
        });
    }
}

/// Run a Crosslink Test from a dynamic byte array.
pub fn test_bytes(bytes: Vec<u8>) {
    *zebrad::crosslink::TEST_INSTR_BYTES.lock().unwrap() = bytes;
    test_start();
}

/// Run a Crosslink Test from a file path.
pub fn test_path(path: PathBuf) {
    *zebrad::crosslink::TEST_INSTR_PATH.lock().unwrap() = Some(path);
    test_start();
}

const REGTEST_BLOCK_BYTES: &[&[u8]] = &[
    //                                                                     i   h
    include_bytes!("../../crosslink-test-data/test_pow_block_0.bin"), //   0,  1: 02a610...
    include_bytes!("../../crosslink-test-data/test_pow_block_1.bin"), //   1,  2: 02d711...
    include_bytes!("../../crosslink-test-data/test_pow_block_2.bin"), //   2,  fork 3: 098207...
    include_bytes!("../../crosslink-test-data/test_pow_block_3.bin"), //   3,  3: 0032241...
    include_bytes!("../../crosslink-test-data/test_pow_block_4.bin"), //   4,  4: 0247f1a...
    include_bytes!("../../crosslink-test-data/test_pow_block_6.bin"), //   5,  5: 0ab3a5d8...
    include_bytes!("../../crosslink-test-data/test_pow_block_7.bin"), //   6,  6
    include_bytes!("../../crosslink-test-data/test_pow_block_9.bin"), //   7,  7
    include_bytes!("../../crosslink-test-data/test_pow_block_10.bin"), //  8,  8
    include_bytes!("../../crosslink-test-data/test_pow_block_12.bin"), //  9,  9
    include_bytes!("../../crosslink-test-data/test_pow_block_13.bin"), // 10, 10
    include_bytes!("../../crosslink-test-data/test_pow_block_14.bin"), // 11, 11
    include_bytes!("../../crosslink-test-data/test_pow_block_15.bin"), // 12, 12
    include_bytes!("../../crosslink-test-data/test_pow_block_17.bin"), // 13, 13
    include_bytes!("../../crosslink-test-data/test_pow_block_18.bin"), // 14, 14
    include_bytes!("../../crosslink-test-data/test_pow_block_19.bin"), // 15, 15
    include_bytes!("../../crosslink-test-data/test_pow_block_21.bin"), // 16, 16
    include_bytes!("../../crosslink-test-data/test_pow_block_22.bin"), // 17, 17
    include_bytes!("../../crosslink-test-data/test_pow_block_23.bin"), // 18, 18
    include_bytes!("../../crosslink-test-data/test_pow_block_25.bin"), // 19, 19
    include_bytes!("../../crosslink-test-data/test_pow_block_26.bin"), // 20, 20
    include_bytes!("../../crosslink-test-data/test_pow_block_28.bin"), // 21, 21
    include_bytes!("../../crosslink-test-data/test_pow_block_29.bin"), // 22, 22
];
const REGTEST_BLOCK_BYTES_N: usize = REGTEST_BLOCK_BYTES.len();

#[allow(dead_code)]
fn regtest_block_hashes() -> [BlockHash; REGTEST_BLOCK_BYTES_N] {
    let mut hashes = [BlockHash([0; 32]); REGTEST_BLOCK_BYTES_N];
    for i in 0..REGTEST_BLOCK_BYTES_N {
        // ALT: BlockHeader::
        hashes[i] = Block::zcash_deserialize_with_signatures(REGTEST_BLOCK_BYTES[i])
            .unwrap()
            .hash();
    }
    hashes
}

const REGTEST_POS_BLOCK_BYTES: &[&[u8]] = &[
    include_bytes!("../../crosslink-test-data/test_pos_block_5.bin"),
    include_bytes!("../../crosslink-test-data/test_pos_block_8.bin"),
    include_bytes!("../../crosslink-test-data/test_pos_block_11.bin"),
    include_bytes!("../../crosslink-test-data/test_pos_block_16.bin"),
    include_bytes!("../../crosslink-test-data/test_pos_block_20.bin"),
    include_bytes!("../../crosslink-test-data/test_pos_block_24.bin"),
    include_bytes!("../../crosslink-test-data/test_pos_block_27.bin"),
];

const REGTEST_POW_IDX_FINALIZED_BY_POS_BLOCK: &[usize] = &[1, 4, 6, 10, 13, 16, 18];

/// Filename index of each block in `REGTEST_BLOCK_BYTES` / `REGTEST_POS_BLOCK_BYTES`. The two
/// sets interleave as one 0..29 sequence, so the numbering only makes sense together.
const POW_FILE_IDX: [usize; REGTEST_BLOCK_BYTES_N] = [
    0, 1, 2, 3, 4, 6, 7, 9, 10, 12, 13, 14, 15, 17, 18, 19, 21, 22, 23, 25, 26, 28, 29,
];
const POS_FILE_IDX: [usize; 7] = [5, 8, 11, 16, 20, 24, 27];

/// The regtest network a scenario's node runs, for building that scenario's blocks. Consensus
/// rules that depend on the Crosslink parameters must see the same ones on both sides: the staking
/// share of the coinbase, for one, starts at the bootstrap activation height, or at the
/// Crosslink upgrade's when BFT is supplied.
fn regtest_network(params: &zcash_primitives::bft::ZcashCrosslinkParameters) -> Network {
    test_network(params, "")
}

/// The harness network's upgrade heights: every Zcash upgrade through NU8 at height 1, and Crosslink
/// where `params` starts it, or at height 1 when BFT is supplied.
fn harness_heights(params: &zcash_primitives::bft::ZcashCrosslinkParameters) -> zebra_chain::parameters::testnet::ConfiguredActivationHeights {
    zebra_chain::parameters::testnet::ConfiguredActivationHeights {
        nu8: Some(1),
        crosslink: Some(params.bootstrap.activation_height().unwrap_or(1).max(1)),
        ..Default::default()
    }
}

/// The network a test file's node runs: regtest with the file's Crosslink parameters, and the
/// file's `[network]` parameters (activation heights, funding streams, lockbox payouts,
/// checkpoints, unshielded coinbase spends) when its node config sets any. test_start and
/// scenarios building blocks for that node both call this, so the two cannot drift.
fn test_network(params: &zcash_primitives::bft::ZcashCrosslinkParameters, node_config: &str) -> Network {
    use zebra_chain::parameters::testnet::RegtestParameters;

    let default = || {
        Network::new_regtest(RegtestParameters {
            activation_heights: harness_heights(params),
            crosslink: Some(*params),
            ..Default::default()
        })
    };
    if node_config.is_empty() {
        return default();
    }
    // Parsed as the node parses it, so a bad file fails with zebrad's own message.
    let file: ZebradConfig = toml::from_str(node_config).expect("a test file's node config parses as zebrad.toml");
    assert!(file.network.network.is_regtest(), "test files configure a regtest network, not {}", file.network.network);

    // A config can't carry the harness's Crosslink parameters (it can't express supplied BFT), so
    // the network is built again with the file's own on top. The configured values are read from
    // the file, not from the network zebra built: building keeps one upgrade per activation
    // height, so a built network reads back with different heights for upgrades that shared one.
    // This mirrors zebra-network's build_regtest_params, for both ways a config names regtest.
    let value: toml::Value = toml::from_str(node_config).expect("a test file's node config parses as TOML");
    let section = value.get("network");
    let configured = section
        .and_then(|network| network.get("network"))
        .and_then(|network| network.get("params"))
        .or_else(|| section.and_then(|network| network.get("testnet_parameters")));
    let Some(configured) = configured else {
        return default();
    };
    fn field<T: serde::de::DeserializeOwned>(table: &toml::Value, name: &str) -> Option<T> {
        let value = table.get(name)?.clone();
        Some(value.try_into().unwrap_or_else(|err| panic!("node config network parameter {name}: {err}")))
    }
    let mut funding_streams: Vec<zebra_chain::parameters::testnet::ConfiguredFundingStreams> =
        field(configured, "funding_streams").unwrap_or_default();
    if let Some(post_nu6) = field(configured, "post_nu6_funding_streams") {
        funding_streams.insert(0, post_nu6);
    }
    if let Some(pre_nu6) = field(configured, "pre_nu6_funding_streams") {
        funding_streams.insert(0, pre_nu6);
    }
    Network::new_regtest(RegtestParameters {
        activation_heights: field(configured, "activation_heights").unwrap_or_default(),
        funding_streams: Some(funding_streams),
        lockbox_disbursements: field(configured, "lockbox_disbursements"),
        checkpoints: field(configured, "checkpoints"),
        extend_funding_stream_addresses_as_required: field(configured, "extend_funding_stream_addresses_as_required"),
        should_allow_unshielded_coinbase_spends: field(configured, "should_allow_unshielded_coinbase_spends"),
        crosslink: Some(*params),
        initial_nsm_value_balance: field(configured, "initial_nsm_value_balance"),
        nsm_reissuance_height: field(configured, "nsm_reissuance_height"),
    })
}

/// A node config fragment configuring regtest with these activation heights, for
/// TF::new_with_node_config. Written from the configured heights: serializing a built network
/// would fold upgrades that share a height (see test_network).
fn node_config_with_activation_heights(heights: zebra_chain::parameters::testnet::ConfiguredActivationHeights) -> String {
    let mut params = toml::map::Map::new();
    params.insert("activation_heights".to_string(), toml::Value::try_from(heights).expect("activation heights serialize"));
    let mut network = toml::map::Map::new();
    network.insert("params".to_string(), toml::Value::Table(params));
    let mut section = toml::map::Map::new();
    section.insert("network".to_string(), toml::Value::Table(network));
    let mut config = toml::map::Map::new();
    config.insert("network".to_string(), toml::Value::Table(section));
    toml::to_string(&config).expect("a TOML table serializes")
}

/// A test file's node config reaches the node unchanged: the network rebuilt from it under the
/// file's Crosslink parameters is the network the config described. Needs no node.
#[test]
fn test_format_node_config_round_trips_the_network() {
    use zebra_chain::parameters::testnet::{ConfiguredActivationHeights, RegtestParameters};

    let plain = test_network(&HARNESS_PARAMETERS, "");
    // A config has to say where BFT bootstraps from when it names Crosslink's height. The harness
    // supplies BFT, which a config cannot say; a bootstrap at 0 activates Crosslink at height 1 too.
    // Off the prototype's heights, the offsets must differ by more than the reorg limit.
    let same = node_config_with_activation_heights(harness_heights(&HARNESS_PARAMETERS))
        + "\n[network.network.params.crosslink]\nbootstrap_activation_height = 0\n"
        + "bootstrap_roster_offset = 150\nbootstrap_finality_offset = 1151\n";
    assert_eq!(test_network(&HARNESS_PARAMETERS, &same), plain);

    let heights = ConfiguredActivationHeights { nu6: Some(1), nu6_3: Some(10), ..Default::default() };
    let later_upgrade = Network::new_regtest(RegtestParameters {
        activation_heights: heights,
        crosslink: Some(HARNESS_PARAMETERS),
        ..Default::default()
    });
    assert_ne!(later_upgrade, plain);
    let node_config = node_config_with_activation_heights(heights);
    assert_eq!(test_network(&HARNESS_PARAMETERS, &node_config), later_upgrade);

    let bytes = TF::new_with_node_config(&HARNESS_PARAMETERS, &node_config).write_to_bytes();
    assert_eq!(node_config_for_test(&bytes), node_config);
    assert_eq!(crosslink_parameters_for_test(&bytes), HARNESS_PARAMETERS);
}

/// Regtest with NU6.3 at this height, and NU6.2 below it.
fn nu6_3_at(activation: u32) -> String {
    node_config_with_activation_heights(zebra_chain::parameters::testnet::ConfiguredActivationHeights {
        nu6_2: Some(1),
        nu6_3: Some(activation),
        ..Default::default()
    })
}

/// A test file moves a network upgrade, and the node runs with the moved height: NU6.3 at height 4.
/// The node shows it took effect at exactly that height: a block there built for a schedule that has
/// it later, whose coinbase is still the older upgrade's, is refused, and one built for the moved
/// schedule is accepted, as is the node's own next block.
#[test]
fn crosslink_upgrade_height_set_by_the_test_file() {
    set_test_name(function_name!());
    let params = HARNESS_PARAMETERS;
    let activation = 4;
    let node_config = nu6_3_at(activation);
    let mut tf = TF::new_with_node_config(&params, &node_config);

    let network = test_network(&params, &node_config);
    let later_schedule = test_network(&params, &nu6_3_at(1000));
    assert_eq!(NetworkUpgrade::current(&network, BlockHeight(activation - 1)), NetworkUpgrade::Nu6_2);
    assert_eq!(NetworkUpgrade::current(&network, BlockHeight(activation)), NetworkUpgrade::Nu6_3);
    assert_eq!(NetworkUpgrade::current(&later_schedule, BlockHeight(activation)), NetworkUpgrade::Nu6_2);

    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    for _ in 2..activation {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }

    // The same chain, continued by a generator that thinks the upgrade is still far off.
    let mut later_gen = gen.clone();
    later_gen.network = later_schedule;
    tf.push_instr_load_pow(&later_gen.next_block(&miner), SHOULD_FAIL);

    let first_after = gen.next_block(&miner);
    tf.push_instr_load_pow(&first_after, 0);
    tf.push_instr_expect_pow_tip(&first_after.hash(), 0);
    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_pow_chain_length(activation as usize + 2, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// The node and the network for a fat pointer binding scenario.
fn fat_pointer_binding_node() -> (TF, Network) {
    (TF::new(&HARNESS_PARAMETERS), regtest_network(&HARNESS_PARAMETERS))
}

/// On the bonded roster, loads six blocks and two TFCs over them, bft0 finalizing pow[0] and
/// bft1 finalizing pow[1], and builds pow[6] citing bft1: the honest block. Then one copy of it
/// with the pointer changed and the commitment left as it was: bft0 cited in place of bft1. The
/// copy is a valid block apart from the commitment.
///
/// bft0 is the BFT genesis, which the bootstrap decides with an empty certificate; bft1 carries a
/// certificate SUPPLIED_FINALIZER signs. Both are certificates the node admits, so the copy
/// passes the certificate check and fails only the commitment. A pointer with a changed height
/// byte or signer list is not a variant this scene offers: the certificate check would refuse
/// it as well, so its refusal would prove nothing about the binding. Changed signer lists
/// are covered by `crosslink_fat_pointer_binding_covers_the_signers`.
fn fat_pointer_binding_scene(tf: &mut TF, network: Network) -> (Arc<Block>, Vec<Arc<Block>>) {
    let (mut gen, miner, pow) = bonded_six_blocks(tf, network);
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft0 = next_signed_pos_at_round(pos_h, fat_ptr, &pow[1..4], 0);
    push_decided_pos(tf, &bft0, 0);
    let bft1 = next_signed_pos_at_round(pos_h, fat_ptr, &pow[2..5], 0);
    push_decided_pos(tf, &bft1, 0);

    gen.next_block(&miner);
    let honest = point_tip_at_bft(&mut gen, &bft1.0.fat_ptr);
    assert_ne!(honest.fat_pointer_to_tfc, FatPointerToTFC::null());

    let with_pointer = |pointer: FatPointerToTFC| {
        Arc::new(Block {
            fat_pointer_to_tfc: pointer,
            ..honest.as_ref().clone()
        })
    };
    let tampered = vec![with_pointer(bft0.0.fat_ptr.clone())];
    (honest, tampered)
}

/// The block commitment binds the fat pointer, so a block whose pointer
/// was changed after its commitment was computed is refused. Here the pointer names another
/// admissible TFC, bft0 in place of bft1, so the copy passes the certificate check and every
/// other rule and fails only the commitment. The copy has the honest block's hash, which leaves
/// out the pointer (#417). The honest block then commits, and once the node holds it the chain
/// neither grows nor moves for the copy.
#[test]
fn crosslink_fat_pointer_changed_after_the_commitment_is_refused() {
    set_test_name(function_name!());
    let (mut tf, network) = fat_pointer_binding_node();
    let (honest, tampered) = fat_pointer_binding_scene(&mut tf, network);

    for block in &tampered {
        assert_ne!(block.fat_pointer_to_tfc, honest.fat_pointer_to_tfc);
        assert_eq!(block.hash(), honest.hash());
        tf.push_instr_load_pow(block, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason("InvalidChainHistoryBlockTxAuthCommitment", 0);
        tf.push_instr_expect_pow_chain_length(7 + BONDED_SHIFT, 0);
    }
    tf.push_instr_load_pow(&honest, 0);
    tf.push_instr_expect_pow_chain_length(8 + BONDED_SHIFT, 0);
    tf.push_instr_expect_pow_tip(&honest.hash(), 0);
    for block in &tampered {
        tf.push_instr_load_pow(block, ANY_OUTCOME);
        tf.push_instr_expect_pow_chain_length(8 + BONDED_SHIFT, 0);
        tf.push_instr_expect_pow_tip(&honest.hash(), 0);
    }
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// A copy of a valid block with a swapped pointer is refused before its transactions are
/// verified (#303): the reason names the sync loop's `commitment` phase, which a commit failure
/// does not. The copies arrive first, one citing a TFC the node does not know, and the
/// honest block still commits.
#[test]
fn crosslink_fat_pointer_changed_after_the_commitment_is_refused_before_transaction_verification() {
    // The sync loop's "commitment" phase, then the error the commit step would also give.
    const EARLY_COMMITMENT_REFUSAL: &str = "commitment: InvalidBlockCommitment(InvalidChainHistoryBlockTxAuthCommitment";
    set_test_name(function_name!());
    let (mut tf, network) = fat_pointer_binding_node();
    let (honest, mut copies) = fat_pointer_binding_scene(&mut tf, network);

    let mut unknown = copies[0].fat_pointer_to_tfc.clone();
    unknown.vote_for_block_without_finalizer_public_key[0] ^= 1;
    copies.push(Arc::new(Block {
        fat_pointer_to_tfc: unknown,
        ..honest.as_ref().clone()
    }));

    for block in &copies {
        tf.push_instr_load_pow(block, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason(EARLY_COMMITMENT_REFUSAL, 0);
        tf.push_instr_expect_pow_chain_length(7 + BONDED_SHIFT, 0);
    }
    tf.push_instr_load_pow(&honest, 0);
    tf.push_instr_expect_pow_chain_length(8 + BONDED_SHIFT, 0);
    tf.push_instr_expect_pow_tip(&honest.hash(), 0);
    // The node now holds a block with this hash, so a copy changes nothing.
    for block in &copies {
        tf.push_instr_load_pow(block, ANY_OUTCOME);
        tf.push_instr_expect_pow_chain_length(8 + BONDED_SHIFT, 0);
        tf.push_instr_expect_pow_tip(&honest.hash(), 0);
    }
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// A block's hash leaves out its fat pointer (#417), so a copy with a swapped pointer has the
/// honest block's hash. A peer's copy is still refused, and the honest block commits when another
/// peer serves it.
#[test]
fn crosslink_fat_pointer_changed_after_the_commitment_keeps_the_block_hash() {
    const EARLY_COMMITMENT_REFUSAL: &str = "commitment: InvalidBlockCommitment(InvalidChainHistoryBlockTxAuthCommitment";

    set_test_name(function_name!());
    let (mut tf, network) = fat_pointer_binding_node();
    let (honest, copies) = fat_pointer_binding_scene(&mut tf, network);

    for copy in &copies {
        assert_ne!(copy.fat_pointer_to_tfc, honest.fat_pointer_to_tfc);
        assert_eq!(copy.hash(), honest.hash());
        tf.push_instr_recv_pow(copy, 0, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason(EARLY_COMMITMENT_REFUSAL, 0);
        tf.push_instr_expect_pow_chain_length(7 + BONDED_SHIFT, 0);
    }
    tf.push_instr_recv_pow(&honest, 1, 0);
    tf.push_instr_expect_pow_chain_length(8 + BONDED_SHIFT, 0);
    tf.push_instr_expect_pow_tip(&honest.hash(), 0);

    // The node now holds a block with this hash, so a copy changes nothing.
    for copy in &copies {
        tf.push_instr_load_pow(copy, ANY_OUTCOME);
        tf.push_instr_expect_pow_chain_length(8 + BONDED_SHIFT, 0);
        tf.push_instr_expect_pow_tip(&honest.hash(), 0);
    }
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// The start of a scene on the bonded roster: `bonded_start`, then five more blocks, all loaded.
/// Returns the generator at the last, the miner of those five, and the six blocks from
/// `bonded_start`'s last on.
fn bonded_six_blocks(tf: &mut TF, network: Network) -> (BlockGen, Address, Vec<Arc<Block>>) {
    let miner = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = bonded_start(tf, network);
    let mut pow = vec![gen.tip.clone()];
    for _ in 1..6 {
        pow.push(gen.next_block(&miner));
        tf.push_instr_load_pow(pow.last().unwrap(), 0);
    }
    (gen, miner, pow)
}

/// The null fat pointer rule before the Crosslink upgrade (#486), on a network that bootstraps
/// BFT from the chain, as every real one does: the upgrade activates at the bootstrap's start,
/// and no TFC exists below it. After four blocks, the fifth is loaded citing a TFC, then as
/// mined, with the null pointer; the control loads only the latter.
///
/// Before the upgrade a commitment has no room for a pointer: its terminator is ZIP 244's zero
/// whatever the block carries, and the block hash leaves the pointer out (#417). The citing copy
/// is the mined block in every byte that is hashed or committed, so only the null pointer rule
/// can refuse it. Its TFC can never exist, so the rule must refuse it rather than hold it for the
/// TFC: a held copy would keep the mined block, which has its hash, from committing.
fn fat_pointer_before_the_crosslink_upgrade_scene(name: &'static str, control: bool) {
    set_test_name(name);
    let mut tf = TF::new(&BOOTSTRAP_HARNESS_PARAMETERS);
    let network = regtest_network(&BOOTSTRAP_HARNESS_PARAMETERS);
    let miner = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = BlockGen::init_at_genesis_plus_1(network.clone(), BlockGen::REGTEST_GENESIS_HASH, &miner);
    let mut pow = vec![gen.tip.clone()];
    tf.push_instr_load_pow(&gen.tip, 0);
    for _ in 2..5 {
        pow.push(gen.next_block(&miner));
        tf.push_instr_load_pow(&gen.tip, 0);
    }

    let tfc = next_pos(&mut 0, &mut FatPointerToTFC::null(), &pow[1..4]);
    let mined = gen.next_block(&miner);
    assert!(!network.crosslink_is_active(mined.coinbase_height().unwrap()));
    let citing = Arc::new(Block {
        fat_pointer_to_tfc: tfc.0.fat_ptr.clone(),
        ..mined.as_ref().clone()
    });
    assert_eq!(mined.fat_pointer_to_tfc, FatPointerToTFC::null());
    assert_ne!(citing.fat_pointer_to_tfc, FatPointerToTFC::null());
    assert_eq!(citing.header, mined.header);

    if !control {
        tf.push_instr_load_pow(&citing, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason("commitment: InvalidBlockCommitment(FatPointerWithoutCommitment", 0);
        tf.push_instr_expect_pow_chain_length(5, 0);
    }
    tf.push_instr_load_pow(&mined, 0);
    tf.push_instr_expect_pow_chain_length(6, 0);
    tf.push_instr_expect_pow_tip(&mined.hash(), 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_fat_pointer_before_the_crosslink_upgrade_is_refused() {
    fat_pointer_before_the_crosslink_upgrade_scene(function_name!(), false);
}

#[test]
fn crosslink_fat_pointer_before_the_crosslink_upgrade_is_refused_control() {
    fat_pointer_before_the_crosslink_upgrade_scene(function_name!(), true);
}

/// The null fat pointer rule on the Heartwood activation block (#486), with Crosslink active
/// there: the harness's regtest, like the featurenet, activates both at height 1. That block's
/// commitment is the reserved all-zero value, which binds nothing, so it may not carry a pointer
/// even under Crosslink. On the bonded roster, with the BFT genesis decided, a second block 1
/// mined to another miner is loaded citing that TFC, then citing the next TFC, which the node
/// does not hold; both are refused for good, not held for a TFC. The control loads it with the
/// null pointer, as a fork the node holds beside its chain.
fn fat_pointer_on_the_heartwood_activation_block_scene(name: &'static str, control: bool) {
    set_test_name(name);
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let network = regtest_network(&HARNESS_PARAMETERS);
    assert_eq!(NetworkUpgrade::Heartwood.activation_height(&network), Some(BlockHeight(1)));
    assert!(network.crosslink_is_active(BlockHeight(1)));
    let (_, _, pow) = bonded_six_blocks(&mut tf, network.clone());
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft0 = next_signed_pos_at_round(pos_h, fat_ptr, &pow[1..4], 0);
    push_decided_pos(&mut tf, &bft0, 0);
    let unknown = next_signed_pos_at_round(pos_h, fat_ptr, &pow[2..5], 0);

    let other_miner = TestKey::new(b"crosslink other miner").address();
    let sibling = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &other_miner).tip;
    assert_eq!(sibling.header.commitment_bytes.0, [0; 32]);
    let length = 7 + BONDED_SHIFT;

    if control {
        tf.push_instr_load_pow(&sibling, 0);
    } else {
        for pointer in [&bft0.0.fat_ptr, &unknown.0.fat_ptr] {
            let citing = Arc::new(Block {
                fat_pointer_to_tfc: pointer.clone(),
                ..sibling.as_ref().clone()
            });
            tf.push_instr_load_pow(&citing, SHOULD_FAIL);
            tf.push_instr_expect_rejection_reason("commitment: InvalidBlockCommitment(FatPointerWithoutCommitment", 0);
        }
    }
    tf.push_instr_expect_pow_chain_length(length, 0);
    tf.push_instr_expect_pow_tip(&pow[5].hash(), 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_fat_pointer_on_the_heartwood_activation_block_is_refused() {
    fat_pointer_on_the_heartwood_activation_block_scene(function_name!(), false);
}

#[test]
fn crosslink_fat_pointer_on_the_heartwood_activation_block_is_refused_control() {
    fat_pointer_on_the_heartwood_activation_block_scene(function_name!(), true);
}

/// A copy of a mined block that cites a TFC the node does not hold has the mined block's hash,
/// which leaves the pointer out (#417). The node cannot check the cited TFC, but the commitment
/// binds the mined block's pointer, so the copy is refused without it rather than waiting for a
/// TFC that will never exist in the mined block's place; the mined block, served by another peer
/// afterwards, must commit. On the bonded roster, with the BFT genesis decided; the copy cites
/// the TFC after it. The control serves only the mined block.
fn fat_pointer_copy_citing_an_unknown_tfc_scene(name: &'static str, control: bool) {
    set_test_name(name);
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, miner, pow) = bonded_six_blocks(&mut tf, regtest_network(&HARNESS_PARAMETERS));
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft0 = next_signed_pos_at_round(pos_h, fat_ptr, &pow[1..4], 0);
    push_decided_pos(&mut tf, &bft0, 0);
    let unknown = next_signed_pos_at_round(pos_h, fat_ptr, &pow[2..5], 0);

    let mined = gen.next_block(&miner);
    let copy = Arc::new(Block {
        fat_pointer_to_tfc: unknown.0.fat_ptr.clone(),
        ..mined.as_ref().clone()
    });
    assert_eq!(copy.hash(), mined.hash());

    if !control {
        tf.push_instr_recv_pow(&copy, 0, ANY_OUTCOME);
    }
    tf.push_instr_recv_pow(&mined, 1, 0);
    tf.push_instr_expect_pow_chain_length(8 + BONDED_SHIFT, 0);
    tf.push_instr_expect_pow_tip(&mined.hash(), 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_fat_pointer_copy_citing_an_unknown_tfc_does_not_hold_back_the_mined_block() {
    fat_pointer_copy_citing_an_unknown_tfc_scene(function_name!(), false);
}

#[test]
fn crosslink_fat_pointer_copy_citing_an_unknown_tfc_does_not_hold_back_the_mined_block_control() {
    fat_pointer_copy_citing_an_unknown_tfc_scene(function_name!(), true);
}

/// Four peers each serve a copy of the mined block citing a different TFC that will never exist,
/// before a fifth serves the mined block (#37). Each copy has the mined block's hash (#417), and a
/// commit queue that let each wait for its TFC would hold the mined block's place for good. Each
/// is refused on the leaf its own pointer makes, and the mined block commits. The control serves
/// only the mined block.
fn fat_pointer_copies_citing_four_unknown_tfcs_scene(name: &'static str, control: bool) {
    set_test_name(name);
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, miner, pow) = bonded_six_blocks(&mut tf, regtest_network(&HARNESS_PARAMETERS));
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft0 = next_signed_pos_at_round(pos_h, fat_ptr, &pow[1..4], 0);
    push_decided_pos(&mut tf, &bft0, 0);
    // Four TFCs in a row after the genesis, none of which the node is given.
    let unknown: Vec<_> = [&pow[2..5], &pow[3..6], &pow[3..6], &pow[3..6]]
        .into_iter()
        .map(|blocks| next_signed_pos_at_round(pos_h, fat_ptr, blocks, 0))
        .collect();

    let mined = gen.next_block(&miner);
    if !control {
        for (peer, bft) in unknown.iter().enumerate() {
            let copy = Arc::new(Block {
                fat_pointer_to_tfc: bft.0.fat_ptr.clone(),
                ..mined.as_ref().clone()
            });
            assert_eq!(copy.hash(), mined.hash());
            tf.push_instr_recv_pow(&copy, peer as u64, SHOULD_FAIL);
            tf.push_instr_expect_rejection_reason("commitment: InvalidBlockCommitment(InvalidChainHistoryBlockTxAuthCommitment", 0);
        }
    }
    tf.push_instr_recv_pow(&mined, unknown.len() as u64, 0);
    tf.push_instr_expect_pow_chain_length(8 + BONDED_SHIFT, 0);
    tf.push_instr_expect_pow_tip(&mined.hash(), 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_fat_pointer_copies_citing_four_unknown_tfcs_do_not_hold_back_the_mined_block() {
    fat_pointer_copies_citing_four_unknown_tfcs_scene(function_name!(), false);
}

#[test]
fn crosslink_fat_pointer_copies_citing_four_unknown_tfcs_do_not_hold_back_the_mined_block_control() {
    fat_pointer_copies_citing_four_unknown_tfcs_scene(function_name!(), true);
}

/// The mined block can itself wait for its TFC, and a copy of it with the same hash must not take
/// its place (#37). On the bonded roster, with the BFT genesis decided, the mined block cites bft2;
/// the node holds neither bft1 nor bft2. One peer serves `copy` of the mined block, which is
/// refused at once for `reason`. Another serves the mined block, which waits for bft2, still waits
/// once bft1 arrives, and commits when bft2 does. The control (`None`) serves only the mined block.
fn block_waiting_for_its_own_tfc_beside_a_copy_scene(
    name: &'static str,
    copy: Option<(fn(&Block, &FatPointerToTFC) -> Block, &str)>,
) {
    set_test_name(name);
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, miner, pow) = bonded_six_blocks(&mut tf, regtest_network(&HARNESS_PARAMETERS));
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft0 = next_signed_pos_at_round(pos_h, fat_ptr, &pow[1..4], 0);
    push_decided_pos(&mut tf, &bft0, 0);
    let bft1 = next_signed_pos_at_round(pos_h, fat_ptr, &pow[2..5], 0);
    let bft2 = next_signed_pos_at_round(pos_h, fat_ptr, &pow[3..6], 0);

    gen.next_block(&miner);
    let mined = point_tip_at_bft(&mut gen, &bft2.0.fat_ptr);
    let length = 7 + BONDED_SHIFT;

    if let Some((make, reason)) = copy {
        let copy = make(&mined, &bft1.0.fat_ptr);
        assert_eq!(copy.hash(), mined.hash());
        assert_ne!(copy, *mined);
        tf.push_instr_recv_pow(&copy, 0, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason(reason, 0);
    }
    tf.push_instr_recv_pow(&mined, 1, SHOULD_DEFER);
    tf.push_instr_expect_rejection_reason("UnavailablePointerHistory", 0);
    tf.push_instr_expect_pow_chain_length(length, 0);
    push_decided_pos(&mut tf, &bft1, 0);
    tf.push_instr_expect_pow_chain_length(length, 0);
    push_decided_pos(&mut tf, &bft2, 0);
    tf.push_instr_expect_pow_chain_length(length + 1, 0);
    tf.push_instr_expect_pow_tip(&mined.hash(), 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// A copy of `mined` citing `other`: its commitment binds `mined`'s pointer instead.
fn copy_citing(mined: &Block, other: &FatPointerToTFC) -> Block {
    Block { fat_pointer_to_tfc: other.clone(), ..mined.clone() }
}

/// A copy of `mined` whose pointer names the same TFC but cannot make a history leaf: the high bit
/// of its round word, which every leaf sets, is clear.
fn copy_whose_pointer_makes_no_leaf(mined: &Block, _: &FatPointerToTFC) -> Block {
    let mut copy = mined.clone();
    copy.fat_pointer_to_tfc.vote_for_block_without_finalizer_public_key[43] &= 0x7f;
    copy
}

#[test]
fn crosslink_fat_pointer_block_waiting_for_its_own_tfc_is_not_held_back_by_a_copy_citing_another() {
    block_waiting_for_its_own_tfc_beside_a_copy_scene(
        function_name!(),
        Some((copy_citing, "commitment: InvalidBlockCommitment(InvalidChainHistoryBlockTxAuthCommitment")),
    );
}

#[test]
fn crosslink_fat_pointer_block_waiting_for_its_own_tfc_is_not_held_back_by_a_copy_whose_pointer_makes_no_leaf() {
    block_waiting_for_its_own_tfc_beside_a_copy_scene(
        function_name!(),
        Some((copy_whose_pointer_makes_no_leaf, "commitment: InvalidBlockCommitment(InvalidPointerHistory)")),
    );
}

#[test]
fn crosslink_fat_pointer_block_waiting_for_its_own_tfc_is_not_held_back_by_a_copy_control() {
    block_waiting_for_its_own_tfc_beside_a_copy_scene(function_name!(), None);
}

/// Pins block hashes: the regtest genesis, and the ten blocks of finality diagram scene 1, the
/// last four of which cite TFCs. A block's hash covers its fat pointer only through the
/// commitment in its header. Needs no node.
///
/// NOTE: this builds scene 1 UNBONDED (`diagram_scene_1(false)`); every other user of the scene
/// builds it bonded.
#[test]
fn crosslink_block_hashes_are_pinned() {
    assert_eq!(zebra_chain::block::genesis::regtest_genesis_block().hash(), BlockGen::REGTEST_GENESIS_HASH);
    assert_eq!(
        BlockGen::REGTEST_GENESIS_HASH.to_string(),
        "029f11d80ef9765602235e1bc9727e3eb6ba20839319f761fee920d63401e327"
    );

    let (_, pow) = diagram_scene_1(false);
    let recorded = [
        "282ea5f01e3baa28837dd46dcf37f7d628084e0fcff8e52fbd87647b8d97dcfe",
        "de8915f068e32f746226e4b163d5241de791127d9df9a7d0ffaf2ea703e3d4a5",
        "c285754439e46489cd8c6105309d42335b5ff3a0b5bc352deac684ebf3e29ddb",
        "46a0247efe1267c1df2abbeea789fde71427ad42068b4a2cc1094f3b4402fdda",
        "14ad8fabe0c6f2bd8d35194d4a4b9199b6c6cebb4efe4913b5a75aa2f440859d",
        "b7679e23dc0a8b030d794bf5ecf060021fca97167a4a8dbe3fd5ef3eece6c5ff",
        "64d59ce6c6126b297ee5ef150bd9096c7d08ad1d75f567c892f8a67cf5b3b210",
        "85112d577951ae94fb8480073a3b261a498c1627bee9fbe7c4eef9e1ba0457ce",
        "a11404ec13da31cea46de6d803860dd75bf71395ee733ab6b82e0e5dbb3d1226",
        "216833d848807079a13d38e6fcaef135ab2a1ae0cac39f4dfa4b6f2a1833191e",
    ];
    assert_eq!(pow.iter().map(|b| b.hash().to_string()).collect::<Vec<_>>(), recorded);
    assert!(pow[6..].iter().all(|b| b.fat_pointer_to_tfc != FatPointerToTFC::null()));
}

/// KAT K12: the bytes of a signed, staked scene, pinned end to end so that any change to them
/// fails. `crosslink_block_hashes_are_pinned` pins an unbonded scene, which carries no signatures,
/// no namespace and no stake; this scene carries all of them:
/// - a funded bond to SUPPLIED_FINALIZER, mined with its hot-key certificate (`bonded_start`), so
///   the roster has stake and a seat;
/// - a slashfork configured at BFT height 2 (terminating a finalizer no one bonds, so the roster
///   is unchanged), so height 2 has a namespace and height 1 has none;
/// - TFCs: the genesis, height 1 signed by SUPPLIED_FINALIZER, and height 2 carrying the
///   slashfork, signed under its namespace;
/// - a PoW block citing height 1's certificate, whose `hashBlockCommitments` covers the
///   certificate's digest.
///
/// Every input is fixed: BlockGen's timestamps and regtest solutions, the test keys' seeds, and
/// deterministic signatures (RFC 6979 ECDSA for the transparent input, the bond key's BLINCS
/// signature for the bond, the hot keys' for the votes). The node
/// then loads the scene, so the pinned bytes are also bytes the node accepts.
#[test]
fn crosslink_kat_signed_staked_scene() {
    use zebra_chain::parameters::SlashForkConfig;
    use zebra_state::new_network::bft::namespace_for_bft_height;

    set_test_name(function_name!());
    let params = HARNESS_PARAMETERS;
    let terminated = PubKeyID([0x5a; 32]);
    let rule = SlashForkConfig {
        // Config parsing wants the activation to start a staking day.
        pow_activation_height: BlockHeight64(2 * u64::from(zcash_primitives::transaction::STAKING_PERIOD)),
        bft_certificate_height: BftHeight64(2),
        terminated_finalizers: vec![terminated],
    };
    let node_config = format!(
        "[network]\nnetwork = \"Regtest\"\n\n[[state.slashforks]]\npow_activation_height = {}\nbft_certificate_height = {}\nterminated_finalizers = [\"{}\"]\n",
        rule.pow_activation_height,
        rule.bft_certificate_height,
        terminated,
    );
    let network = test_network(&params, &node_config);
    let mut tf = TF::new_with_node_config(&params, &node_config);

    let miner = TestKey::new(b"crosslink test miner").address();
    let mut gen = bonded_start(&mut tf, network);
    let mut pow = vec![gen.tip.clone()];
    for _ in 1..6 {
        pow.push(gen.next_block(&miner));
        tf.push_instr_load_pow(pow.last().unwrap(), 0);
    }
    // pow[0]'s parent mines the bond.
    let bond_block_hash = pow[0].header.previous_block_hash;

    let seed = synthetic_finalizer_seed(SUPPLIED_FINALIZER);
    let decide = |block: TFC, namespace: &VoteNamespace| {
        let height = BftHeight64::from(block.height).0;
        let fat_ptr = signed_fat_pointer(&block, height, 0, &roster_of(&[seed.as_bytes()]), &[seed.as_bytes()], namespace);
        TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block, fat_ptr })
    };

    // The genesis is decided by construction: an empty certificate at round 0, no proposal.
    let bft0 = {
        let block = bft_proposal(&params, 0, FatPointerToTFC::null(), 0, &pow[1..4]);
        TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(block, BftHeight64(0), 0, Certificate::EMPTY))
    };
    let namespace_1 = namespace_for_bft_height(std::slice::from_ref(&rule), BftHeight64(1));
    let bft1 = decide(bft_proposal(&params, 1, bft0.0.fat_ptr.clone(), 0, &pow[2..5]), &namespace_1);
    let namespace_2 = namespace_for_bft_height(std::slice::from_ref(&rule), BftHeight64(2));
    let bft2 = {
        let mut block = bft_proposal(&params, 2, bft1.0.fat_ptr.clone(), 0, &pow[3..6]);
        block.do_not_include_until_bc_height = rule.pow_activation_height;
        block.slashforks = vec![rule.clone()];
        decide(block, &namespace_2)
    };
    assert_eq!(namespace_1, VoteNamespace::NIL);
    assert_ne!(namespace_2, VoteNamespace::NIL);

    gen.next_block(&miner);
    let honest = point_tip_at_bft(&mut gen, &bft1.0.fat_ptr);
    pow.push(honest.clone());

    let hex = |bytes: &[u8]| hex::encode(bytes);
    // The block mining the bond, at height 3; every block below it is pinned through its hash.
    assert_eq!(bond_block_hash.to_string(), "1100a5b5bd699f36e3f575c68e5da6af30d420e91d9ce6c7db10359af20f8404");
    // Heights 4 to 10; the last is the block citing BFT height 1.
    let recorded_pow = [
        "6d4becd8172806efb97159208b7a8d3f0c8e1d9911db548a30756332babfc826",
        "13f5007b581de0bae948acf5d524101118c93c5949fc6818479e0dfb17c805a3",
        "f35cf96989461938bcf7b4b05b73b1cb9597f0175d34bfa5073db42a3bb73ddc",
        "cbe1da73d632767b4673851bf536d9c522aa4d424145703a2525cee39860927c",
        "eaf4d688156d5a73c9de261de6278f92c28d6838910b70bdbf6a431b14920473",
        "0bfd2466cde8a8874965332cdc92d3f3f7141ed4231abee4c55058495155f92a",
        "8f8b019cd9eb97bb58a8c782e23df860d828e053bc540c97209e53c5e57a1e59",
    ];
    assert_eq!(pow.iter().map(|b| b.hash().to_string()).collect::<Vec<_>>(), recorded_pow);
    // The TFCs' blake3 hashes, heights 0 to 2.
    let recorded_bft = [
        "fc71d141b2abfbeea488bebf012d09f6106ed3f79ca3d381150f98111d0356f4",
        "1507d81d8682b77592b4dd5d0a127d002be4d5091596fde8e443ec3eb731e9cc",
        "7f964690f2edc7054853217305d2dde19900724b4931ae567d7862e10f943603",
    ];
    assert_eq!([&bft0, &bft1, &bft2].map(|bft| hex(&bft.0.block.blake3_hash().0)), recorded_bft);
    // Height 2's namespace, the slashfork's.
    assert_eq!(hex(&namespace_2.0), "ff894a5baed2b6303342ec3912e4dd3e19107a754de86026c7297b8bccc21ce1");
    // The fat pointers: the vote template (hash, height, round with the commit bit), then the
    // certificate: the 16-byte signer bitmap (all zero for the genesis's; position 0) and the
    // signature, whose scheme tag (4, BLINCS) is the last byte shown. A BLINCS signature is
    // 4,949 bytes, so each pointer is pinned whole by the BLAKE3 hash of its bytes.
    let recorded_fat_pointers = [
        (
            "fc71d141b2abfbeea488bebf012d09f6106ed3f79ca3d381150f98111d0356f400000000000000000000008000000000000000000000000000000000",
            "18d737b1db5c01360b4fd8b3f5ea443175dadebedd4cdd71c38ed76d9d97b468",
        ),
        (
            "1507d81d8682b77592b4dd5d0a127d002be4d5091596fde8e443ec3eb731e9cc0100000000000000000000800100000000000000000000000000000004",
            "af36fceeb1a926e375175318a14fe1ea3eead5377a57dccbe1fdbe449bcb71b9",
        ),
        (
            "7f964690f2edc7054853217305d2dde19900724b4931ae567d7862e10f9436030200000000000000000000800100000000000000000000000000000004",
            "7bf418ec67278232c20c484bf872ba840534dc08ab71602f158c42accca93fa2",
        ),
    ];
    assert_eq!(
        [&bft0, &bft1, &bft2].map(|bft| {
            let bytes = bft.0.fat_ptr.to_bytes();
            (hex(&bytes[..bytes.len().min(61)]), hex(&zcash_primitives::bft::scheme::hash(&bytes)))
        }),
        recorded_fat_pointers.map(|(head, hash)| (head.to_string(), hash.to_string())),
    );
    // The citing block's pointer digest, and the hashBlockCommitments that binds it.
    let digest = zebra_chain::block::fat_pointer_digest(&honest.fat_pointer_to_tfc);
    assert_eq!(hex(&digest), "d18aacbe7323057f7fd123e967e9c810db3aa52616515a6a9b9d38f4d99f8dfc");
    assert_eq!(hex(&honest.header.commitment_bytes.0), "b19140871b2426a8c634813c8876899dbc4ad8c3030aca1570fef7d80ce038d8");

    tf.push_instr_load_pos(&bft0, 0);
    tf.push_instr_load_pos(&bft1, 0);
    tf.push_instr_expect_pos_chain_length(2, 0);
    tf.push_instr_load_pow(&honest, 0);
    tf.push_instr_expect_pow_tip(&honest.hash(), 0);
    tf.push_instr_expect_pow_chain_length(8 + BONDED_SHIFT, 0);
    tf.push_instr_load_pos(&bft2, 0);
    tf.push_instr_expect_pos_chain_length(3, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// The node's own template carries a commitment over its pointer: the
/// template's `blockcommitmentshash` is built with the pointer's digest, so the block mined from
/// it unchanged commits. Its parent cites a signed BFT decision (see `fat_pointer_binding_scene`),
/// so the mined block must cite one too (a pointer cannot revert to null), and its commitment
/// therefore binds a real digest.
#[test]
fn crosslink_template_commits_to_its_fat_pointer() {
    set_test_name(function_name!());
    let (mut tf, network) = fat_pointer_binding_node();
    let (honest, _) = fat_pointer_binding_scene(&mut tf, network);

    tf.push_instr_load_pow(&honest, 0);
    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_pow_chain_length(9 + BONDED_SHIFT, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// A block one above its snapshot cites a TFC whose carried headers sit on another branch, so the
/// citing block is `1 < sigma + 1` above what the TFC finalizes. The snapshot is on the block's own
/// chain, so Last Final Snapshot passes, and the block is accepted however shallow the snapshot is.
#[test]
fn crosslink_shallow_citation_is_accepted() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = bonded_start(&mut tf, network);
    let mut snapshot = gen.tip.clone();
    for _ in 1..5 {
        snapshot = gen.next_block(&miner);
        tf.push_instr_load_pow(&snapshot, 0);
    }

    let mut fork_gen = gen.clone();
    let fork_miner = diagram_fork_miner();
    let headers: Vec<Arc<Block>> = (0..HARNESS_PARAMETERS.bc_confirmation_depth_sigma).map(|_| fork_gen.next_block(&fork_miner)).collect();
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft0 = next_signed_pos_at_round(pos_h, fat_ptr, &headers, 0);
    assert_eq!(bft0.0.block.snapshot_block_hash().0, snapshot.hash().0, "the TFC finalizes the main chain's block");
    push_decided_pos(&mut tf, &bft0, 0);

    gen.next_block(&miner);
    let carrier = point_tip_at_bft(&mut gen, &bft0.0.fat_ptr);
    tf.push_instr_load_pow(&carrier, 0);
    tf.push_instr_expect_pow_tip(&carrier.hash(), 0);
    let height = carrier.coinbase_height().expect("generated blocks have a height").0;
    tf.push_instr_expect_pow_chain_length(height as usize + 1, 0);
    test_bytes(tf.write_to_bytes());
}

/// Rewrite the checked-in binaries in `crosslink-test-data` from the current block format.
///
/// A tool rather than a test, so it is `#[ignore]`d and runs only when named. The checked-in files predate Ironwood v6: the PoS blocks no longer deserialize and
/// the PoW blocks carry pre-rework `hashBlockCommitments`.
///
/// Two invariants the consumers depend on, neither obvious from the data itself:
/// only the clone advances at i == 2, so `pow[2]` and `pow[3]` are siblings at height 3 and
/// the chain must not grow when index 3 arrives, which is what
/// `crosslink_push_example_pow_chain_only`'s `2 + i - (i >= 3)` asserts; and each PoS block
/// finalizes the PoW index named by `REGTEST_POW_IDX_FINALIZED_BY_POS_BLOCK`.
///
///     cargo nextest run -p zebrad --test crosslink regen_test_data --run-ignored only
#[ignore]
#[test]
fn regen_test_data() {
    let dir = PathBuf::from("../crosslink-test-data");
    assert!(dir.is_dir(), "expected {dir:?} relative to the zebrad crate dir");

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    // A second valid P2PKH miner: a different coinbase gives a different block hash, so the
    // sibling at height 3 actually competes.
    let miner_addr2 = Address::Transparent(
        zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]),
    );
    let mut gen =
        BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);

    let mut pow = vec![gen.tip.clone()];
    let mut genb = gen.clone();
    for i in 1..REGTEST_BLOCK_BYTES_N {
        if i == 2 {
            pow.push(genb.next_block(&miner_addr2));
        } else {
            pow.push(gen.next_block(&miner_addr));
        }
        genb = gen.clone();
    }

    for i in 0..REGTEST_BLOCK_BYTES_N {
        let bytes = pow[i].zcash_serialize_with_signatures().unwrap();
        std::fs::write(dir.join(format!("test_pow_block_{}.bin", POW_FILE_IDX[i])), bytes).unwrap();
    }

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    for (i, &link) in REGTEST_POW_IDX_FINALIZED_BY_POS_BLOCK.iter().enumerate() {
        let bft = next_pos(pos_h, fat_ptr, &pow[link + 1..link + 4]);
        let bytes = bft.zcash_serialize_to_vec().unwrap();
        std::fs::write(dir.join(format!("test_pos_block_{}.bin", POS_FILE_IDX[i])), bytes).unwrap();
    }

    println!(
        "regenerated {} pow + {} pos blocks in {dir:?}",
        REGTEST_BLOCK_BYTES_N,
        POS_FILE_IDX.len()
    );
}

#[test]
fn crosslink_expect_pos_height_on_boot() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    tf.push_instr_expect_pos_chain_length(0, 0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_expect_pow_height_on_boot() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    tf.push_instr_expect_pow_chain_length(1, 0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_expect_first_pow_to_not_be_a_no_op() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    tf.push_instr_load_pow_bytes(REGTEST_BLOCK_BYTES[0], 0);
    tf.push_instr_expect_pow_chain_length(2, 0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_push_example_pow_chain_only() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    for i in 0..REGTEST_BLOCK_BYTES.len() {
        tf.push_instr_load_pow_bytes(REGTEST_BLOCK_BYTES[i], 0);
        tf.push_instr_expect_pow_chain_length(2 + i - (i >= 3) as usize, 0);
    }
    tf.push_instr_expect_pow_chain_length(1 - 1 + REGTEST_BLOCK_BYTES.len(), 0);

    test_bytes(tf.write_to_bytes());
}

/// The regtest example chain's length once its first `n` blocks are loaded: block index 2 is a fork.
fn example_chain_length(n: usize) -> usize {
    1 + n - usize::from(n >= 4)
}

/// Half the example chain, then a restart (`Some(abort)`; `None` for the control), then the node is
/// at the same tip on the same state and takes the rest.
fn restart_keeps_the_pow_chain(restart: Option<bool>) -> Vec<u8> {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let half = REGTEST_BLOCK_BYTES.len() / 2;
    for block in &REGTEST_BLOCK_BYTES[..half] {
        tf.push_instr_load_pow_bytes(block, 0);
    }
    tf.push_instr_expect_pow_chain_length(example_chain_length(half), 0);
    if let Some(abort) = restart {
        tf.push_instr_restart(abort);
    }
    tf.push_instr_expect_pow_chain_length(example_chain_length(half), 0);
    tf.push_instr_expect_node_alive(0);
    for block in &REGTEST_BLOCK_BYTES[half..] {
        tf.push_instr_load_pow_bytes(block, 0);
    }
    tf.push_instr_expect_pow_chain_length(example_chain_length(REGTEST_BLOCK_BYTES.len()), 0);
    tf.write_to_bytes()
}

/// The example chain, then a restart that loses the non-finalized blocks from height `LOST_FROM`
/// (`None` for the control: no restart), so the node comes back with the chain below it, and then
/// takes the lost blocks again.
fn restart_losing_blocks(restart: bool) -> Vec<u8> {
    const LOST_FROM: u32 = 5;
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let all = REGTEST_BLOCK_BYTES.len();
    for block in REGTEST_BLOCK_BYTES {
        tf.push_instr_load_pow_bytes(block, 0);
    }
    tf.push_instr_expect_pow_chain_length(example_chain_length(all), 0);
    if restart {
        tf.push_instr_restart_losing(false, LOST_FROM);
        // The chain's length counts the genesis block, so it ends just below the lost height.
        tf.push_instr_expect_pow_chain_length(LOST_FROM as usize, 0);
        tf.push_instr_expect_node_alive(0);
    }
    for block in REGTEST_BLOCK_BYTES {
        tf.push_instr_load_pow_bytes(block, 0);
    }
    tf.push_instr_expect_pow_chain_length(example_chain_length(all), 0);
    tf.write_to_bytes()
}

/// A node whose backup had not caught up comes back with the chain below the blocks it lost, and
/// takes them again.
#[test]
fn crosslink_restart_losing_blocks_keeps_the_chain_below_them() {
    set_test_name(function_name!());
    test_bytes(restart_losing_blocks(true));
}

/// As `crosslink_restart_losing_blocks_keeps_the_chain_below_them`, without the restart.
#[test]
fn crosslink_restart_losing_blocks_keeps_the_chain_below_them_control() {
    set_test_name(function_name!());
    test_bytes(restart_losing_blocks(false));
}

/// A node that exits and comes back keeps its PoW chain and takes the blocks after it.
#[test]
fn crosslink_restart_keeps_the_pow_chain() {
    set_test_name(function_name!());
    test_bytes(restart_keeps_the_pow_chain(Some(false)));
}

/// As `crosslink_restart_keeps_the_pow_chain`, with the node aborting, as a crash does.
#[test]
fn crosslink_restart_by_abort_keeps_the_pow_chain() {
    set_test_name(function_name!());
    test_bytes(restart_keeps_the_pow_chain(Some(true)));
}

/// As `crosslink_restart_keeps_the_pow_chain`, without the restart.
#[test]
fn crosslink_restart_keeps_the_pow_chain_control() {
    set_test_name(function_name!());
    test_bytes(restart_keeps_the_pow_chain(None));
}

/// Decided TFCs, then a restart (`Some(abort)`; `None` for the control), then the node holds
/// the same decided chain, restored once from its state, and takes the next decision.
fn restart_keeps_the_pos_chain(restart: Option<bool>) -> Vec<u8> {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let nw = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&nw, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = bonded_start(&mut tf, nw);
    let mut pow_common = vec![gen.tip.clone()];
    for _ in 2..8 {
        pow_common.push(gen.next_block(&miner_addr));
    }
    for pow in &pow_common {
        tf.push_instr_load_pow(pow, 0);
    }
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    for i in 1..4 {
        let bft = next_signed_pos(pos_h, fat_ptr, &pow_common[i..i + 3]);
        push_decided_pos(&mut tf, &bft, 0);
    }
    tf.push_instr_expect_pos_chain_length((*pos_h).try_into().unwrap(), 0);
    // The node runs its restore once each time it starts, finding nothing stored the first time.
    tf.push_instr_expect_bft_restores(1, Some(false), 0);
    if let Some(abort) = restart {
        tf.push_instr_restart(abort);
    }
    // Once after the restart too, not a second time over the chain it restored.
    tf.push_instr_expect_bft_restores(1, Some(false), 0);
    tf.push_instr_expect_pow_chain_length(8 + BONDED_SHIFT, 0);
    tf.push_instr_expect_pos_chain_length((*pos_h).try_into().unwrap(), 0);
    let bft = next_signed_pos(pos_h, fat_ptr, &pow_common[4..7]);
    push_decided_pos(&mut tf, &bft, 0);
    tf.push_instr_expect_pos_chain_length((*pos_h).try_into().unwrap(), 0);
    tf.push_instr_expect_node_alive(0);
    tf.write_to_bytes()
}

/// A node that exits and comes back restores its decided BFT chain and takes the next decision.
#[test]
fn crosslink_restart_keeps_the_pos_chain() {
    set_test_name(function_name!());
    test_bytes(restart_keeps_the_pos_chain(Some(false)));
}

/// As `crosslink_restart_keeps_the_pos_chain`, with the node aborting.
#[test]
fn crosslink_restart_by_abort_keeps_the_pos_chain() {
    set_test_name(function_name!());
    test_bytes(restart_keeps_the_pos_chain(Some(true)));
}

/// As `crosslink_restart_keeps_the_pos_chain`, without the restart.
#[test]
fn crosslink_restart_keeps_the_pos_chain_control() {
    set_test_name(function_name!());
    test_bytes(restart_keeps_the_pos_chain(None));
}

/// A node with NU6.3 scheduled far off takes a chain to just below height 8, then restarts with a
/// node config that schedules it at 8, as on a new release (`restart`; without it, the control has
/// that config from the start). It switches at exactly that height: a block there built for the old
/// schedule is refused, and one built for the new is accepted, as is the node's own next block.
fn restart_scheduling_an_upgrade(restart: bool) -> Vec<u8> {
    let params = HARNESS_PARAMETERS;
    let activation = 8;
    let (old_config, node_config) = (nu6_3_at(1000), nu6_3_at(activation));
    let mut tf = TF::new_with_node_config(&params, if restart { &old_config } else { &node_config });
    let old_schedule = test_network(&params, &old_config);

    let miner = TestKey::new(b"crosslink test miner").address();
    let mut gen = BlockGen::init_at_genesis_plus_1(test_network(&params, &node_config), BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    for _ in 2..activation - 2 {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }
    if restart {
        tf.push_instr_restart_with_config(false, &node_config);
    }
    // The chain's length counts the genesis block.
    tf.push_instr_expect_pow_chain_length(activation as usize - 2, 0);
    for _ in activation - 2..activation {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }

    let mut old_gen = gen.clone();
    old_gen.network = old_schedule;
    tf.push_instr_load_pow(&old_gen.next_block(&miner), SHOULD_FAIL);
    let first_after = gen.next_block(&miner);
    tf.push_instr_load_pow(&first_after, 0);
    tf.push_instr_expect_pow_tip(&first_after.hash(), 0);
    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_pow_chain_length(activation as usize + 2, 0);
    tf.push_instr_expect_node_alive(0);
    tf.write_to_bytes()
}

#[test]
fn crosslink_restart_with_an_upgrade_scheduled_above_the_tip_switches_at_it() {
    set_test_name(function_name!());
    test_bytes(restart_scheduling_an_upgrade(true));
}

/// As `crosslink_restart_with_an_upgrade_scheduled_above_the_tip_switches_at_it`, with the upgrade
/// scheduled from the start and no restart.
#[test]
fn crosslink_restart_with_an_upgrade_scheduled_above_the_tip_switches_at_it_control() {
    set_test_name(function_name!());
    test_bytes(restart_scheduling_an_upgrade(false));
}

#[test]
fn crosslink_push_example_pow_chain_each_block_twice() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    for i in 0..REGTEST_BLOCK_BYTES.len() {
        tf.push_instr_load_pow_bytes(REGTEST_BLOCK_BYTES[i], 0);
        // Re-submitting a committed block is idempotent, not an error: ingest answers
        // IngestOutcome::Known, so the load SUCCEEDS. What must not happen is the chain
        // growing, which the length expectation below already asserts.
        tf.push_instr_load_pow_bytes(REGTEST_BLOCK_BYTES[i], 0);
        tf.push_instr_expect_pow_chain_length(2 + i - (i >= 3) as usize, 0);
    }
    tf.push_instr_expect_pow_chain_length(1 - 1 + REGTEST_BLOCK_BYTES.len(), 0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_push_example_pow_chain_again_should_not_change_the_pow_chain_length() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    for i in 0..REGTEST_BLOCK_BYTES.len() {
        tf.push_instr_load_pow_bytes(REGTEST_BLOCK_BYTES[i], 0);
        tf.push_instr_expect_pow_chain_length(2 + i - (i >= 3) as usize, 0);
    }
    tf.push_instr_expect_pow_chain_length(1 - 1 + REGTEST_BLOCK_BYTES.len(), 0);

    // Replaying the entire chain a second time: every block is already known, so each load
    // succeeds idempotently and the length must stay put. See the note above.
    for i in 0..REGTEST_BLOCK_BYTES.len() {
        tf.push_instr_load_pow_bytes(REGTEST_BLOCK_BYTES[i], 0);
        tf.push_instr_expect_pow_chain_length(1 - 1 + REGTEST_BLOCK_BYTES.len(), 0);
    }

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_expect_pos_not_pushed_if_pow_blocks_not_present() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    tf.push_instr_load_pos_bytes(REGTEST_POS_BLOCK_BYTES[0], SHOULD_FAIL);
    tf.push_instr_expect_pos_chain_length(0, 0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_expect_pos_height_after_push() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let nw = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&nw, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = bonded_start(&mut tf, nw);

    let mut pow_common = vec![gen.tip.clone()];
    for _ in 2..8 {
        pow_common.push(gen.next_block(&miner_addr));
    }
    for pow in &pow_common {
        tf.push_instr_load_pow(pow, 0);
    }
    tf.push_instr_expect_pow_chain_length(8 + BONDED_SHIFT, 0);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    for i in 1..5 {
        let bft = next_signed_pos(pos_h, fat_ptr, &pow_common[i..i+3]);
        push_decided_pos(&mut tf, &bft, 0);
        tf.push_instr_expect_pos_chain_length((*pos_h).try_into().unwrap(), 0);
    }

    // let write_ok = tf.write_to_file(Path::new("crosslink_expect_pos_height_after_push.zeccltf"));
    // assert!(write_ok);
    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_expect_pos_out_of_order() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);


    let nw = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&nw, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = bonded_start(&mut tf, nw);

    let mut pow_common = vec![gen.tip.clone()];
    for _ in 2..6 {
        pow_common.push(gen.next_block(&miner_addr));
    }
    for pow in &pow_common {
        tf.push_instr_load_pow(pow, 0);
    }
    tf.push_instr_expect_pow_chain_length(6 + BONDED_SHIFT, 0);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let pos = [
        next_signed_pos(pos_h, fat_ptr, &pow_common[0..=2]),
        next_signed_pos(pos_h, fat_ptr, &pow_common[1..=3]),
        next_signed_pos(pos_h, fat_ptr, &pow_common[2..=4]),
    ];

    push_decided_pos(&mut tf, &pos[0], 0);
    push_decided_pos(&mut tf, &pos[2], SHOULD_FAIL);
    push_decided_pos(&mut tf, &pos[1], 0);
    tf.push_instr_expect_pos_chain_length(2, 0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_expect_pos_push_same_block_twice_only_accepted_once() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let nw = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&nw, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = bonded_start(&mut tf, nw);

    let mut pow_common = vec![gen.tip.clone()];
    for _ in 2..4 {
        pow_common.push(gen.next_block(&miner_addr));
    }
    for pow in &pow_common {
        tf.push_instr_load_pow(pow, 0);
    }
    tf.push_instr_expect_pow_chain_length(4 + BONDED_SHIFT, 0);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let pos = next_signed_pos(pos_h, fat_ptr, &pow_common[0..=2]);

    push_decided_pos(&mut tf, &pos, 0);
    push_decided_pos(&mut tf, &pos, SHOULD_FAIL);
    tf.push_instr_expect_pos_chain_length(1, 0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_reject_pos_with_signature_on_different_data() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    for i in 0..REGTEST_BLOCK_BYTES.len() {
        tf.push_instr_load_pow_bytes(REGTEST_BLOCK_BYTES[i], 0);
    }

    // modify block data so that the signatures are incorrect
    // NOTE: modifying the last as there is no `previous_block_hash` that this invalidates
    let mut tfc_and_fat_ptr =
        TFCAndFatPointerToItWrap::zcash_deserialize(REGTEST_POS_BLOCK_BYTES[0]).unwrap();
    // let mut last_pow_hdr =
    tfc_and_fat_ptr.0.block.headers.last_mut().unwrap().time += 1;
    let new_bytes = tfc_and_fat_ptr.zcash_serialize_to_vec().unwrap();

    assert!(
        &new_bytes != REGTEST_POS_BLOCK_BYTES[0],
        "test invalidated if the serialization has not been changed"
    );

    tf.push_instr_load_pos_bytes(&new_bytes, SHOULD_FAIL);
    tf.push_instr_expect_pos_chain_length(0, 0);

    test_bytes(tf.write_to_bytes());
}

/// The finality read path, before and after the first decision (the views of Rule WL1 of the Trailing Finality ZIP).
///
/// Every case of the block-status row is asserted against a populated state through the same
/// [`ReadRequest::CrosslinkBlockFinality`] the RPC issues: a block this node does not hold, a
/// block on the best chain while `fin` is unset, and the same block once `fin` has reached it.
///
/// The wallet views scenario also exercises the JSON-RPC methods.
#[test]
fn crosslink_finality_reads_before_and_after_the_first_decision() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = bonded_start(&mut tf, network);

    // A hash no block has: the absent case of the block-status row.
    let unknown = zebra_chain::block::Hash([0x11u8; 32]);
    tf.push_instr_expect_pow_block_finality(
        &unknown,
        Some(TFLBlockFinality::CantBeFinalized),
        0,
    );

    let mut pow = vec![gen.tip.clone()];
    for _ in 2..=8 {
        pow.push(gen.next_block(&miner_addr));
    }
    for block in &pow {
        tf.push_instr_load_pow(block, 0);
    }

    // Nothing has decided, so `fin` is unset and every block this node holds is above it.
    for block in &pow {
        tf.push_instr_expect_pow_block_finality(
            &block.hash(),
            Some(TFLBlockFinality::NotYetFinalized),
            0,
        );
    }
    tf.push_instr_expect_pow_block_finality(
        &unknown,
        Some(TFLBlockFinality::CantBeFinalized),
        0,
    );

    // Decide over pow[4..7], whose snapshot is pow[3], and cite it: `fin` reaches pow[3].
    let bft = next_signed_pos(pos_h, fat_ptr, &pow[4..7]);
    push_decided_pos(&mut tf, &bft, 0);
    gen.next_block(&miner_addr);
    pow.push(point_tip_at_bft(&mut gen, &bft.0.fat_ptr));
    tf.push_instr_load_pow(pow.last().unwrap(), 0);

    for (i, block) in pow.iter().enumerate() {
        let finality = if i <= 3 {
            TFLBlockFinality::Finalized
        } else {
            TFLBlockFinality::NotYetFinalized
        };
        tf.push_instr_expect_pow_block_finality(&block.hash(), Some(finality), 0);
    }
    tf.push_instr_expect_pow_block_finality(
        &unknown,
        Some(TFLBlockFinality::CantBeFinalized),
        0,
    );

    test_bytes(tf.write_to_bytes());
}

/// WL1–WL3. The same transaction is pending, mined and then absent from
/// the selected chain. Only the other branch contains the final block.
#[test]
fn crosslink_wallet_views_across_reorg() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut left = bonded_start(&mut tf, regtest_network(&HARNESS_PARAMETERS));
    let input = matured_coinbases(&mut tf, &mut left, &key, 2).remove(0);
    let mut right = left.clone();
    let common = left.tip.clone();
    let tx = transparent_spend(left.next_upgrade(), &key, input);
    let views = |tf: &mut TF| {
        for method in ["getbestblockhash", "getbestblockheightandhash",
                       "get_tfl_final_block_hash", "get_tfl_final_block_height_and_hash"] {
            tf.push_instr_call_rpc(method, "[]", 0);
        }
    };
    let block = |tf: &mut TF, b: &Arc<Block>| {
        let args = format!(r#"["{}"]"#, b.hash());
        tf.push_instr_call_rpc("get_tfl_block_finality_from_hash", &args, 0);
        tf.push_instr_call_rpc("getblockheader", &args, 0);
    };
    let status = |tf: &mut TF, t: &Arc<Transaction>| {
        tf.push_instr_call_rpc("get_tfl_tx_finality_from_hash", &format!(r#"["{}"]"#, t.hash()), 0);
    };

    tf.push_instr_submit_tx(&tx, 0);
    tf.push_instr_expect_mempool_contains(&tx, 0);
    views(&mut tf);
    block(&mut tf, &common);
    status(&mut tf, &tx);
    let unknown = format!(r#"["{}"]"#, "ab".repeat(32));
    tf.push_instr_call_rpc("get_tfl_block_finality_from_hash", &unknown, 0);
    tf.push_instr_call_rpc("get_tfl_tx_finality_from_hash", &unknown, 0);
    let a = left.next_block_with_txs(&miner, &[tx.clone()]);
    tf.push_instr_load_pow(&a, 0);
    // The second spend is mined at different heights on the two forks.
    let shared = transparent_spend(left.next_upgrade(), &key, left.mature_coinbase_for(&key).unwrap());
    tf.push_instr_load_pow(&left.next_block_with_txs(&miner, &[shared.clone()]), 0);
    // Hold the lead through the four blocks needed for B's decision.
    for _ in 0..2 {
        tf.push_instr_load_pow(&left.next_block(&miner), 0);
    }
    let b = right.next_block_with_txs(&diagram_fork_miner(), &[shared.clone()]);
    tf.push_instr_load_pow(&b, 0);
    let mut tail = Vec::new();
    for _ in 0..3 {
        tail.push(right.next_block(&diagram_fork_miner()));
        tf.push_instr_load_pow(&right.tip, 0);
    }
    tf.push_instr_expect_pow_tip(&left.tip.hash(), 0);
    views(&mut tf);
    block(&mut tf, &a);
    status(&mut tf, &tx);
    status(&mut tf, &shared);
    status(&mut tf, &b.transactions[0]);
    let genesis = next_signed_pos(&mut 0, &mut FatPointerToTFC::null(), &tail);
    push_decided_pos(&mut tf, &genesis, 0);
    right.next_block(&diagram_fork_miner());
    tf.push_instr_load_pow(&point_tip_at_bft(&mut right, &genesis.0.fat_ptr), 0);
    tf.push_instr_expect_pow_tip(&right.tip.hash(), 0);
    tf.push_instr_expect_finalized_tip(Some(&b.hash()), 0);
    views(&mut tf);
    block(&mut tf, &common);
    block(&mut tf, &b);
    block(&mut tf, &right.tip);
    tf.push_instr_call_rpc("get_tfl_block_finality_from_hash", &format!(r#"["{}"]"#, a.hash()), 0);
    status(&mut tf, &tx);
    status(&mut tf, &shared);
    status(&mut tf, &b.transactions[0]);
    status(&mut tf, &right.tip.transactions[0]);
    tf.push_instr_call_rpc("notify_tfl_block_becomes_final_by_hash", &format!(r#"["{}"]"#, b.hash()), 0);
    tf.push_instr_call_rpc("notify_tfl_tx_becomes_final_by_hash", &format!(r#"["{}"]"#, b.transactions[0].hash()), 0);
    test_bytes(tf.write_to_bytes());
}

/// An authenticated HTTP notification remains outstanding across real FIN publication.
#[test]
fn crosslink_wallet_notification_via_http_tracks_finality_publication() {
    set_test_name(function_name!());
    wallet_http_notification_scene(1, WalletNotifyKind::Block);
}

/// An earlier finality marker wakes the request without finalizing its target.
#[test]
fn crosslink_wallet_notification_via_http_waits_through_an_earlier_marker() {
    set_test_name(function_name!());
    wallet_http_notification_scene(2, WalletNotifyKind::Block);
}

/// A mined transaction notification spans the writer's finality publication.
#[test]
fn crosslink_wallet_transaction_notification_via_http_tracks_finality_publication() {
    set_test_name(function_name!());
    wallet_http_notification_scene(1, WalletNotifyKind::Transaction);
}

/// The first published marker does not finalize the transaction's later block.
#[test]
fn crosslink_wallet_transaction_notification_via_http_waits_through_an_earlier_marker() {
    set_test_name(function_name!());
    wallet_http_notification_scene(2, WalletNotifyKind::Transaction);
}

/// Recheck a mined transaction's selected containing height after a reorg. The
/// first marker covers its former height but not its later containing block.
#[test]
fn crosslink_wallet_transaction_notification_via_http_rechecks_height_after_reorg() {
    set_test_name(function_name!());
    configure_wallet_http_notification("wallet-notify-reorg-http-");
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut left = bonded_start(&mut tf, regtest_network(&HARNESS_PARAMETERS));
    let input = matured_coinbases(&mut tf, &mut left, &key, 1).remove(0);
    let mut right = left.clone();
    let tx = transparent_spend(left.next_upgrade(), &key, input);
    let original = left.next_block_with_txs(&miner, &[tx.clone()]);
    tf.push_instr_load_pow(&original, 0);
    for _ in 0..3 {
        tf.push_instr_load_pow(&left.next_block(&miner), 0);
    }
    let verbose_tx = format!(r#"["{}",1]"#, tx.hash());
    tf.push_instr_expect_pow_tip(&left.tip.hash(), 0);
    tf.push_instr_call_rpc("getrawtransaction", &verbose_tx, 0);
    tf.push_instr_expect_pow_block_finality(&original.hash(), Some(TFLBlockFinality::NotYetFinalized), 0);
    tf.push_instr_subscribe_fin_watch();
    let target = HttpNotificationTarget::Transaction(tx.hash());
    tf.push_instr_http_notify(0, target);
    tf.push_instr_http_notify(1, target);

    let fork_miner = diagram_fork_miner();
    let first_marker = right.next_block(&fork_miner);
    tf.push_instr_load_pow(&first_marker, 0);
    let containing = right.next_block_with_txs(&fork_miner, &[tx.clone()]);
    tf.push_instr_load_pow(&containing, 0);
    let mut tail = vec![first_marker.clone(), containing.clone()];
    for _ in 0..2 {
        tail.push(right.next_block(&fork_miner));
        tf.push_instr_load_pow(&right.tip, 0);
    }
    // At equal work the old selected branch remains; the next block overtakes it.
    tf.push_instr_expect_pow_tip(&left.tip.hash(), 0);
    tail.push(right.next_block(&fork_miner));
    tf.push_instr_load_pow(&right.tip, 0);
    tf.push_instr_expect_pow_tip(&right.tip.hash(), 0);
    let height = |block: &Arc<Block>| block.coinbase_height().unwrap().0;
    assert_eq!(height(&original), height(&first_marker));
    assert_eq!(height(&containing), height(&original) + 1);
    assert!(height(&right.tip) > height(&left.tip));
    assert!(original.transactions.iter().any(|t| t.hash() == tx.hash()));
    assert!(containing.transactions.iter().any(|t| t.hash() == tx.hash()));
    println!("WalletNotify Candidate {}", containing.hash());
    println!("WalletNotify Transaction {} {}", tx.hash(), containing.hash());
    println!("WalletNotify Reorg {}", original.hash());

    let (bft_height, pointer) = (&mut 0, &mut FatPointerToTFC::null());
    for index in 0..2 {
        let snapshot = tail[index].hash();
        let decision = next_signed_pos(bft_height, pointer, &tail[index + 1..index + 4]);
        push_decided_pos(&mut tf, &decision, 0);
        tf.push_instr_check_fin_watch(None);
        tf.push_instr_http_notify(1, target);
        right.next_block(&fork_miner);
        tf.push_instr_load_pow(&point_tip_at_bft(&mut right, &decision.0.fat_ptr), 0);
        tf.push_instr_expect_finalized_tip(Some(&snapshot), 0);
        tf.push_instr_check_fin_watch(Some(&snapshot));
        tf.push_instr_http_notify(if index == 0 { 1 } else { 2 }, target);
        tf.push_instr_expect_pow_tip(&right.tip.hash(), 0);
        tf.push_instr_call_rpc("getrawtransaction", &verbose_tx, 0);
    }
    tf.push_instr_expect_pow_tip(&right.tip.hash(), 0);
    tf.push_instr_expect_node_alive(0);
    test_bytes(tf.write_to_bytes());
}

#[derive(Clone, Copy)]
enum WalletNotifyKind { Block, Transaction }

fn configure_wallet_http_notification(prefix: &str) {
    let directory = tempfile::Builder::new().prefix(prefix).tempdir().unwrap().keep();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    *TEST_HTTP_RPC_CONFIG.lock().unwrap() = Some((address, directory));
}

fn wallet_http_notification_scene(updates: usize, kind: WalletNotifyKind) {
    assert!((1..=2).contains(&updates));
    configure_wallet_http_notification("wallet-notify-http-");
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, miner, pow) = bonded_six_blocks(&mut tf, regtest_network(&HARNESS_PARAMETERS));
    let block = pow[updates].hash();
    println!("WalletNotify Candidate {block}");
    let target = match kind {
        WalletNotifyKind::Block => HttpNotificationTarget::Block(block),
        WalletNotifyKind::Transaction => {
            let transaction = pow[updates].transactions[0].hash();
            println!("WalletNotify Transaction {transaction} {block}");
            HttpNotificationTarget::Transaction(transaction)
        }
    };
    tf.push_instr_expect_pow_block_finality(&block, Some(TFLBlockFinality::NotYetFinalized), 0);
    tf.push_instr_subscribe_fin_watch();
    for action in [0, 1] {
        tf.push_instr_http_notify(action, target);
    }
    let (height, pointer) = (&mut 0, &mut FatPointerToTFC::null());
    for index in 1..=updates {
        let snapshot = pow[index].hash();
        let bft = next_signed_pos(height, pointer, &pow[index + 1..index + 4]);
        push_decided_pos(&mut tf, &bft, 0);
        tf.push_instr_check_fin_watch(None);
        tf.push_instr_http_notify(1, target);
        gen.next_block(&miner);
        tf.push_instr_load_pow(&point_tip_at_bft(&mut gen, &bft.0.fat_ptr), 0);
        tf.push_instr_expect_finalized_tip(Some(&snapshot), 0);
        tf.push_instr_check_fin_watch(Some(&snapshot));
        let action = if index == updates { 2 } else { 1 };
        tf.push_instr_http_notify(action, target);
    }
    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_test_basic_finality() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = bonded_start(&mut tf, network);

    // A second, distinct, valid transparent P2PKH miner (a different coinbase => different
    // block hashes, so the fork actually competes). Tex addresses are rejected by the
    // Ironwood v6 coinbase builder ("Address not supported for miner rewards").
    let miner_addr2 = zcash_keys::address::Address::Transparent(
        zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]),
    );
    let n = 18; // TODO: this fails with higher numbers due to block verification
    let mut pow = vec![gen.tip.clone()];
    for i in 1..=n {
        // pow[2] and pow[3] extend the same parent.
        pow.push(if i == 2 {
            gen.clone().next_block(&miner_addr2)
        } else {
            gen.next_block(&miner_addr)
        });
    }

    // Nothing above `pow[0]` (which `bonded_start` loaded) is loaded yet, so every one of these
    // is a block this node does not hold, which the block status view (Rule WL1 of the
    // Trailing Finality ZIP) answers the same way as a block off the best chain.
    for i2 in 0..n {
        let finality = if i2 == 0 { TFLBlockFinality::NotYetFinalized } else { TFLBlockFinality::CantBeFinalized };
        tf.push_instr_expect_pow_block_finality(&pow[i2].hash(), Some(finality), 0);
    }

    for i in 0..n {
        tf.push_instr_load_pow(&pow[i], 0);

        for i2 in 0..n {
            // pow[2] wins the tie. Only pow[4] gives pow[3]'s branch more work.
            let off_best = (i2 == 3 && i == 3) || (i2 == 2 && i >= 4);
            let finality = if i2 > i || off_best {
                Some(TFLBlockFinality::CantBeFinalized)
            } else {
                Some(TFLBlockFinality::NotYetFinalized)
            };
            tf.push_instr_expect_pow_block_finality(&pow[i2].hash(), finality, 0);
        }
    }

    // The loop above stops at `pow[n - 1]`, but the last window below reaches `pow[n]`. Tail
    // Confirmation needs the block at the topmost header to be present, or validation defers
    // with `NeedsBlock`, so load it here. Nothing asserts on it: the
    // expectation loops cover `pow[0..n]`.
    tf.push_instr_load_pow(&pow[n], 0);

    const LINKS: &[usize] = &[1, 4, 6, 10, 13, 16];//, 18];
    for i in 0..LINKS.len() {
        // `pow[2]` and `pow[3]` are both children of `pow[1]`: the fork this test is built
        // around. A window containing both is not a chain, so it fails Tail Confirmation
        // (Trailing Finality ZIP). The first window is the only one that straddles the fork, and it
        // takes the main-chain blocks either side of the orphan instead. Its snapshot is still
        // `parent(pow[1]) = pow[0]`, so the finality this loop expects is unchanged.
        let window: Vec<Arc<Block>> = if LINKS[i] == 1 {
            vec![pow[1].clone(), pow[3].clone(), pow[4].clone()]
        } else {
            pow[LINKS[i]..LINKS[i] + 3].to_vec()
        };
        let bft = next_signed_pos(pos_h, fat_ptr, &window);
        push_decided_pos(&mut tf, &bft, 0);

        // Under Rule L1 of the Trailing Finality ZIP, `fin` follows `candidate(bc_best)`.
        // The best chain must cite the decision for its snapshot to advance local finality.
        // These blocks sit above `pow[n]`, so they change none of the expectations below.
        gen.next_block(&miner_addr);
        tf.push_instr_load_pow(&point_tip_at_bft(&mut gen, &bft.0.fat_ptr), 0);

        for i2 in 0..n {
            let finality = if i2 == 2 {
                // The branch the fork choice did not take.
                Some(TFLBlockFinality::CantBeFinalized)
            } else if i2 < LINKS[i] {
                // A TFC over `pow[k..k+3]` finalizes the PARENT of its deepest header --
                // the carried headers are the sigma confirmations above the snapshot -- so the
                // finalized run ends one block below the window, at pow[LINKS[i] - 1].
                Some(TFLBlockFinality::Finalized)
            } else {
                Some(TFLBlockFinality::NotYetFinalized)
            };
            tf.push_instr_expect_pow_block_finality(&pow[i2].hash(), finality, 0);
        }
    }

    test_bytes(tf.write_to_bytes());
}

/// A TFC assembled straight from PoW blocks, bypassing `TFC::new` and the header
/// count it enforces, with the fat pointer recomputed from the result so that the only thing wrong
/// with the block is what the test made wrong. The Tail Confirmation tests need blocks
/// `create_pos_and_ptr_to_finalize_pow` will not build.
fn pos_from_headers(
    bft_height: u32,
    parent_fat_ptr: FatPointerToTFC,
    pow_blocks: &[Arc<Block>],
) -> TFCAndFatPointerToItWrap {
    let block = with_history(TFC {
        version: TFC_VERSION,
        height: BftHeight(bft_height),
        previous_block_fat_ptr: parent_fat_ptr,
        fat_pointer_history_root: [0; 32],
        headers: pow_blocks
            .iter()
            .map(|b| zebrad::crosslink::bc_hdr_to_lrz(b.header.as_ref()))
            .collect(),
        slashforks: Vec::new(),
        do_not_include_until_bc_height: BlockHeight64(0),
    });
    TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(
        block,
        BftHeight64::from(BftHeight(bft_height)),
        u32::from(bft_height != 0),
        Certificate::EMPTY,
    ))
}

/// Genesis + `n` blocks from the standard test miner, each loaded into `tf` in order.
/// `pow[i]` is the block at height `i + 1`, so `pow[4]` is P5.
fn pow_chain_for(tf: &mut TF, n: usize) -> (BlockGen, Address, Vec<Arc<Block>>) {
    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen =
        BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    let mut pow = vec![gen.tip.clone()];
    for _ in 1..n {
        pow.push(gen.next_block(&miner_addr));
    }
    for block in &pow {
        tf.push_instr_load_pow(block, 0);
    }
    (gen, miner_addr, pow)
}

/// As `pow_chain_for`, starting from `bonded_start`, so a BFT genesis over it has a roster:
/// `pow[i]` is at height `i + 1 + BONDED_SHIFT`.
fn bonded_pow_chain_for(tf: &mut TF, n: usize) -> (BlockGen, Address, Vec<Arc<Block>>) {
    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = bonded_start(tf, network);
    let mut pow = vec![gen.tip.clone()];
    for _ in 1..n {
        pow.push(gen.next_block(&miner_addr));
        tf.push_instr_load_pow(&gen.tip, 0);
    }
    (gen, miner_addr, pow)
}

/// Tail Confirmation (Trailing Finality ZIP): `headers_bc` holds exactly `sigma` headers. One short is
/// not the tail of anything, and the shortfall is the only defect: the headers that are there are
/// consecutive and their blocks are on the chain.
#[test]
fn crosslink_reject_pos_block_with_lt_sigma_headers() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let sigma = HARNESS_PARAMETERS.bc_confirmation_depth_sigma as usize;
    let (_gen, _miner_addr, pow) = bonded_pow_chain_for(&mut tf, 8);

    // P5..P7 would be the sigma-block tail above P4; this stops one header short of it.
    let short = pos_from_headers(0, FatPointerToTFC::null(), &pow[4..3 + sigma]);
    assert_eq!(short.0.block.headers.len(), sigma - 1);
    push_decided_pos(&mut tf, &short, SHOULD_FAIL);
    tf.push_instr_expect_pos_chain_length(0, 0);

    test_bytes(tf.write_to_bytes());
}

/// Tail Confirmation (Trailing Finality ZIP): the `sigma` headers form a chain, each naming the one
/// below it. These are `sigma` real headers off one chain with a gap in the middle, so the count
/// is right and every block named is on the chain -- only the linkage is broken.
#[test]
fn crosslink_reject_pos_block_with_unlinked_headers() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    assert_eq!(
        HARNESS_PARAMETERS.bc_confirmation_depth_sigma, 3,
        "the header window below is written for sigma = 3"
    );
    let (_gen, _miner_addr, pow) = bonded_pow_chain_for(&mut tf, 8);

    // P5, P7, P8: P7 names P6 as its parent, not P5.
    let unlinked = pos_from_headers(
        0,
        FatPointerToTFC::null(),
        &[pow[4].clone(), pow[6].clone(), pow[7].clone()],
    );
    push_decided_pos(&mut tf, &unlinked, SHOULD_FAIL);
    tf.push_instr_expect_pos_chain_length(0, 0);

    test_bytes(tf.write_to_bytes());
}

/// Strict Linearity (Trailing Finality ZIP): `snapshot(parent(B)) ≺bc snapshot(B)`. The second block carries
/// the window one block lower than the first, so its snapshot is the first snapshot's parent --
/// below it on the same chain rather than above it.
#[test]
fn crosslink_reject_pos_block_that_regresses_the_snapshot() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (_gen, _miner_addr, pow) = bonded_pow_chain_for(&mut tf, 8);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    // Headers pow[4..7], so the snapshot is pow[3].
    let bft0 = next_signed_pos(pos_h, fat_ptr, &pow[4..7]);
    push_decided_pos(&mut tf, &bft0, 0);

    // Headers pow[3..6], so the snapshot is pow[2]. Everything else about the block is well formed:
    // the parent pointer, the height, the header window and the signatures are all what the chain
    // expects.
    let regressed = next_signed_pos(&mut pos_h.clone(), &mut fat_ptr.clone(), &pow[3..6]);
    push_decided_pos(&mut tf, &regressed, SHOULD_FAIL);
    tf.push_instr_expect_pos_chain_length(1, 0);

    test_bytes(tf.write_to_bytes());
}

/// A TFC at a version no node knows is refused, since no node could tell what its other fields
/// mean. The same block at the right version is accepted, so the version is the only thing wrong with
/// it.
#[test]
fn crosslink_reject_pos_block_above_the_latest_version() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (_gen, _miner_addr, pow) = bonded_pow_chain_for(&mut tf, 8);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft0 = next_signed_pos(pos_h, fat_ptr, &pow[4..7]);
    push_decided_pos(&mut tf, &bft0, 0);

    let at_version = |version: u32| {
        let mut block = create_pos_and_ptr_to_finalize_pow_at_round(*pos_h, fat_ptr.clone(), &pow[5..8], 1).0.block;
        block.version = version;
        let seed = synthetic_finalizer_seed(SUPPLIED_FINALIZER);
        let fat_ptr = signed_fat_pointer(&block, u64::from(*pos_h), 1, &roster_of(&[seed.as_bytes()]), &[seed.as_bytes()], &VoteNamespace::NIL);
        TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block, fat_ptr })
    };
    for version in [TFC_VERSION + 1, u32::MAX] {
        push_decided_pos(&mut tf, &at_version(version), SHOULD_FAIL);
        tf.push_instr_expect_pos_chain_length(1, 0);
    }
    push_decided_pos(&mut tf, &at_version(TFC_VERSION), 0);
    tf.push_instr_expect_pos_chain_length(2, 0);

    test_bytes(tf.write_to_bytes());
}

/// With no slashfork scheduled, a TFC's `do_not_include_until_bc_height` must equal its
/// parent's. Were a raised one decided, every honest block after it would inherit the value, and
/// at `u64::MAX` no PoW block could point at BFT again. The same block with the parent's value is
/// accepted, so the raise is the only thing wrong with it.
#[test]
fn crosslink_reject_pos_block_that_raises_do_not_include_without_a_slashfork() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (_gen, _miner_addr, pow) = bonded_pow_chain_for(&mut tf, 8);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft0 = next_signed_pos(pos_h, fat_ptr, &pow[4..7]);
    push_decided_pos(&mut tf, &bft0, 0);

    let with_do_not_include = |do_not_include: u64| {
        let mut block = create_pos_and_ptr_to_finalize_pow_at_round(*pos_h, fat_ptr.clone(), &pow[5..8], 1).0.block;
        block.do_not_include_until_bc_height = BlockHeight64(do_not_include);
        let seed = synthetic_finalizer_seed(SUPPLIED_FINALIZER);
        let fat_ptr = signed_fat_pointer(&block, u64::from(*pos_h), 1, &roster_of(&[seed.as_bytes()]), &[seed.as_bytes()], &VoteNamespace::NIL);
        TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block, fat_ptr })
    };
    for raised in [1, u64::MAX] {
        push_decided_pos(&mut tf, &with_do_not_include(raised), SHOULD_FAIL);
        tf.push_instr_expect_pos_chain_length(1, 0);
    }
    push_decided_pos(&mut tf, &with_do_not_include(0), 0);
    tf.push_instr_expect_pos_chain_length(2, 0);

    test_bytes(tf.write_to_bytes());
}

/// A slashfork in the node's config reaches BFT, not only the state service. At its certificate
/// height a TFC must carry it, set `do_not_include_until_bc_height` to its activation and be
/// signed under the namespace that folds it in, and the block the node would take with no slashfork
/// is refused. `_control` is the same scene with no slashfork configured: it takes that block and
/// refuses the one carrying the rule.
#[test]
fn crosslink_configured_slashfork_reaches_bft() {
    set_test_name(function_name!());
    configured_slashfork_scene(true);
}

#[test]
fn crosslink_configured_slashfork_reaches_bft_control() {
    set_test_name(function_name!());
    configured_slashfork_scene(false);
}

fn configured_slashfork_scene(configured: bool) {
    use zebra_chain::parameters::SlashForkConfig;
    use zebra_state::new_network::bft::namespace_for_bft_height;

    // A finalizer no scene bonds, so the rule changes no roster.
    let terminated = PubKeyID([0x5a; 32]);
    let rule = SlashForkConfig {
        // Config parsing wants the activation to start a staking day.
        pow_activation_height: BlockHeight64(2 * u64::from(zcash_primitives::transaction::STAKING_PERIOD)),
        bft_certificate_height: BftHeight64(1),
        terminated_finalizers: vec![terminated],
    };
    let mut tf = if configured {
        // Regtest with no parameters of its own is the harness's network, as `TF::new` builds it.
        let node_config = format!(
            "[network]\nnetwork = \"Regtest\"\n\n[[state.slashforks]]\npow_activation_height = {}\nbft_certificate_height = {}\nterminated_finalizers = [\"{}\"]\n",
            rule.pow_activation_height,
            rule.bft_certificate_height,
            terminated,
        );
        TF::new_with_node_config(&HARNESS_PARAMETERS, &node_config)
    } else {
        TF::new(&HARNESS_PARAMETERS)
    };
    let (_gen, _miner_addr, pow) = bonded_pow_chain_for(&mut tf, 8);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft0 = next_signed_pos(pos_h, fat_ptr, &pow[4..7]);
    push_decided_pos(&mut tf, &bft0, 0);

    // Height 1, carrying these slashforks, decided and proposed by SUPPLIED_FINALIZER in round 1
    // under the namespace they give the height.
    let at_height_1 = |slashforks: Vec<SlashForkConfig>| {
        let height = u64::from(*pos_h);
        let mut block = create_pos_and_ptr_to_finalize_pow_at_round(*pos_h, fat_ptr.clone(), &pow[5..8], 1).0.block;
        block.do_not_include_until_bc_height = slashforks.last().map_or(BlockHeight64(0), |rule| rule.pow_activation_height);
        let namespace = namespace_for_bft_height(&slashforks, BftHeight64(height));
        block.slashforks = slashforks;
        let seed = synthetic_finalizer_seed(SUPPLIED_FINALIZER);
        let fat_ptr = signed_fat_pointer(&block, height, 1, &roster_of(&[seed.as_bytes()]), &[seed.as_bytes()], &namespace);
        TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block, fat_ptr })
    };
    let plain = at_height_1(Vec::new());
    let carrying = at_height_1(vec![rule]);
    let (refused, accepted) = if configured { (plain, carrying) } else { (carrying, plain) };
    tf.push_instr_load_pos(&refused, SHOULD_FAIL);
    tf.push_instr_expect_pos_chain_length(1, 0);
    tf.push_instr_load_pos(&accepted, 0);
    tf.push_instr_expect_pos_chain_length(2, 0);

    test_bytes(tf.write_to_bytes());
}

/// A node decides BFT height 1 with no slash fork rule, then restarts with a rule configured at
/// that height. It comes back with the decision at height 1 gone and its state below kept,
/// refuses the TFC it held before, and takes the one that carries the rule. `_control` has the
/// rule from the start and never takes the first TFC.
#[test]
fn crosslink_slashfork_configured_at_a_decided_height_is_decided_again() {
    set_test_name(function_name!());
    slashfork_at_a_decided_height_scene(true);
}

#[test]
fn crosslink_slashfork_configured_at_a_decided_height_is_decided_again_control() {
    set_test_name(function_name!());
    slashfork_at_a_decided_height_scene(false);
}

fn slashfork_at_a_decided_height_scene(restart: bool) {
    use zebra_chain::parameters::SlashForkConfig;
    use zebra_state::new_network::bft::namespace_for_bft_height;

    let terminated = PubKeyID([0x5a; 32]);
    let rule = SlashForkConfig {
        pow_activation_height: BlockHeight64(2 * u64::from(zcash_primitives::transaction::STAKING_PERIOD)),
        bft_certificate_height: BftHeight64(1),
        terminated_finalizers: vec![terminated],
    };
    let node_config = format!(
        "[network]\nnetwork = \"Regtest\"\n\n[[state.slashforks]]\npow_activation_height = {}\nbft_certificate_height = {}\nterminated_finalizers = [\"{}\"]\n",
        rule.pow_activation_height,
        rule.bft_certificate_height,
        terminated,
    );
    let mut tf = if restart { TF::new(&HARNESS_PARAMETERS) } else { TF::new_with_node_config(&HARNESS_PARAMETERS, &node_config) };
    let (_gen, _miner_addr, pow) = bonded_pow_chain_for(&mut tf, 8);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft0 = next_signed_pos(pos_h, fat_ptr, &pow[4..7]);
    push_decided_pos(&mut tf, &bft0, 0);

    let at_height_1 = |slashforks: Vec<SlashForkConfig>| {
        let height = u64::from(*pos_h);
        let mut block = create_pos_and_ptr_to_finalize_pow_at_round(*pos_h, fat_ptr.clone(), &pow[5..8], 1).0.block;
        block.do_not_include_until_bc_height = slashforks.last().map_or(BlockHeight64(0), |rule| rule.pow_activation_height);
        let namespace = namespace_for_bft_height(&slashforks, BftHeight64(height));
        block.slashforks = slashforks;
        let seed = synthetic_finalizer_seed(SUPPLIED_FINALIZER);
        let fat_ptr = signed_fat_pointer(&block, height, 1, &roster_of(&[seed.as_bytes()]), &[seed.as_bytes()], &namespace);
        TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block, fat_ptr })
    };
    let plain = at_height_1(Vec::new());
    let carrying = at_height_1(vec![rule]);
    if restart {
        tf.push_instr_load_pos(&plain, 0);
        tf.push_instr_expect_pos_chain_length(2, 0);
        tf.push_instr_restart_with_config(false, &node_config);
    }
    tf.push_instr_expect_pos_chain_length(1, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_load_pos(&plain, SHOULD_FAIL);
    tf.push_instr_expect_pos_chain_length(1, 0);
    tf.push_instr_load_pos(&carrying, 0);
    tf.push_instr_expect_pos_chain_length(2, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_test_pow_to_pos_link() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = bonded_start(&mut tf, network);
    let mut pow = vec![gen.tip.clone()];

    for _ in 2..5 {
        pow.push(gen.next_block(&miner_addr));
        tf.push_instr_load_pow(&gen.tip, 0);
    }

    let bft = next_signed_pos(pos_h, fat_ptr, &pow[1..4]);
    push_decided_pos(&mut tf, &bft, 0);

    pow.push(gen.next_block(&miner_addr));
    point_tip_at_bft(&mut gen, &bft.0.fat_ptr);
    tf.push_instr_load_pow(&gen.tip, 0);

    pow.push(gen.next_block(&miner_addr));
    point_tip_at_bft(&mut gen, &bft.0.fat_ptr);
    tf.push_instr_load_pow(&gen.tip, 0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_reject_pow_chain_fork_that_is_competing_against_a_shorter_finalized_pow_chain() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = bonded_start(&mut tf, network);
    let mut pow = vec![gen.tip.clone()];

    for _ in 2..9 {
        pow.push(gen.next_block(&miner_addr));
        tf.push_instr_load_pow(&gen.tip, 0);
    }

    for i in 0..3 {
        let bft = next_signed_pos(pos_h, fat_ptr, &pow[2*i..2*i+3]);
        push_decided_pos(&mut tf, &bft, 0);
    }

    for _ in 9..10 {
        pow.push(gen.next_block(&miner_addr));
        tf.push_instr_load_pow(&gen.tip, 0);
    }
    let mut genb = gen.clone(); // fork

    let bft = next_signed_pos(pos_h, fat_ptr, &pow[6..9]);
    push_decided_pos(&mut tf, &bft, 0);

    for _ in 10..14 {
        pow.push(gen.next_block(&miner_addr));
        tf.push_instr_load_pow(&gen.tip, 0);
    }

    // Snapshot pow[9]: the block right above the fork point, so the fork conflicts with the
    // finalized chain. Its three headers are pow[10..13].
    let bft = next_signed_pos(pos_h, fat_ptr, &pow[10..13]);
    push_decided_pos(&mut tf, &bft, 0);

    // The next block cites that decision. Under Rule L1 of the Trailing Finality ZIP,
    // `fin` reaches pow[9] only once the best chain carries the fat pointer.
    // The fork below must conflict with `fin`.
    gen.next_block(&miner_addr);
    pow.push(point_tip_at_bft(&mut gen, &bft.0.fat_ptr));
    tf.push_instr_load_pow(pow.last().unwrap(), 0);

    // A second, distinct, valid transparent P2PKH miner (a different coinbase => different
    // block hashes, so the fork actually competes). Tex addresses are rejected by the
    // Ironwood v6 coinbase builder ("Address not supported for miner rewards").
    let miner_addr2 = zcash_keys::address::Address::Transparent(
        zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]),
    );
    // Refused at its first block; the rest wait on a parent that never commits.
    for i in 0..8 {
        let flags = if i == 0 { SHOULD_FAIL } else { SHOULD_DEFER };
        tf.push_instr_load_pow(&genb.next_block(&miner_addr2), flags);
    }
    tf.push_instr_expect_pow_chain_length(15 + BONDED_SHIFT, 0);

    test_bytes(tf.write_to_bytes());
}

// C2. Give each node a different child of the same TFC. The new PoW tip
// cites their common parent, so both nodes must finalize its snapshot.
fn same_citation_scene(start: usize) {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, miner, pow) = bonded_pow_chain_for(&mut tf, 15);
    let (mut height, mut ptr) = (0, FatPointerToTFC::null());
    let genesis = next_signed_pos(&mut height, &mut ptr, &pow[1..4]);
    push_decided_pos(&mut tf, &genesis, 0);
    gen.next_block(&miner);
    tf.push_instr_load_pow(&point_tip_at_bft(&mut gen, &ptr), 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[0].hash()), 0);

    let parent = next_signed_pos(&mut height, &mut ptr, &pow[7..10]);
    push_decided_pos(&mut tf, &parent, 0);
    let citation = ptr.clone();
    let child = next_signed_pos(&mut height, &mut ptr, &pow[start..start + 3]);
    push_decided_pos(&mut tf, &child, 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[0].hash()), 0);
    gen.next_block(&miner);
    tf.push_instr_load_pow(&point_tip_at_bft(&mut gen, &citation), 0);
    tf.push_instr_expect_pow_tip(&gen.tip.hash(), 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[6].hash()), 0);
    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_same_citation_left() {
    set_test_name(function_name!());
    same_citation_scene(10);
}

#[test]
fn crosslink_same_citation_right() {
    set_test_name(function_name!());
    same_citation_scene(11);
}

// C3. Both runs share the PoW prefix and genesis TFC. Supply different decisions at
// BFT height one. Their confirmation headers never become the node's best chain.
fn conflicting_decision_scene(branch: usize) {
    let network = regtest_network(&HARNESS_PARAMETERS);
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let miner = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = bonded_start(&mut tf, network);
    let mut common = vec![gen.tip.clone()];
    for _ in 0..5 {
        common.push(gen.next_block(&miner));
        tf.push_instr_load_pow(&gen.tip, 0);
    }
    let (mut height, mut ptr) = (0, FatPointerToTFC::null());
    let genesis = next_signed_pos_at_round(&mut height, &mut ptr, &common[1..4], 0);
    push_decided_pos(&mut tf, &genesis, 0);
    gen.next_block(&miner);
    common.push(point_tip_at_bft(&mut gen, &ptr));
    tf.push_instr_load_pow(&gen.tip, 0);
    tf.push_instr_expect_finalized_tip(Some(&common[0].hash()), 0);

    let reward = if branch == 1 { miner } else { diagram_fork_miner() };
    for _ in 0..branch {
        gen.next_block(&reward);
        tf.push_instr_load_pow(&point_tip_at_bft(&mut gen, &ptr), 0);
    }
    let mut proof = gen.clone();
    let sigma = HARNESS_PARAMETERS.bc_confirmation_depth_sigma as usize;
    let headers: Vec<_> = (0..sigma).map(|_| proof.next_block(&reward)).collect();
    let decision = next_signed_pos(&mut height, &mut ptr, &headers);
    push_decided_pos(&mut tf, &decision, 0);
    tf.push_instr_expect_finalized_tip(Some(&common[0].hash()), 0);

    // The tip cites its parent. With sigma = 3, fin is one below the fork or at it.
    gen.next_block(&reward);
    tf.push_instr_load_pow(&point_tip_at_bft(&mut gen, &ptr), 0);
    tf.push_instr_expect_pow_tip(&gen.tip.hash(), 0);
    let confirmed = common.len() + branch - sigma;
    tf.push_instr_expect_finalized_tip(Some(&common[confirmed].hash()), 0);
    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_conflicting_decision_left() {
    set_test_name(function_name!());
    conflicting_decision_scene(1);
}

#[test]
fn crosslink_conflicting_decision_right() {
    set_test_name(function_name!());
    conflicting_decision_scene(2);
}

// C1 and C4. Exercise the two directions of ancestry on the same fork.
#[test]
fn crosslink_bidirectional_ancestry() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, miner, mut pow) = bonded_pow_chain_for(&mut tf, 9);
    let mut alt = gen.clone();
    for _ in 0..7 {
        pow.push(gen.next_block(&miner));
        tf.push_instr_load_pow(&gen.tip, 0);
    }
    let mut other = Vec::new();
    for _ in 0..6 {
        other.push(alt.next_block(&diagram_fork_miner()));
        tf.push_instr_load_pow(&alt.tip, 0);
    }

    // Genesis and its first child share a snapshot. The next decision advances to pow[9].
    let (mut height, mut ptr) = (0, FatPointerToTFC::null());
    for _ in 0..2 {
        let tfc = next_signed_pos(&mut height, &mut ptr, &pow[1..4]);
        push_decided_pos(&mut tf, &tfc, 0);
    }
    let first = ptr.clone();
    let tfc = next_signed_pos(&mut height, &mut ptr, &pow[10..13]);
    push_decided_pos(&mut tf, &tfc, 0);
    let second = ptr.clone();

    // Reject the same snapshot, an earlier snapshot and a higher one on the other branch.
    for window in [&pow[10..13], &pow[9..12], &other[2..5]] {
        let invalid = next_signed_pos(&mut height.clone(), &mut ptr.clone(), window);
        tf.push_instr_check_pos(&invalid, SHOULD_FAIL);
    }
    let sibling = next_signed_pos(&mut height.clone(), &mut ptr.clone(), &pow[12..15]);
    tf.push_instr_check_pos(&sibling, 0);
    let tfc = next_signed_pos(&mut height, &mut ptr, &pow[11..14]);
    push_decided_pos(&mut tf, &tfc, 0);
    tf.push_instr_expect_pos_chain_length(4, 0);

    // Skip a TFC, then repeat the identical pointer. Both are valid.
    for citation in [&first, &ptr, &ptr] {
        gen.next_block(&miner);
        tf.push_instr_load_pow(&point_tip_at_bft(&mut gen, citation), 0);
    }
    for (i, citation) in [&second, &FatPointerToTFC::null()].into_iter().enumerate() {
        let mut bad = gen.clone();
        let reward = zcash_transparent::address::TransparentAddress::PublicKeyHash([2 + i as u8; 20]);
        bad.next_block(&Address::Transparent(reward));
        tf.push_instr_load_pow(&point_tip_at_bft(&mut bad, citation), SHOULD_FAIL);
    }
    // This sibling is absent from the node's local index, and it is at the BFT height the parent
    // cites without being the parent's TFC. Its leaf, made from the pointer's own bytes, cannot
    // extend the parent's pointer history whichever TFC arrives, so it is refused without it.
    let mut beside = gen.clone();
    beside.next_block(&Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash([4; 20])));
    tf.push_instr_load_pow(&point_tip_at_bft(&mut beside, &sibling.0.fat_ptr), SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("InvalidPointerHistory", 0);
    // The next TFC is absent too, but its leaf extends the parent's history: the block waits.
    let undecided = next_signed_pos(&mut height, &mut ptr, &pow[12..15]);
    gen.next_block(&miner);
    tf.push_instr_load_pow(&point_tip_at_bft(&mut gen, &undecided.0.fat_ptr), SHOULD_DEFER);
    tf.push_instr_expect_rejection_reason("UnavailablePointerHistory", 0);
    test_bytes(tf.write_to_bytes());
}

// R1. Keep the same decision across both switches and ask the real proposal host each time.
#[test]
fn crosslink_reorg_below_decided_snapshot() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let ask = |tf: &mut TF, tip: &BlockHash, fin: Option<&BlockHash>, proposal: Option<&BlockHash>| {
        tf.push_instr_expect_pow_tip(tip, 0);
        tf.push_instr_expect_finalized_tip(fin, 0);
        tf.push_instr_expect_proposal_snapshot(proposal, 0);
        tf.push_instr_expect_pow_tip(tip, 0);
        tf.push_instr_expect_finalized_tip(fin, 0);
        tf.push_instr_expect_pos_chain_length(4, 0);
    };

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let other = diagram_fork_miner();
    let mut gen = bonded_start(&mut tf, network);
    let mut pow = vec![gen.tip.clone()];

    // pow[0..9], common to both branches.
    for _ in 2..10 {
        pow.push(gen.next_block(&miner_addr));
        tf.push_instr_load_pow(&gen.tip, 0);
    }
    for i in 0..3 {
        let bft = next_signed_pos(pos_h, fat_ptr, &pow[i..i + 3]);
        push_decided_pos(&mut tf, &bft, 0);
    }

    let common = fat_ptr.clone();
    let mut alt = gen.clone();
    for _ in 0..5 {
        pow.push(gen.next_block(&miner_addr));
        tf.push_instr_load_pow(&gen.tip, 0);
    }
    // Decide pow[9] without citing it yet. The fork at pow[8] is still admissible.
    let decision = next_signed_pos(pos_h, fat_ptr, &pow[10..13]);
    push_decided_pos(&mut tf, &decision, 0);
    ask(&mut tf, &gen.tip.hash(), None, Some(&pow[10].hash()));

    // A higher snapshot on the competing branch cannot extend pow[9].
    for i in 0..7 {
        alt.next_block(&other);
        // Win first with a null pointer, then cite the earlier common decision.
        if i == 6 {
            point_tip_at_bft(&mut alt, &common);
        }
        tf.push_instr_load_pow(&alt.tip, 0);
    }
    tf.push_instr_expect_bft_dropped(false, None, 0);
    ask(&mut tf, &alt.tip.hash(), Some(&pow[1].hash()), None);

    // Return to the original branch and cite the decision so fin can advance.
    for i in 0..4 {
        gen.next_block(&miner_addr);
        if i == 3 {
            point_tip_at_bft(&mut gen, fat_ptr);
        }
        pow.push(gen.tip.clone());
        tf.push_instr_load_pow(&gen.tip, 0);
    }
    ask(&mut tf, &gen.tip.hash(), Some(&pow[9].hash()), Some(&pow[14].hash()));
    test_bytes(tf.write_to_bytes());
}

// The fork-choice floor of Rule F2 of the Trailing Finality ZIP: a decision does not move the node, `fin` does, and
// `fin` moves only where the best chain changes. The old shape of this test asserted the
// opposite -- that deciding a snapshot collapsed the node onto that branch -- which is the
// behaviour §4.3 replaces.
#[test]
fn crosslink_pow_follows_the_heaviest_chain_until_fin_moves_to_the_decided_branch() {
    set_test_name(function_name!());
    test_bytes(pow_branches_follow_the_decision(false, false));
}

#[test]
fn crosslink_fin_stays_on_the_decided_prefix_while_best_is_on_the_other_branch() {
    set_test_name(function_name!());
    *zebrad::crosslink::test_format::TEST_FINALIZED_BONDS.lock().unwrap() =
        Some(|state| state.db().all_bonds().collect());
    test_bytes(pow_branches_follow_the_decision(true, false));
}

/// A subscriber that misses an intermediate advance receives the latest durable
/// marker. Reopening the database must restore that same marker after an abort.
#[test]
fn crosslink_delayed_fin_watch_reports_latest_marker_across_restart() {
    set_test_name(function_name!());
    *zebrad::crosslink::test_format::TEST_FINALIZED_BONDS.lock().unwrap() =
        Some(|state| state.db().all_bonds().collect());
    test_bytes(pow_branches_follow_the_decision(true, true));
}

fn pow_branches_follow_the_decision(check_prefix: bool, delayed_watch: bool) -> Vec<u8> {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let read_prefix = |tf: &mut TF, tip: &BlockHash, fin: Option<&BlockHash>| {
        if check_prefix {
            tf.push_instr_expect_pow_tip(tip, 0);
            tf.push_instr_expect_finalized_tip(fin, 0);
            tf.push_instr_expect_pos_chain_length(4, 0);
        }
    };

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    // A second, distinct, valid transparent P2PKH miner (a different coinbase => different
    // block hashes, so the fork actually competes). Tex addresses are rejected by the
    // Ironwood v6 coinbase builder ("Address not supported for miner rewards").
    let miner_addr2 = zcash_keys::address::Address::Transparent(
        zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]),
    );
    let mut gen = bonded_start(&mut tf, network);
    let mut pow = vec![gen.tip.clone()];

    // pow[0..9], common to both branches.
    for _ in 2..10 {
        pow.push(gen.next_block(&miner_addr));
        tf.push_instr_load_pow(&gen.tip, 0);
    }
    for i in 0..3 {
        let bft = next_signed_pos(pos_h, fat_ptr, &pow[i..i + 3]);
        push_decided_pos(&mut tf, &bft, 0);
    }
    let common = fat_ptr.clone();

    // Branch A: the nine blocks after pow[8], the heaviest chain for most of this test.
    let mut genb = gen.clone(); // fork
    for _ in 10..19 {
        tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
    }
    tf.push_instr_expect_pow_chain_length(19 + BONDED_SHIFT, 0);

    // Branch B: a side chain of four blocks at the same heights, pow[9..13].
    for _ in 10..14 {
        pow.push(genb.next_block(&miner_addr2));
        tf.push_instr_load_pow(&genb.tip, 0);
    }
    tf.push_instr_expect_pow_chain_length(19 + BONDED_SHIFT, 0);

    if check_prefix {
        tf.push_instr_subscribe_fin_watch();
    }
    // Decide a bft-block whose snapshot is pow[9], branch B's first block: headers pow[10..13] put
    // the snapshot at their parent. Under §4.3 this moves `bft_final_snapshot` and nothing else
    // -- the node stays on branch A, and the decided block is not final on it.
    let bft = next_signed_pos(pos_h, fat_ptr, &pow[10..13]);
    push_decided_pos(&mut tf, &bft, 0);
    tf.push_instr_expect_pow_chain_length(19 + BONDED_SHIFT, 0);
    tf.push_instr_expect_pow_block_finality(
        &pow[9].hash(),
        Some(TFLBlockFinality::CantBeFinalized),
        0,
    );
    read_prefix(&mut tf, &gen.tip.hash(), None);
    if check_prefix {
        tf.push_instr_check_fin_watch(None);
    }

    // Branch A still extends, because `fin` is below the fork.
    gen.next_block(&miner_addr);
    if check_prefix {
        // Advance fin to the earlier common snapshot while best still excludes
        // the newest decision's snapshot.
        point_tip_at_bft(&mut gen, &common);
    }
    tf.push_instr_load_pow(&gen.tip, 0);
    tf.push_instr_expect_pow_chain_length(20 + BONDED_SHIFT, 0);
    if check_prefix {
        tf.push_instr_expect_pow_block_finality(&pow[9].hash(), Some(TFLBlockFinality::CantBeFinalized), 0);
    }
    read_prefix(&mut tf, &gen.tip.hash(), Some(&pow[1].hash()));
    if check_prefix && !delayed_watch {
        tf.push_instr_check_fin_watch(Some(&pow[1].hash()));
    }

    // Branch B overtakes: eight more blocks, the last of them citing the decided bft-block. Only
    // the tip's pointer matters, since `candidate` reads the best tip.
    for _ in 14..21 {
        pow.push(genb.next_block(&miner_addr2));
        tf.push_instr_load_pow(&genb.tip, 0);
    }
    genb.next_block(&miner_addr2);
    point_tip_at_bft(&mut genb, &bft.0.fat_ptr);
    pow.push(genb.tip.clone());
    tf.push_instr_load_pow(&genb.tip, 0);

    // Branch B is now the best chain and its tip cites the decision, so `fin` reaches pow[9].
    tf.push_instr_expect_pow_chain_length(22 + BONDED_SHIFT, 0);
    tf.push_instr_expect_pow_block_finality(&pow[9].hash(), Some(TFLBlockFinality::Finalized), 0);
    read_prefix(&mut tf, &genb.tip.hash(), Some(&pow[9].hash()));
    if check_prefix {
        // The earlier snapshot is still finalized but its exact inventory is
        // no longer the database's current inventory.
        tf.push_instr_expect_finalized_snapshot_staking(pow[1].hash(), SHOULD_FAIL);
        tf.push_instr_expect_finalized_snapshot_staking(pow[9].hash(), 0);
        tf.push_instr_check_fin_watch(Some(&pow[9].hash()));
    }

    // With `fin` on branch B, branch A is gone: a block extending it forks below the finalized
    // tip, which is the fork-choice floor as Zebra enforces it (§4.3, §6.3).
    tf.push_instr_load_pow(&gen.next_block(&miner_addr), SHOULD_DEFER);
    tf.push_instr_expect_pow_chain_length(22 + BONDED_SHIFT, 0);
    read_prefix(&mut tf, &genb.tip.hash(), Some(&pow[9].hash()));
    if check_prefix {
        tf.push_instr_check_fin_watch(None);
    }

    if delayed_watch {
        tf.push_instr_restart(true);
        tf.push_instr_expect_finalized_tip(Some(&pow[9].hash()), 0);
        tf.push_instr_expect_pow_tip(&genb.tip.hash(), 0);
        tf.push_instr_expect_pos_chain_length(4, 0);
    }

    tf.write_to_bytes()
}

/// The depth commit runs past a fork from the decided snapshot: the node drops BFT, records why in
/// its database before that commit, and keeps running as proof of work. Afterwards it asks for no
/// block on the dropped branch, decides nothing more, and still mines and commits on its own chain.
#[test]
fn crosslink_dropping_bft_at_the_reorg_depth_records_it_and_keeps_pow_running() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let miner_addr2 = zcash_keys::address::Address::Transparent(
        zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]),
    );
    let mut gen = bonded_start(&mut tf, network);
    let mut pow = vec![gen.tip.clone()];

    // pow[0..9], common to both branches.
    for _ in 2..10 {
        pow.push(gen.next_block(&miner_addr));
        tf.push_instr_load_pow(&gen.tip, 0);
    }
    for i in 0..2 {
        let bft = next_signed_pos(pos_h, fat_ptr, &pow[i..i + 3]);
        push_decided_pos(&mut tf, &bft, 0);
    }

    let first_citation = fat_ptr.clone(); // TFC 1 names pow[0].
    let common_decision = next_signed_pos(pos_h, fat_ptr, &pow[2..5]); // TFC 2 names pow[1].
    push_decided_pos(&mut tf, &common_decision, 0);

    // Branch B, the five blocks after pow[8]: pow[9..14], a side chain holding the snapshot that gets decided.
    let mut genb = gen.clone();
    for _ in 10..15 {
        pow.push(genb.next_block(&miner_addr2));
        tf.push_instr_load_pow(&genb.tip, 0);
    }
    // Branch A, eleven blocks at the same heights: the best chain.
    for _ in 10..21 {
        tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
    }

    // Decided: snapshot pow[9], branch B's first block.
    let decided = next_signed_pos(pos_h, fat_ptr, &pow[10..13]);
    push_decided_pos(&mut tf, &decided, 0);
    let decided_snapshot = pow[9].hash();
    // The next height on it, snapshot pow[10]. Checked, never stored.
    let next = next_signed_pos(&mut pos_h.clone(), &mut fat_ptr.clone(), &pow[11..14]);

    // Advance local fin to pow[0] before branch B falls outside the reorg limit.
    for _ in 21..REORG_LIMIT as usize + 9 {
        tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
    }
    gen.next_block(&miner_addr);
    tf.push_instr_load_pow(&point_tip_at_bft(&mut gen, &first_citation), 0);
    tf.push_instr_expect_pow_tip(&gen.tip.hash(), 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_check_pos(&next, 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[0].hash()), 0);

    // This commit discards branch B.
    gen.next_block(&miner_addr);
    tf.push_instr_load_pow(&point_tip_at_bft(&mut gen, &first_citation), 0);
    let depth_tip = gen.tip.hash();
    tf.push_instr_expect_pow_tip(&depth_tip, 0);
    tf.push_instr_expect_bft_dropped(true, Some(&decided_snapshot), 0);

    // A new process must recover the same reason for stopping BFT before doing more work.
    tf.push_instr_restart(true);
    tf.push_instr_expect_pow_tip(&depth_tip, 0);
    tf.push_instr_expect_bft_dropped(true, Some(&decided_snapshot), 0);

    // Pending because BFT is dropped, with no block named: nothing on the dropped branch can arrive.
    tf.push_instr_check_pos(&next, SHOULD_DEFER);
    tf.push_instr_expect_rejection_reason("pending: BftDropped", 0);
    push_decided_pos(&mut tf, &next, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("BFT is dropped", 0);
    tf.push_instr_expect_node_alive(0);

    // Citing the last decision on the common prefix would normally advance local fin.
    // Rule B4 freezes it even though the cited decision is still available.
    gen.next_block(&miner_addr);
    tf.push_instr_load_pow(&point_tip_at_bft(&mut gen, &common_decision.0.fat_ptr), 0);
    tf.push_instr_expect_pow_tip(&gen.tip.hash(), 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[0].hash()), 0);
    tf.push_instr_expect_pow_chain_length(REORG_LIMIT as usize + 12 + BONDED_SHIFT, 0);
    // Keep the template's time identical across recorder-mode runs.
    tf.push_instr_set_time((gen.tip.header.time.timestamp() + 70) as u64, 0);
    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_pow_chain_length(REORG_LIMIT as usize + 13 + BONDED_SHIFT, 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[0].hash()), 0);

    tf.push_instr_restart(false);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_bft_dropped(true, Some(&decided_snapshot), 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[0].hash()), 0);
    tf.push_instr_expect_pos_chain_length(4, 0);
    test_bytes(tf.write_to_bytes());
}

/// A height-0 TFC whose headers are `tail`'s, relinked onto a snapshot named by `snapshot`
/// that no chain holds, with every header's difficulty set to `bits`.
fn pos_on_a_snapshot_nobody_holds(tail: &[Arc<Block>], snapshot: [u8; 32], bits: Option<u32>) -> TFCAndFatPointerToItWrap {
    use zcash_primitives::block::BlockHash as BcBlockHash;
    let mut headers: Vec<_> = tail.iter().map(|b| zebrad::crosslink::bc_hdr_to_lrz(b.header.as_ref())).collect();
    for i in 0..headers.len() {
        if let Some(bits) = bits {
            headers[i].bits = bits;
        }
        headers[i].prev_block = if i == 0 { BcBlockHash(snapshot) } else { BcBlockHash::from_header_data(&headers[i - 1]) };
    }
    let block = TFC::new(&HARNESS_PARAMETERS, TFC_VERSION, BftHeight(0), FatPointerToTFC::null(), headers, Vec::new(), BlockHeight64(0)).expect("sigma linked headers");
    let block = with_history(block);
    TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(block, BftHeight64(0), 0, Certificate::EMPTY))
}

/// Proposals naming snapshots that do not exist cannot stall PoW sync. Each one this node
/// validates asks peers for its snapshot by hash; more of them than one peer has download slots
/// used to take every slot, so the next real block was never requested. The wanted set is capped
/// and by-hash requests hold only a share of the budget, so the real block still arrives. A tail
/// whose own headers fail is refused before anything is asked for.
#[test]
fn crosslink_bogus_bft_snapshots_do_not_stall_pow_sync() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, miner, pow) = pow_chain_for(&mut tf, 10);

    let mut over_the_limit = [0xeeu8; 32];
    over_the_limit[0] = 0;
    tf.push_instr_check_pos(&pos_on_a_snapshot_nobody_holds(&pow[2..5], over_the_limit, Some(0x217f_ffff)), SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("rejected", 0);

    for n in 0..40u8 {
        let mut snapshot = [n; 32];
        snapshot[31] = 0xa5;
        tf.push_instr_check_pos(&pos_on_a_snapshot_nobody_holds(&pow[2..5], snapshot, None), SHOULD_DEFER);
    }
    tf.push_instr_recv_pow(&gen.next_block(&miner), 0, 0);
    tf.push_instr_expect_pow_chain_length(pow.len() + 2, 0);

    test_bytes(tf.write_to_bytes());
}

/// The bound on wanted snapshots still lets a real one through: a proposal whose snapshot this
/// node lacks asks for it by hash, a peer serves it, and the proposal then validates.
#[test]
fn crosslink_missing_bft_snapshot_is_fetched_by_hash() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (gen, _, pow) = pow_chain_for(&mut tf, 10);
    let miner2 = zcash_keys::address::Address::Transparent(
        zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]),
    );
    // A side branch off the tip that the node has not seen.
    let mut genb = gen.clone();
    let side: Vec<Arc<Block>> = (0..4).map(|_| genb.next_block(&miner2)).collect();
    let proposal = create_pos_and_ptr_to_finalize_pow(0, FatPointerToTFC::null(), &side[1..4]);
    assert_eq!(pow.len(), 10);

    tf.push_instr_check_pos(&proposal, SHOULD_DEFER);
    tf.push_instr_expect_rejection_reason("NeedsBlock", 0);
    tf.push_instr_recv_pow(&side[0], 0, 0);
    tf.push_instr_check_pos(&proposal, 0);

    test_bytes(tf.write_to_bytes());
}

/// Intrinsic refusal precedes an unresolved parent certificate. A second, valid
/// certificate for the same parent becomes usable when its signatures arrive.
#[test]
fn crosslink_tfc_intrinsic_refusal_precedes_missing_parent_certificate() {
    set_test_name(function_name!());
    tfc_parent_certificate_context_scene(TfcParentFault::HeaderWork);
}

/// An unsupported version is an intrinsic failure even when parent signatures are absent.
#[test]
fn crosslink_tfc_unsupported_version_precedes_missing_parent_certificate() {
    set_test_name(function_name!());
    tfc_parent_certificate_context_scene(TfcParentFault::UnsupportedVersion);
}

/// An unscheduled slash-fork list is invalid before parent signatures are available.
#[test]
fn crosslink_tfc_unscheduled_slashfork_precedes_missing_parent_certificate() {
    set_test_name(function_name!());
    tfc_parent_certificate_context_scene(TfcParentFault::UnscheduledSlashfork);
}

/// A scheduled activation bound is known independently of parent signatures.
#[test]
fn crosslink_tfc_wrong_scheduled_activation_precedes_missing_parent_certificate() {
    set_test_name(function_name!());
    tfc_parent_certificate_context_scene(TfcParentFault::ScheduledActivation);
}

/// TF2 takes the maximum when two slash forks share one BFT certificate height.
#[test]
fn crosslink_tfc_requires_greatest_scheduled_activation() {
    set_test_name(function_name!());
    tfc_parent_certificate_context_scene(TfcParentFault::LowerScheduledActivation);
}

/// Too few carried headers are intrinsically invalid before parent signatures arrive.
#[test]
fn crosslink_tfc_short_tail_precedes_missing_parent_certificate() {
    set_test_name(function_name!());
    tfc_parent_certificate_context_scene(TfcParentFault::ShortTail);
}

/// A fully linked but overlong tail is intrinsically invalid before parent signatures arrive.
#[test]
fn crosslink_tfc_long_tail_precedes_missing_parent_certificate() {
    set_test_name(function_name!());
    tfc_parent_certificate_context_scene(TfcParentFault::LongTail);
}

/// A broken last adjacency is intrinsic even when parent signatures are absent.
#[test]
fn crosslink_tfc_broken_tail_linkage_precedes_missing_parent_certificate() {
    set_test_name(function_name!());
    tfc_parent_certificate_context_scene(TfcParentFault::HeaderLinkage);
}

/// With no scheduled slash fork, the inherited inclusion bound needs the parent
/// certificate. Missing signatures defer both candidates; full evidence separates them.
#[test]
fn crosslink_tfc_parent_inclusion_bound_waits_for_certificate() {
    set_test_name(function_name!());
    tfc_parent_certificate_context_scene(TfcParentFault::InheritedInclusionBound);
}

enum TfcParentFault {
    HeaderWork,
    UnsupportedVersion,
    UnscheduledSlashfork,
    ScheduledActivation,
    LowerScheduledActivation,
    InheritedInclusionBound,
    ShortTail,
    LongTail,
    HeaderLinkage,
}

fn tfc_parent_certificate_context_scene(fault: TfcParentFault) {
    let rule = zebra_chain::parameters::SlashForkConfig {
        pow_activation_height: BlockHeight64(
            2 * u64::from(zcash_primitives::transaction::STAKING_PERIOD),
        ),
        bft_certificate_height: BftHeight64(2),
        terminated_finalizers: vec![PubKeyID([0x5a; 32])],
    };
    let two_rules = matches!(&fault, TfcParentFault::LowerScheduledActivation);
    let scheduled = two_rules || matches!(&fault, TfcParentFault::ScheduledActivation);
    let mut schedule = vec![rule.clone()];
    if two_rules {
        let mut second = rule.clone();
        second.pow_activation_height = BlockHeight64(3 * u64::from(zcash_primitives::transaction::STAKING_PERIOD));
        second.terminated_finalizers = vec![PubKeyID([0x5b; 32])];
        schedule.push(second);
    }
    let contextual = matches!(&fault, TfcParentFault::InheritedInclusionBound);
    let header_linkage = matches!(&fault, TfcParentFault::HeaderLinkage);
    let header_count_kind = match &fault {
        TfcParentFault::ShortTail => Some("short"),
        TfcParentFault::LongTail => Some("long"),
        _ => None,
    };
    let mut tf = if scheduled {
        let mut config = String::from("[network]\nnetwork = \"Regtest\"\n");
        for entry in &schedule {
            config.push_str(&format!(
                r#"
[[state.slashforks]]
pow_activation_height = {}
bft_certificate_height = {}
terminated_finalizers = ["{}"]
"#,
                entry.pow_activation_height, entry.bft_certificate_height, entry.terminated_finalizers[0],
            ));
        }
        TF::new_with_node_config(&HARNESS_PARAMETERS, &config)
    } else {
        TF::new(&HARNESS_PARAMETERS)
    };
    let (mut gen, miner, pow) = bonded_six_blocks(&mut tf, regtest_network(&HARNESS_PARAMETERS));
    let successor = if matches!(&fault, TfcParentFault::LongTail) {
        // Extend the very same chain beyond the valid tail. Other cases retain
        // their original input bytes and do not load an additional block.
        let block = gen.next_block(&miner);
        tf.push_instr_load_pow(&block, 0);
        Some(zebrad::crosslink::bc_hdr_to_lrz(block.header.as_ref()))
    } else {
        None
    };
    let (height, pointer) = (&mut 0, &mut FatPointerToTFC::null());
    let genesis = next_signed_pos_at_round(height, pointer, &pow[1..4], 0);
    push_decided_pos(&mut tf, &genesis, 0);
    let parent = next_signed_pos_at_round(height, pointer, &pow[2..5], 0);
    push_decided_pos(&mut tf, &parent, 0);

    let seed = synthetic_finalizer_seed(SUPPLIED_FINALIZER);
    let alternate = signed_fat_pointer(
        &parent.0.block,
        1,
        1,
        &roster_of(&[seed.as_bytes()]),
        &[seed.as_bytes()],
        &VoteNamespace::NIL,
    );
    assert!(!alternate.is_same(&parent.0.fat_ptr));
    let mut unresolved = alternate.clone();
    unresolved.certificate = unresolved.certificate.without_signatures();
    if contextual || header_count_kind.is_some() || header_linkage {
        assert!(alternate.certificate.holds_signatures());
        assert!(!unresolved.certificate.holds_signatures());
    }
    let mut valid = create_pos_and_ptr_to_finalize_pow_at_round(2, unresolved, &pow[3..6], 0)
        .0
        .block;
    if scheduled {
        valid.do_not_include_until_bc_height = schedule.last().unwrap().pow_activation_height;
        valid.slashforks = schedule;
    }
    let mut intrinsic = valid.clone();
    match fault {
        TfcParentFault::HeaderWork => {
            intrinsic.headers.last_mut().expect("sigma headers").bits = 0x217f_ffff;
        }
        TfcParentFault::UnsupportedVersion => intrinsic.version = TFC_VERSION + 1,
        TfcParentFault::UnscheduledSlashfork => {
            intrinsic.do_not_include_until_bc_height = rule.pow_activation_height;
            intrinsic.slashforks.push(rule);
        }
        TfcParentFault::ScheduledActivation => {
            intrinsic.do_not_include_until_bc_height = BlockHeight64(0);
        }
        TfcParentFault::LowerScheduledActivation => {
            // Only the chosen bound changes. Both candidates carry the complete schedule.
            intrinsic.do_not_include_until_bc_height = rule.pow_activation_height;
            assert!(intrinsic.do_not_include_until_bc_height < valid.do_not_include_until_bc_height);
        }
        TfcParentFault::InheritedInclusionBound => {
            assert!(valid.slashforks.is_empty());
            assert_eq!(valid.do_not_include_until_bc_height, parent.0.block.do_not_include_until_bc_height);
            intrinsic.do_not_include_until_bc_height = BlockHeight64(
                parent.0.block.do_not_include_until_bc_height.0 + 1,
            );
        }
        TfcParentFault::ShortTail => {
            intrinsic.headers.pop().expect("valid sigma tail");
        }
        TfcParentFault::LongTail => {
            intrinsic.headers.push(successor.expect("known linked successor"));
        }
        TfcParentFault::HeaderLinkage => {
            let different = zcash_primitives::block::BlockHash([0x5b; 32]);
            let last = intrinsic.headers.last_mut().expect("valid sigma tail");
            assert_ne!(last.prev_block, different);
            last.prev_block = different;
        }
    }
    if header_count_kind.is_some() || header_linkage {
        let sigma = HARNESS_PARAMETERS.bc_confirmation_depth_sigma as usize;
        assert_eq!(valid.headers.len(), sigma);
        let expected_count = match header_count_kind {
            Some("short") => sigma - 1,
            Some("long") => sigma + 1,
            _ => sigma,
        };
        assert_eq!(intrinsic.headers.len(), expected_count);
        assert_eq!(intrinsic.snapshot_block_hash(), valid.snapshot_block_hash());
        let broken = intrinsic.headers.windows(2).filter(|pair| {
            pair[1].prev_block != zcash_primitives::block::BlockHash::from_header_data(&pair[0])
        }).count();
        assert_eq!(broken, usize::from(header_linkage));
        if header_linkage {
            let mut restored = intrinsic.clone();
            restored.headers.last_mut().unwrap().prev_block = valid.headers.last().unwrap().prev_block;
            assert_eq!(restored, valid, "only the last predecessor hash changed");
        }
        assert_ne!(intrinsic.blake3_hash(), valid.blake3_hash());
        let mut with_full_parent = intrinsic.clone();
        with_full_parent.previous_block_fat_ptr = alternate.clone();
        assert_eq!(intrinsic.blake3_hash(), with_full_parent.blake3_hash());
        assert_eq!(intrinsic.fat_pointer_history_root, valid.fat_pointer_history_root);
        assert_eq!(TFC::from_canonical_bytes(&intrinsic.zcash_serialize_to_vec().unwrap()), Some(intrinsic.clone()));
        assert!(intrinsic.to_proposal_bytes().is_err(), "a proposal needs its parent's signatures");
        let proposal = with_full_parent.to_proposal_bytes().unwrap();
        assert_eq!(TFC::from_proposal_bytes(&proposal), Some(with_full_parent));
        if let Some(kind) = header_count_kind {
            println!("P121 HeaderCount {kind} {sigma} {} {}", intrinsic.headers.len(), valid.headers.len());
        } else {
            println!("P121 HeaderLinkage {sigma} {} {broken}", intrinsic.headers.len());
        }
    }
    let valid = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(
        valid,
        BftHeight64(2),
        0,
        Certificate::EMPTY,
    ));
    let intrinsic = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(
        intrinsic,
        BftHeight64(2),
        0,
        Certificate::EMPTY,
    ));
    let faulty_role = if contextual { "contextual" } else { "intrinsic" };
    for (role, candidate) in [(faulty_role, &intrinsic), ("valid", &valid)] {
        if two_rules {
            let [low, high] = candidate.0.block.slashforks.as_slice() else {
                panic!("fixture must carry two slash forks");
            };
            assert_eq!(low.bft_certificate_height, high.bft_certificate_height);
            println!("P121 ScheduledBounds {} {} {} {}", candidate.0.block.blake3_hash(),
                     low.pow_activation_height.0, high.pow_activation_height.0,
                     candidate.0.block.do_not_include_until_bc_height.0);
        }
        println!(
            "P121 ParentCandidate {role} {}",
            candidate.0.block.blake3_hash()
        );
    }
    let check_digest = |tf: &mut TF, candidate: &TFCAndFatPointerToItWrap, flags| {
        let bytes = candidate.0.block.zcash_serialize_to_vec().expect("fixture serializes");
        tf.push_instr_ex(TFInstr::CHECK_POS, flags, &bytes, [1, 0]);
    };
    if contextual {
        tf.push_instr_expect_pos_chain_tip(2, parent.0.block.blake3_hash(), 0);
    }
    check_digest(&mut tf, &intrinsic, if contextual { SHOULD_DEFER } else { SHOULD_FAIL });
    tf.push_instr_expect_rejection_reason(if contextual { "CertificateUnproven" } else { "rejected" }, 0);
    check_digest(&mut tf, &valid, SHOULD_DEFER);
    tf.push_instr_expect_rejection_reason("CertificateUnproven", 0);

    let mut resolved = valid.0.block.clone();
    resolved.previous_block_fat_ptr = alternate.clone();
    let resolved = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(
        resolved,
        BftHeight64(2),
        0,
        Certificate::EMPTY,
    ));
    assert_eq!(valid.0.block.blake3_hash(), resolved.0.block.blake3_hash());
    tf.push_instr_check_pos(&resolved, 0);
    if contextual {
        // Supply the complete alternate parent explicitly; the final rejection
        // must not depend on whether the preceding check populated a cache.
        let mut resolved_fault = intrinsic.0.block.clone();
        resolved_fault.previous_block_fat_ptr = alternate;
        let resolved_fault = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(
            resolved_fault, BftHeight64(2), 0, Certificate::EMPTY,
        ));
        assert_eq!(intrinsic.0.block.blake3_hash(), resolved_fault.0.block.blake3_hash());
        assert_ne!(valid.0.block.blake3_hash(), intrinsic.0.block.blake3_hash());
        tf.push_instr_check_pos(&resolved_fault, SHOULD_FAIL);
    } else {
        check_digest(&mut tf, &intrinsic, SHOULD_FAIL);
    }
    tf.push_instr_expect_rejection_reason("rejected", 0);
    if contextual {
        tf.push_instr_expect_pos_chain_tip(2, parent.0.block.blake3_hash(), 0);
        tf.push_instr_expect_node_alive(0);
    }
    test_bytes(tf.write_to_bytes());
}

/// One withheld snapshot separates intrinsic validity from contextual validity. The fixture's
/// Regtest mode disables Equihash and target work, while retaining difficulty and time checks.
#[test]
fn crosslink_tfc_snapshot_context_controls_validation() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (gen, _, _) = pow_chain_for(&mut tf, 10);
    let miner = Address::Transparent(
        zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]),
    );
    let mut branch = gen.clone();
    let side: Vec<Arc<Block>> = (0..4).map(|_| branch.next_block(&miner)).collect();
    let valid = create_pos_and_ptr_to_finalize_pow(0, FatPointerToTFC::null(), &side[1..4]);
    let snapshot = side[0].hash();

    // Changing only the final header leaves every predecessor link intact and keeps the
    // same snapshot. Each changed TFC gets its own correctly bound unsigned fixture pointer.
    let mut intrinsic = valid.0.block.clone();
    intrinsic.headers.last_mut().expect("the fixture carries sigma headers").bits = 0x217f_ffff;
    let intrinsic = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(
        intrinsic, BftHeight64(0), 0, Certificate::EMPTY,
    ));
    let mut contextual = valid.0.block.clone();
    contextual.headers.last_mut().expect("the fixture carries sigma headers").time = 0;
    let contextual = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(
        contextual, BftHeight64(0), 0, Certificate::EMPTY,
    ));
    for (role, candidate) in [("valid", &valid), ("intrinsic", &intrinsic), ("contextual", &contextual)] {
        assert_eq!(candidate.0.block.snapshot_block_hash().0, snapshot.0);
        println!("P121 Candidate {role} {} {snapshot}", candidate.0.block.blake3_hash());
    }
    assert_ne!(valid.0.block.blake3_hash(), intrinsic.0.block.blake3_hash());
    assert_ne!(valid.0.block.blake3_hash(), contextual.0.block.blake3_hash());
    assert_ne!(intrinsic.0.block.blake3_hash(), contextual.0.block.blake3_hash());

    // Exercise intrinsic refusal first, before a context-dependent check can request the
    // shared snapshot. The harness records independently observed verdicts in this order.
    tf.push_instr_check_pos(&intrinsic, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("rejected", 0);
    tf.push_instr_check_pos(&contextual, SHOULD_DEFER);
    tf.push_instr_expect_rejection_reason(
        &format!("{:?}", tenderlink::TMStatusReason::NeedsBlock {
            hash: zcash_primitives::block::BlockHash(snapshot.0),
        }),
        0,
    );
    tf.push_instr_check_pos(&valid, SHOULD_DEFER);
    tf.push_instr_expect_rejection_reason(
        &format!("{:?}", tenderlink::TMStatusReason::NeedsBlock {
            hash: zcash_primitives::block::BlockHash(snapshot.0),
        }),
        0,
    );
    tf.push_instr_recv_pow(&side[0], 0, 0);
    tf.push_instr_check_pos(&intrinsic, SHOULD_FAIL);
    tf.push_instr_check_pos(&contextual, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("rejected", 0);
    tf.push_instr_check_pos(&valid, 0);

    test_bytes(tf.write_to_bytes());
}

// Last Final Snapshot (Trailing Finality ZIP): a bc-block may cite a bft-block only if its own
// ancestry contains that bft-block's snapshot. The test needs the decided snapshot to sit on a
// branch the citing block is not on, which is possible only now that deciding does not commit.
#[test]
fn crosslink_reject_pow_block_citing_a_snapshot_off_its_own_chain() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let miner_addr2 = zcash_keys::address::Address::Transparent(
        zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]),
    );
    let mut gen = bonded_start(&mut tf, network);
    let mut pow = vec![gen.tip.clone()];

    // pow[0..9], common to both branches.
    for _ in 2..10 {
        pow.push(gen.next_block(&miner_addr));
        tf.push_instr_load_pow(&gen.tip, 0);
    }
    for i in 0..3 {
        let bft = next_signed_pos(pos_h, fat_ptr, &pow[i..i + 3]);
        push_decided_pos(&mut tf, &bft, 0);
    }

    // Branch A, the four blocks after pow[8]: the best chain, and the one that will cite the bft-block.
    let mut genb = gen.clone(); // fork
    for _ in 10..14 {
        tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
    }

    // Branch B, at the same heights: pow[9..13], holding the snapshot that gets decided.
    for _ in 10..14 {
        pow.push(genb.next_block(&miner_addr2));
        tf.push_instr_load_pow(&genb.tip, 0);
    }

    let bft = next_signed_pos(pos_h, fat_ptr, &pow[10..13]);
    push_decided_pos(&mut tf, &bft, 0);
    tf.push_instr_expect_pos_chain_length(4, 0);

    // Branch A's next block cites a bft-block whose snapshot is branch B's pow[9]. It is σ + 1
    // above that snapshot, so only Last Final Snapshot can refuse it.
    gen.next_block(&miner_addr);
    point_tip_at_bft(&mut gen, &bft.0.fat_ptr);
    tf.push_instr_load_pow(&gen.tip, SHOULD_FAIL);
    tf.push_instr_expect_pow_chain_length(14 + BONDED_SHIFT, 0);

    test_bytes(tf.write_to_bytes());
}

// NOTE: this is very similar to the RPC get_block_template code
#[derive(Clone, Debug)]
struct BlockGen {
    network: Network,
    // NOTE: these roots need updating if we include shielded transactions
    sapling_root: sapling::tree::Root,
    orchard_root: orchard::tree::Root,
    // The Ironwood notes that fund bonds, and their tree, up to and including the tip.
    ironwood: IronwoodCoins,

    history_tree: HistoryTree,

    // The certificates cited up to the tip's parent, which is where `history_tree` ends too.
    pointer_history: History,

    tip: Arc<Block>,

    // Every output of every generated block not yet spent by a generated block, so a block's
    // coinbase can include its transactions' fees and a test can find coinbase to spend.
    utxos: std::collections::HashMap<zebra_chain::transparent::OutPoint, zebra_chain::transparent::Utxo>,

    // The fixture finalizers (`fixture_finalizer`) whose hot keys a generated block has certified.
    certified: Vec<PubKeyID>,
}

impl BlockGen {
    const REGTEST_GENESIS_HASH: BlockHash = BlockHash([
        0x27, 0xe3, 0x01, 0x34, 0xd6, 0x20, 0xe9, 0xfe, 0x61, 0xf7, 0x19, 0x93, 0x83, 0x20, 0xba,
        0xb6, 0x3e, 0x7e, 0x72, 0xc9, 0x1b, 0x5e, 0x23, 0x02, 0x56, 0x76, 0xf9, 0x0e, 0xd8, 0x11,
        0x9f, 0x02,
    ]);

    #[allow(dead_code)]
    pub fn init_regtest_at_tip(tip: Arc<Block>) -> Self {
        let mut gen = BlockGen {
            network: regtest_network(&zcash_primitives::bft::PROTOTYPE_PARAMETERS),
            sapling_root: sapling::tree::NoteCommitmentTree::default().root(),
            orchard_root: orchard::tree::NoteCommitmentTree::default().root(),
            ironwood: IronwoodCoins::default(),
            history_tree: HistoryTree::default(),
            pointer_history: History::new(Layer::Pow),
            tip: tip.clone(),
            utxos: Default::default(),
            certified: Vec::new(),
        };
        gen.record_block(&tip);
        gen
    }

    pub fn init_at_genesis_plus_1(
        network: Network,
        genesis_hash: BlockHash,
        miner_addr: &Address,
    ) -> Self {
        Self::init_at_genesis_plus_1_with_txs(network, genesis_hash, miner_addr, &[])
    }

    pub fn init_at_genesis_plus_1_with_txs(
        network: Network,
        genesis_hash: BlockHash,
        miner_addr: &Address,
        extra_txs: &[Arc<Transaction>],
    ) -> Self {
        let history_tree = HistoryTree::default();
        let pointer_history = History::new(Layer::Pow);
        let time = chrono::DateTime::<Utc>::from_timestamp(1758127904, 0).expect("valid time");

        // Regtest difficulty is constant; Ironwood v6 expects the same threshold for the
        // first block after genesis as for every later block (the old special-cased value is
        // now rejected as InvalidDifficultyThreshold).
        let difficulty_threshold =
            CompactDifficulty::from_bytes_in_display_order(&[0x20, 0x0f, 0x0f, 0x0f]).unwrap();

        // Nothing precedes this block but genesis, so its transactions spend nothing and pay no fee.
        let mut certified = Vec::new();
        let extra_txs = &with_fixture_certificates(&network, BlockHeight(1), &mut certified, extra_txs);
        let tip = BlockGen::create_block(
            &network,
            miner_addr,
            BlockHeight(1),
            genesis_hash,
            time,
            &history_tree,
            &pointer_history,
            difficulty_threshold,
            extra_txs,
            zebra_chain::amount::Amount::zero(),
            0,
        );
        let mut gen = BlockGen {
            network,
            history_tree,
            pointer_history,
            sapling_root: sapling::tree::NoteCommitmentTree::default().root(),
            orchard_root: orchard::tree::NoteCommitmentTree::default().root(),
            ironwood: IronwoodCoins::default(),
            tip: tip.clone(),
            utxos: Default::default(),
            certified,
        };
        gen.record_block(&tip);
        gen
    }

    /// Records `block`'s outputs and notes as unspent and removes those it spends.
    fn record_block(&mut self, block: &Block) {
        self.ironwood.push_block(block);
        let height = block.coinbase_height().expect("generated blocks have a height");
        for tx in &block.transactions {
            for outpoint in tx.spent_outpoints() {
                self.utxos.remove(&outpoint);
            }
            let hash = tx.hash();
            for (index, output) in tx.outputs().iter().enumerate() {
                self.utxos.insert(
                    zebra_chain::transparent::OutPoint::from_usize(hash, index),
                    zebra_chain::transparent::Utxo::new(output.clone(), height, tx.is_coinbase()),
                );
            }
        }
    }

    /// The total fee `txs` pay, which the block's coinbase must include (NU6 onward requires its
    /// outputs to equal the subsidy plus the fees exactly). A transaction whose value doesn't
    /// balance contributes nothing: tests build such transactions to check they are rejected. So
    /// does one that spends an output this generator does not hold, an output already spent for
    /// one: `value_balance` panics on a missing output, it does not return an error.
    fn fees(&self, txs: &[Arc<Transaction>]) -> zebra_chain::amount::Amount<zebra_chain::amount::NonNegative> {
        let mut total = zebra_chain::amount::Amount::zero();
        // A transaction may spend an earlier one in the same block, so each one's outputs join
        // the spendable set before the next is priced.
        let mut utxos = self.utxos.clone();
        let height = BlockHeight(self.tip.coinbase_height().expect("generated blocks have a height").0 + 1);
        for tx in txs {
            let spends_an_unheld_output = tx.inputs().iter()
                .filter_map(|input| input.outpoint())
                .any(|outpoint| !utxos.contains_key(&outpoint));
            if !spends_an_unheld_output {
                if let Some(fee) = tx.value_balance(&utxos).ok().and_then(|balance| balance.remaining_transaction_value().ok()) {
                    total = (total + fee).expect("test fees fit in an amount");
                }
            }
            let hash = tx.hash();
            for (index, output) in tx.outputs().iter().enumerate() {
                let outpoint = zebra_chain::transparent::OutPoint { hash, index: index as u32 };
                utxos.insert(outpoint, zebra_chain::transparent::Utxo::new(output.clone(), height, false));
            }
        }
        total
    }

    /// The unspent coinbase outputs paying `key` that the next block may spend, oldest first.
    fn mature_coinbases_for(&self, key: &TestKey) -> Vec<(zebra_chain::transparent::OutPoint, zebra_chain::transparent::Output)> {
        let next_height = self.tip.coinbase_height().expect("generated blocks have a height").0 + 1;
        let lock_script = key.lock_script();
        let mut matured: Vec<_> = self
            .utxos
            .iter()
            .filter(|(_, utxo)| {
                utxo.from_coinbase
                    && utxo.output.lock_script == lock_script
                    && next_height >= utxo.height.0 + zebra_chain::transparent::MIN_TRANSPARENT_COINBASE_MATURITY
            })
            .collect();
        matured.sort_by_key(|(outpoint, utxo)| (utxo.height, outpoint.hash.0, outpoint.index));
        matured.into_iter().map(|(outpoint, utxo)| (*outpoint, utxo.output.clone())).collect()
    }

    fn mature_coinbase_for(&self, key: &TestKey) -> Option<(zebra_chain::transparent::OutPoint, zebra_chain::transparent::Output)> {
        self.mature_coinbases_for(key).into_iter().next()
    }

    /// The coinbase the production miner path builds. Ironwood v6 removed the old
    /// `standard_coinbase_outputs` / `Transaction::new_v*_coinbase` helpers, so this goes
    /// MinerParams -> TransactionTemplate::new_coinbase -> deserialize. It is network-agnostic
    /// (not regtest-specific), which is what the fuzzer needs too. NU6 onward requires coinbase
    /// outputs == subsidy + fees exactly, so the caller passes `txs_fee`.
    fn builder_coinbase(
        network: &Network,
        miner_addr: &Address,
        height: BlockHeight,
        txs_fee: zebra_chain::amount::Amount<zebra_chain::amount::NonNegative>,
    ) -> Transaction {
        use zebra_rpc::methods::types::transaction::TransactionTemplate;
        // `data()` is the public derive_getters accessor for the template's serialized bytes; no
        // rpc-crate change is needed to reach the built coinbase transaction.
        TransactionTemplate::new_coinbase(network, height, &BlockGen::miner_params(network, miner_addr), txs_fee)
            .expect("valid coinbase template")
            .data()
            .as_ref()
            .zcash_deserialize_into()
            .expect("coinbase template deserializes")
    }

    fn miner_params(network: &Network, miner_addr: &Address) -> zebra_rpc::methods::types::get_block_template::MinerParams {
        let mining_config = zebra_rpc::config::mining::Config {
            miner_address: Some(miner_addr.to_zcash_address(network)),
            ..Default::default()
        };
        zebra_rpc::methods::types::get_block_template::MinerParams::new(network, mining_config).expect("valid miner params")
    }

    /// `builder_coinbase`'s transaction built directly, for a transparent miner at a height whose
    /// coinbase has no output but the miner's; `None` otherwise. The builder loads the
    /// Sapling prover's parameters, about 110 ms in every process that builds a block, and works
    /// through shielded bundles it then leaves out; this takes microseconds.
    /// `fast_coinbase_is_the_builders` checks that the two are the same bytes.
    fn fast_coinbase(
        network: &Network,
        miner_addr: &Address,
        height: BlockHeight,
        txs_fee: zebra_chain::amount::Amount<zebra_chain::amount::NonNegative>,
    ) -> Option<Transaction> {
        use zcash_script::opcode::Evaluable;
        use zcash_transparent::address::TransparentAddress;
        use zebra_chain::parameters::subsidy::{block_subsidy, funding_stream_values, lockbox_id, miner_subsidy, nsm_fee_contribution, v7_lockbox_deposits};

        let Address::Transparent(addr) = miner_addr else { return None };
        let upgrade = NetworkUpgrade::current(network, height);
        if upgrade < NetworkUpgrade::Nu6_3 {
            return None;
        }
        let is_v7 = upgrade >= NetworkUpgrade::Nu8;
        let subsidy = block_subsidy(height, network).ok()?;
        let streams = funding_stream_values(height, network, subsidy).ok()?;
        let pays_a_stream = streams.keys().any(|receiver| !is_v7 || lockbox_id(*receiver).is_none());
        if pays_a_stream || !network.lockbox_disbursements(height).is_empty() {
            return None;
        }
        let miner_fees = (txs_fee - nsm_fee_contribution(height, network, txs_fee)).ok()?;
        let miner_reward = (miner_subsidy(height, network, subsidy).ok()? + miner_fees).ok()?;
        if is_v7 {
            let address = match addr {
                TransparentAddress::PublicKeyHash(hash) => zebra_chain::transparent::Address::from_pub_key_hash(network.kind(), *hash),
                TransparentAddress::ScriptHash(hash) => zebra_chain::transparent::Address::from_script_hash(network.kind(), *hash),
            };
            let coinbase = zebra_chain::transaction::V7Coinbase {
                height,
                block_subsidy: subsidy,
                lockbox_deposits: v7_lockbox_deposits(height, network, subsidy).ok()?,
                miner_data: BlockGen::miner_params(network, miner_addr).data().as_ref().map(|data| data.value()).unwrap_or_default(),
                transaction_fees: txs_fee,
                transparent_outputs: vec![(address, miner_reward)],
                ..Default::default()
            };
            let burn = zebra_chain::amount::Amount::zero();
            return Some(coinbase.build_transparent_with_zip233(network, burn).expect("the coinbase is well formed"));
        }
        let lock_script = match addr {
            TransparentAddress::PublicKeyHash(hash) => [&[0x76, 0xa9, 0x14][..], &hash[..], &[0x88, 0xac]].concat(),
            TransparentAddress::ScriptHash(hash) => [&[0xa9, 0x14][..], &hash[..], &[0x87]].concat(),
        };
        let data = BlockGen::miner_params(network, miner_addr).data().as_ref().map(|data| data.to_bytes()).unwrap_or_default();
        Some(Transaction::test_v6(
            NetworkUpgrade::current(network, height),
            vec![zebra_chain::transparent::Input::Coinbase { height, data, sequence: u32::MAX }],
            vec![zebra_chain::transparent::Output::new(miner_reward, zebra_chain::transparent::Script::new(&lock_script))],
            LockTime::unlocked(),
            height,
        ))
    }

    /// A coinbase that pays the miner's whole reward into `coins` Ironwood notes, which
    /// `staking_tx_create_bond_funded` spends.
    fn coin_coinbase(
        network: &Network,
        height: BlockHeight,
        txs_fee: zebra_chain::amount::Amount<zebra_chain::amount::NonNegative>,
        coins: usize,
    ) -> Transaction {
        use zebra_chain::parameters::subsidy::{block_subsidy, v7_lockbox_deposits};

        let subsidy = block_subsidy(height, network).expect("a regtest height has a subsidy");
        let coinbase = zebra_chain::transaction::V7Coinbase {
            height,
            block_subsidy: subsidy,
            lockbox_deposits: v7_lockbox_deposits(height, network, subsidy).expect("the deposits are valid amounts"),
            transaction_fees: txs_fee,
            ..Default::default()
        };
        IronwoodCoins::coinbase(network, coinbase, coins).expect("the coinbase is well formed")
    }

    /// `coins` is how many Ironwood notes the coinbase pays the miner's reward into. With 0, it pays
    /// `miner_addr`.
    pub fn create_block(
        network: &Network,
        miner_addr: &Address,
        height: BlockHeight,
        previous_block_hash: BlockHash,
        time: DateTime<Utc>,
        history_tree: &HistoryTree,
        pointer_history: &History,
        difficulty_threshold: CompactDifficulty,
        extra_txs: &[Arc<Transaction>],
        txs_fee: zebra_chain::amount::Amount<zebra_chain::amount::NonNegative>,
        coins: usize,
    ) -> Arc<zebra_chain::block::Block> {
        let coinbase_tx = if coins > 0 {
            BlockGen::coin_coinbase(network, height, txs_fee, coins)
        } else {
            BlockGen::fast_coinbase(network, miner_addr, height, txs_fee)
                .unwrap_or_else(|| BlockGen::builder_coinbase(network, miner_addr, height, txs_fee))
        };

        let mut transactions: Vec<Arc<Transaction>> = Vec::with_capacity(1 + extra_txs.len());
        transactions.push(coinbase_tx.into());
        transactions.extend(extra_txs.iter().cloned());

        // Both roots must cover *every* transaction in the block, not just the coinbase.
        let merkle_root: merkle::Root = transactions.iter().collect();
        let fat_pointer_to_tfc = FatPointerToTFC::null();
        let commitment_bytes =
            BlockGen::commitment_bytes(network, height, history_tree, &transactions, &pointer_history.root());

        Arc::new(Block {
            fat_pointer_to_tfc,
            header: Arc::new(BlockHeader {
                version: 6,
                previous_block_hash,
                merkle_root,
                commitment_bytes: HexDebug(commitment_bytes),
                time,
                difficulty_threshold,
                nonce: HexDebug([0; 32]),
                solution: work::equihash::Solution::Regtest([0; 36]),
            }),
            transactions,
        })
    }

    /// The commitment a block at `height` with these transactions and this pointer carries, on a
    /// chain whose history up to its parent is `history_tree`. Mirrors the consensus dispatch
    /// (state service check::block_commitment_is_valid_for_chain_history): the Heartwood
    /// activation block carries the reserved all-zero commitment, Heartwood/Canopy carry the raw
    /// history MMR root, and NU5 onward carries the ZIP-244 hashBlockCommitments, which also
    /// commits to the auth data of every transaction and to `pointer_root`, the root of the
    /// certificates cited up to and including this block.
    fn commitment_bytes(
        network: &Network,
        height: BlockHeight,
        history_tree: &HistoryTree,
        transactions: &[Arc<Transaction>],
        pointer_root: &[u8; 32],
    ) -> [u8; 32] {
        if NetworkUpgrade::Heartwood.activation_height(network) == Some(height) {
            return [0u8; 32];
        }
        match NetworkUpgrade::current(network, height) {
            NetworkUpgrade::Heartwood | NetworkUpgrade::Canopy => {
                <[u8; 32]>::from(history_tree.hash().unwrap_or([0u8; 32].into()))
            }
            _ => {
                let auth_data_root: merkle::AuthDataRoot = transactions.iter().collect();
                let terminator = if network.crosslink_is_active(height) {
                    zebra_chain::block::fat_pointer_history::crosslink(pointer_root)
                } else {
                    [0; 32]
                };
                zebra_chain::block::ChainHistoryBlockTxAuthCommitmentHash::from_commitments(
                    &history_tree
                        .hash()
                        .expect("history tree is non-empty after the Heartwood activation block"),
                    &auth_data_root,
                    &terminator,
                )
                .bytes_in_serialized_order()
            }
        }
    }

    /// `block`, which must be this generator's tip, with its coinbase replaced and its merkle root
    /// and commitment rebuilt, so the header stays consistent with the new transaction.
    fn tip_with_coinbase(&self, block: &Block, coinbase: Transaction) -> Arc<Block> {
        let mut block = block.clone();
        block.transactions[0] = Arc::new(coinbase);

        let height = block.coinbase_height().expect("generated blocks have a height");
        let mut header = block.header.as_ref().clone();
        header.merkle_root = block.transactions.iter().collect();
        header.commitment_bytes = HexDebug(BlockGen::commitment_bytes(
            &self.network,
            height,
            &self.history_tree,
            &block.transactions,
            &cited_history(&self.pointer_history, &block.fat_pointer_to_tfc).root(),
        ));
        block.header = Arc::new(header);
        Arc::new(block)
    }

    pub fn next_block(&mut self, miner_addr: &Address) -> Arc<zebra_chain::block::Block> {
        self.next_block_with_txs(miner_addr, &[])
    }

    /// The network upgrade in effect at the height of the next block, which a transaction for that
    /// block must be signed for.
    fn next_upgrade(&self) -> NetworkUpgrade {
        let height = zebra_chain::block::Height(self.tip.coinbase_height().expect("generated blocks have a height").0 + 1);
        NetworkUpgrade::current(&self.network, height)
    }

    /// The next block, with its miner's reward in `coins` Ironwood notes that the block after it
    /// can already spend.
    pub fn next_coin_block(&mut self, coins: usize) -> Arc<zebra_chain::block::Block> {
        assert!(coins > 0);
        let unpaid = Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash([0; 20]));
        self.next_block_paying(&unpaid, &[], coins)
    }

    pub fn next_block_with_txs(
        &mut self,
        miner_addr: &Address,
        extra_txs: &[Arc<Transaction>],
    ) -> Arc<zebra_chain::block::Block> {
        self.next_block_paying(miner_addr, extra_txs, 0)
    }

    /// See `create_block` for `coins`.
    pub fn next_block_paying(
        &mut self,
        miner_addr: &Address,
        extra_txs: &[Arc<Transaction>],
        coins: usize,
    ) -> Arc<zebra_chain::block::Block> {
        // NOTE: it's not completely obvious where this should be done. Having it here allows for
        // tip modification by the user, but means that the history_tree is never visibly
        // up-to-date.
        self.history_tree
            .push(
                &self.network,
                self.tip.clone(),
                zebra_chain::primitives::zcash_history::BlockCommitmentTreeRoots {
                    sapling: &self.sapling_root,
                    orchard: &self.orchard_root,
                    ironwood: &self.ironwood.root(),
                },
            )
            .unwrap();
        self.pointer_history = cited_history(&self.pointer_history, &self.tip.fat_pointer_to_tfc);

        let height = zebra_chain::block::Height(self.tip.coinbase_height().unwrap().0 + 1);
        let hash = self.tip.header.hash();
        let time = self.tip.header.time + Duration::from_secs(70);

        let difficulty_threshold =
            CompactDifficulty::from_bytes_in_display_order(&[0x20, 0x0f, 0x0f, 0x0f]).unwrap();
        let extra_txs = &with_fixture_certificates(&self.network, height, &mut self.certified, extra_txs);
        let fees = self.fees(extra_txs);
        self.tip = BlockGen::create_block(
            &self.network,
            miner_addr,
            height,
            hash,
            time,
            &self.history_tree,
            &self.pointer_history,
            difficulty_threshold,
            extra_txs,
            fees,
            coins,
        );
        let tip = self.tip.clone();
        self.record_block(&tip);

        self.tip.clone()
    }
}

#[test]
fn crosslink_gen_pow_fork() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen =
        BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    tf.push_instr_load_pow(&gen.tip, 0);

    for _ in 2..4 {
        tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
    }
    let mut genb = gen.clone();

    for _ in 4..7 {
        tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
    }
    tf.push_instr_expect_pow_chain_length(7, 0);

    // A second, distinct, valid transparent P2PKH miner (a different coinbase => different
    // block hashes, so the fork actually competes). Tex addresses are rejected by the
    // Ironwood v6 coinbase builder ("Address not supported for miner rewards").
    let miner_addr2 = zcash_keys::address::Address::Transparent(
        zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]),
    );
    for _ in 4..8 {
        tf.push_instr_load_pow(&genb.next_block(&miner_addr2), 0);
    }
    tf.push_instr_expect_pow_chain_length(8, 0);

    // Result:
    // P  LOAD_POW (1 - f2245bd187293755539ac981d156e0e09a5d5f3e985abae974c71f04d953a2f1, parent: 029f11d80ef9765602235e1bc9727e3eb6ba20839319f761fee920d63401e327)
    // P  LOAD_POW (2 - e01789fab97edbdd127a0162348b1882200ba26043f392bce495362e7c20c354, parent: f2245bd187293755539ac981d156e0e09a5d5f3e985abae974c71f04d953a2f1)
    // P  LOAD_POW (3 - c19351b6534ce047a7da8d3f60f04383206c9f9cd9f6edd51e39c15f32b767ef, parent: e01789fab97edbdd127a0162348b1882200ba26043f392bce495362e7c20c354)
    // P  LOAD_POW (4 - f8214b23b5539cbeb93917d91dd85e7209824429f5aa3905baf273ae7a2d9586, parent: c19351b6534ce047a7da8d3f60f04383206c9f9cd9f6edd51e39c15f32b767ef)
    // P  LOAD_POW (5 - ee3f15e63275d68320e998c148cde1f50c6cb7f61c308cbe65b2fb8bf373b088, parent: f8214b23b5539cbeb93917d91dd85e7209824429f5aa3905baf273ae7a2d9586)
    // P  LOAD_POW (6 - 5360f9cf81a7d40cd4d305efc1a4127ba5fe0e3c7cd3fe9cea952c1186f67709, parent: ee3f15e63275d68320e998c148cde1f50c6cb7f61c308cbe65b2fb8bf373b088)
    // P  EXPECT_POW_CHAIN_LENGTH (7)
    // P  LOAD_POW (4 - 669391145fdbadc09b622657aec6166927efda199b20662e66e5154b5d35ee95, parent: c19351b6534ce047a7da8d3f60f04383206c9f9cd9f6edd51e39c15f32b767ef)
    // P  LOAD_POW (5 - 8fde5bb6d9d7b21795b06da74b574167628fce2cf5f651ddc41d9d33dc76ca8e, parent: 669391145fdbadc09b622657aec6166927efda199b20662e66e5154b5d35ee95)
    // P  LOAD_POW (6 - bbb0e46c50d3730cd217c073b3da08929d33ec8cd5800b5226027c7a48ba016c, parent: 8fde5bb6d9d7b21795b06da74b574167628fce2cf5f651ddc41d9d33dc76ca8e)
    // P  LOAD_POW (7 - 879e7c77dd9c141689ff4f05bb0b80e153639062b5371f2ffced3acaaf563d31, parent: bbb0e46c50d3730cd217c073b3da08929d33ec8cd5800b5226027c7a48ba016c)
    // P  EXPECT_POW_CHAIN_LENGTH (8)

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_mine_from_template() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let mut chain_length = 2;
    while gen.mature_coinbase_for(&key).is_none() {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
        chain_length += 1;
    }

    // mempool to block the way production does it: the node's own template picks the spend up
    let spend = transparent_spend(gen.next_upgrade(), &key, gen.mature_coinbase_for(&key).expect("matured above"));
    tf.push_instr_submit_tx(&spend, 0);
    tf.push_instr_expect_mempool_contains(&spend, 0);
    tf.push_instr_mine_from_template(0);
    tf.push_instr_expect_mempool_absent(&spend, 0);

    for _ in 0..2 {
        tf.push_instr_mine_from_template(0);
    }
    tf.push_instr_expect_pow_chain_length(chain_length + 3, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// Malformed files and odd blocks are rejected or described, never panicked on: the GUI opens
/// arbitrary files inside a running node, and the instruction dump runs in the panic hook.
/// Needs no node.
#[test]
fn test_format_survives_malformed_files_and_odd_blocks() {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    let mut no_height = gen.tip.as_ref().clone();
    no_height.transactions.clear();
    tf.push_instr_load_pow(&no_height, SHOULD_FAIL);
    tf.push_instr_ex(9999, 0, &[1, 2, 3], [0; 2]);
    let good = tf.write_to_bytes();

    let parsed = TF::read_from_bytes(&good).expect("a written file reads back");
    let described: Vec<String> = parsed.instrs.iter().map(|instr| TFInstr::string_from_instr(&good, instr)).collect();
    assert!(described.iter().any(|line| line.contains("no height")), "{described:?}");

    // header: magic [0, 8), instrs_o [8, 16), instrs_n [16, 20), instr_size [20, 24);
    // instruction: kind, flags, data.o, data.size at +16, val
    let header = std::mem::size_of::<TFHdr>();
    let instrs_o = u64::from_le_bytes(good[8..16].try_into().unwrap()) as usize;
    let mut wrong_magic = good.clone();
    wrong_magic[0] ^= 1;
    let mut bad_offset = good.clone();
    bad_offset[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
    let mut bad_stride = good.clone();
    bad_stride[20..24].copy_from_slice(&1u32.to_le_bytes());
    let mut data_past_end = good.clone();
    data_past_end[instrs_o + 16..instrs_o + 24].copy_from_slice(&u64::MAX.to_le_bytes());
    for (name, bytes) in [
        ("empty", Vec::new()),
        ("header only", good[..header].to_vec()),
        ("wrong magic", wrong_magic),
        ("instructions outside the file", bad_offset),
        ("wrong instruction size", bad_stride),
        ("data past the end", data_past_end),
        ("truncated", good[..good.len() - 1].to_vec()),
    ] {
        assert!(TF::read_from_bytes(&bytes).is_err(), "{name} was accepted");
    }
}

/// `block` with one byte of its first spend's unlock script flipped. Transaction ids leave out
/// unlock scripts (ZIP-244), so the merkle root and the block hash stay the honest block's;
/// only the auth data commitment catches it.
fn with_forged_signature(block: &Block) -> Block {
    let mut forged = block.clone();
    let spend_i = forged
        .transactions
        .iter()
        .position(|tx| !tx.is_coinbase() && !tx.inputs().is_empty())
        .expect("the block carries a transparent spend");
    forged.transactions[spend_i] = Arc::new(forged_signature(&forged.transactions[spend_i]));
    forged
}

/// `spend` with one byte of its first unlock script flipped: same txid, invalid signature.
fn forged_signature(spend: &Transaction) -> Transaction {
    let mut inputs = spend.inputs();
    let zebra_chain::transparent::Input::PrevOut { unlock_script, .. } = &mut inputs[0] else {
        panic!("a spend's input names a previous output");
    };
    let mut bytes = unlock_script.as_raw_bytes().to_vec();
    bytes[8] ^= 1;
    *unlock_script = zebra_chain::transparent::Script::new(&bytes);
    spend.clone().with_transparent_inputs(inputs)
}

/// Loads blocks mined to `key` until `count` of its coinbase outputs are spendable by the next
/// block, and returns those, oldest first.
fn matured_coinbases(
    tf: &mut TF,
    gen: &mut BlockGen,
    key: &TestKey,
    count: usize,
) -> Vec<(zebra_chain::transparent::OutPoint, zebra_chain::transparent::Output)> {
    let miner = key.address();
    loop {
        let mut matured = gen.mature_coinbases_for(key);
        if matured.len() >= count {
            matured.truncate(count);
            return matured;
        }
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }
}

/// Loads blocks until the next block is in a staking day, so that it may carry a staking action.
/// Spending mined funds first waits out coinbase maturity, which lasts longer than the first
/// staking day, so a scene that does bonds in the second.
fn load_until_staking_day(tf: &mut TF, gen: &mut BlockGen, miner: &Address) {
    let staking = HARNESS_PARAMETERS.staking;
    while (gen.tip.coinbase_height().unwrap().0 + 1) % staking.period >= staking.day_window {
        tf.push_instr_load_pow(&gen.next_block(miner), 0);
    }
}

/// Loads blocks until `count` Ironwood notes can each fund a bond of 1 ZEC in the next block, and
/// returns those, oldest first.
fn bond_coins(tf: &mut TF, gen: &mut BlockGen, count: usize) -> Vec<IronwoodCoin> {
    while gen.ironwood.unspent().len() < count {
        tf.push_instr_load_pow(&gen.next_coin_block(1), 0);
    }
    gen.ironwood.unspent()[..count].to_vec()
}

/// The mempool verified a transaction while its input was unspent; then a block spends that
/// input with a different transaction. The verdict the mempool reached is stale, and nothing may
/// keep acting on it: the transaction leaves the mempool, a block carrying it is refused, it
/// cannot be submitted again, and the node's next template leaves it out.
#[test]
fn crosslink_mempool_verdict_goes_stale_when_a_block_spends_the_input() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let other_key = TestKey::new(b"another key");
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let input = matured_coinbases(&mut tf, &mut gen, &key, 1).remove(0);

    let in_mempool = transparent_spend(gen.next_upgrade(), &key, input.clone());
    let fee = mempool_fee(&in_mempool);
    let conflicting = signed_tx(
        gen.next_upgrade(),
        Some(&key),
        &[input.clone()],
        vec![zebra_chain::transparent::Output::new((input.1.value - fee).expect("the input covers the fee"), other_key.lock_script())],
        None,
        0,
    );
    assert_ne!(in_mempool.hash(), conflicting.hash());

    tf.push_instr_submit_tx(&in_mempool, 0);
    tf.push_instr_expect_mempool_contains(&in_mempool, 0);

    let spent_utxo = gen.utxos[&input.0].clone();
    let spends_it_first = gen.next_block_with_txs(&miner, &[conflicting.clone()]);
    tf.push_instr_load_pow(&spends_it_first, 0);
    tf.push_instr_expect_pow_tip(&spends_it_first.hash(), 0);
    tf.push_instr_expect_mempool_absent(&in_mempool, 0);

    // with the input spent, the stale transaction is dead: a block extending the tip with it
    // double-spends, and the mempool refuses it. The generator building that block is told the
    // input is unspent, so the block is well-formed (its coinbase claims the fee) and wrong
    // only in spending it twice.
    let mut double_spend_gen = gen.clone();
    double_spend_gen.utxos.insert(input.0, spent_utxo);
    let double_spend = double_spend_gen.next_block_with_txs(&miner, &[in_mempool.clone()]);
    // Refused, and named for what it is. The node once answered it "already known", taking any
    // commit error whose text contained "Duplicate" for a duplicate block; the state's
    // double-spend errors are DuplicateTransparentSpend and Duplicate*Nullifier.
    tf.push_instr_load_pow_rejected(&double_spend, "DuplicateTransparentSpend");
    tf.push_instr_expect_pow_tip(&spends_it_first.hash(), 0);
    tf.push_instr_expect_pow_tip(&double_spend.hash(), SHOULD_FAIL);
    tf.push_instr_submit_tx(&in_mempool, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("inputs were spent", 0);
    tf.push_instr_expect_mempool_absent(&in_mempool, 0);

    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// A transaction mined on a branch that then loses a reorg is unmined again. The mempool filed
/// it as mined when its block arrived; that record must not outlive the block. It can be
/// submitted again, and the node's own template mines it.
#[test]
fn crosslink_tx_mined_on_a_losing_branch_can_be_mined_again() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let other_miner = Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]));
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let input = matured_coinbases(&mut tf, &mut gen, &key, 1).remove(0);
    let spend = transparent_spend(gen.next_upgrade(), &key, input);

    tf.push_instr_submit_tx(&spend, 0);
    tf.push_instr_expect_mempool_contains(&spend, 0);
    let mut winning_gen = gen.clone();
    let mined_in = gen.next_block_with_txs(&miner, &[spend.clone()]);
    tf.push_instr_load_pow(&mined_in, 0);
    tf.push_instr_expect_mempool_absent(&spend, 0);
    tf.push_instr_expect_mempool_rejected(&spend, SHOULD_FAIL);

    // a longer branch from the same parent, without the transaction
    tf.push_instr_load_pow(&winning_gen.next_block(&other_miner), 0);
    let winning_tip = winning_gen.next_block(&other_miner);
    tf.push_instr_load_pow(&winning_tip, 0);
    tf.push_instr_expect_pow_tip(&winning_tip.hash(), 0);

    // unmined, so it is wanted again
    tf.push_instr_submit_tx(&spend, 0);
    tf.push_instr_expect_mempool_contains(&spend, 0);
    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_mempool_absent(&spend, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// One transaction spends a chain output, an output still in the mempool, and another chain
/// output, in that order. The outputs it spends must be matched to its inputs by position
/// whether they come from the chain or the mempool (upstream zebra PR 10356 appended the
/// mempool ones last, so every signature check ran against the wrong output). It is verified
/// in the mempool, then again in the block the node's template mines both into.
#[test]
fn crosslink_tx_spending_chain_and_mempool_outputs_in_mixed_order() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let mut coinbases = matured_coinbases(&mut tf, &mut gen, &key, 3);
    let (second_chain, first_chain, parent_input) = (coinbases.remove(2), coinbases.remove(1), coinbases.remove(0));

    let parent = transparent_spend(gen.next_upgrade(), &key, parent_input);
    let from_mempool = (zebra_chain::transparent::OutPoint::from_usize(parent.hash(), 0), parent.outputs()[0].clone());
    let inputs = [first_chain, from_mempool, second_chain];
    // the three inputs hold different amounts, so a signature checked against the wrong one fails
    assert_ne!(inputs[0].1.value, inputs[1].1.value);
    let total = inputs
        .iter()
        .fold(zebra_chain::amount::Amount::<zebra_chain::amount::NonNegative>::zero(), |sum, (_, output)| {
            (sum + output.value).expect("test amounts fit")
        });
    let outputs = |fee: zebra_chain::amount::Amount<zebra_chain::amount::NonNegative>| {
        vec![zebra_chain::transparent::Output::new((total - fee).expect("the inputs cover the fee"), key.lock_script())]
    };
    let fee = mempool_fee(&signed_tx(gen.next_upgrade(), Some(&key), &inputs, outputs(zebra_chain::amount::Amount::zero()), None, 0));
    let mixed = signed_tx(gen.next_upgrade(), Some(&key), &inputs, outputs(fee), None, 0);

    tf.push_instr_submit_tx(&parent, 0);
    tf.push_instr_expect_mempool_contains(&parent, 0);
    tf.push_instr_submit_tx(&mixed, 0);
    tf.push_instr_expect_mempool_contains(&mixed, 0);

    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_mempool_absent(&parent, 0);
    tf.push_instr_expect_mempool_absent(&mixed, 0);
    tf.push_instr_expect_mempool_rejected(&mixed, SHOULD_FAIL);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// Transactions relayed over our own connections: a peer lists one, the node asks for it and the
/// mempool takes it. A forged one is asked for and refused, and its peer is backed off, not
/// killed: failing verification is not malformed bytes.
#[test]
fn crosslink_tx_relayed_over_stp_reaches_the_mempool() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network.clone(), BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let mature = |gen: &mut BlockGen, tf: &mut TF| {
        while gen.mature_coinbase_for(&key).is_none() {
            tf.push_instr_load_pow(&gen.next_block(&miner), 0);
        }
        gen.mature_coinbase_for(&key).expect("matured above")
    };

    let spend = transparent_spend(gen.next_upgrade(), &key, mature(&mut gen, &mut tf));
    tf.push_instr_recv_tx_stp(&spend, 0, 0);
    tf.push_instr_expect_mempool_contains(&spend, 0);
    // Mined, so the next spend's input is not one a mempool transaction already spends (that
    // would be refused before verification, as a spend conflict).
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[spend.clone()]), 0);

    let forged = forged_signature(&transparent_spend(gen.next_upgrade(), &key, mature(&mut gen, &mut tf)));
    tf.push_instr_recv_tx_stp(&forged, 1, SHOULD_FAIL);
    tf.push_instr_expect_mempool_rejected(&forged, 0);
    tf.push_instr_expect_node_alive(0);

    // The forger was backed off, not killed: once the backoff ends it is asked again, and an
    // honest transaction from it is taken. The backoff runs on the node's clock, which is moved
    // past it here. Otherwise only the harness's steps for a stuck instruction move that clock,
    // and whether they reached the end of the backoff before the delivery gave up on a peer the
    // node was not asking (after a few sync passes) was a race.
    let honest = transparent_spend(gen.next_upgrade(), &key, mature(&mut gen, &mut tf));
    tf.push_instr_advance_time(
        u64::try_from(zebra_state::new_network::TX_RELAY_STRIKE_BACKOFF_MIN.as_millis()).expect("the backoff fits u64 milliseconds"),
        0,
    );
    tf.push_instr_recv_tx_stp(&honest, 1, 0);
    tf.push_instr_expect_mempool_contains(&honest, 0);

    test_bytes(tf.write_to_bytes());
}

/// The instructions no scenario used before: SUBMIT_TX via the wire, EXPECT_MEMPOOL_REJECTED
/// (including that a mined transaction is not "rejected"), EXPECT_POOL_TOTALS,
/// EXPECT_FINALIZER_BANK, and the load-rejected helper.
#[test]
fn crosslink_mempool_and_staking_state_instructions() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network.clone(), BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let mature = |gen: &mut BlockGen, tf: &mut TF| {
        while gen.mature_coinbase_for(&key).is_none() {
            tf.push_instr_load_pow(&gen.next_block(&miner), 0);
        }
        gen.mature_coinbase_for(&key).expect("matured above")
    };

    // a spend arriving from a peer reaches the mempool and leaves it when mined, and a mined
    // transaction is not a rejected one
    let spend = transparent_spend(gen.next_upgrade(), &key, mature(&mut gen, &mut tf));
    tf.push_instr_recv_tx_wire(&spend, 0, 0);
    tf.push_instr_expect_mempool_contains(&spend, 0);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[spend.clone()]), 0);
    tf.push_instr_expect_mempool_absent(&spend, 0);
    tf.push_instr_expect_mempool_rejected(&spend, SHOULD_FAIL);

    // a forged signature is refused and lands in the rejected set
    let forged = forged_signature(&transparent_spend(gen.next_upgrade(), &key, mature(&mut gen, &mut tf)));
    tf.push_instr_submit_tx(&forged, SHOULD_FAIL);
    tf.push_instr_expect_mempool_rejected(&forged, 0);

    // before any bond the staking pools and the target's bank are empty; a funded bond makes
    // the delegated pool non-empty. The amounts after it depend on the issuance rules, which pay a
    // new bond in its own block, so this checks only that the pool moved.
    let target = fixture_finalizer(b"staking-target");
    let target_pub_key = target.identity(&test_chain_id()).0;
    let coin = bond_coins(&mut tf, &mut gen, 1)[0];
    load_until_staking_day(&mut tf, &mut gen, &miner);
    tf.push_instr_expect_pool_totals(0, 0, TEST_STAKE_IGNORED, 0);
    tf.push_instr_expect_finalizer_bank(target_pub_key, 0, 0);
    let bond = staking_tx_create_bond_funded(&gen, b"funded-bond", target, 100_000_000, &coin);
    let bond_key = bond.staking_action().expect("a staking transaction").bond_key().expect("a bond action");
    tf.push_instr_expect_bond(bond_key, TF_BOND_ABSENT, TEST_STAKE_IGNORED, 0);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[bond]), 0);
    tf.push_instr_expect_bond(bond_key, TF_BOND_ACTIVE, TEST_STAKE_IGNORED, 0);
    tf.push_instr_expect_pool_totals(0, TEST_STAKE_IGNORED, TEST_STAKE_IGNORED, SHOULD_FAIL);
    // whatever the bond and the target's bank now hold, it is what the chain implies
    tf.push_instr_expect_staking_replay_matches(0);
    tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    tf.push_instr_expect_staking_replay_matches(0);

    // the load-rejected helper: a body that doesn't match the merkle root
    let mut tampered = gen.next_block(&miner).as_ref().clone();
    tampered.transactions.push(tampered.transactions[0].clone());
    tf.push_instr_load_pow_rejected(&tampered, "merkle");

    test_bytes(tf.write_to_bytes());
}

/// RPC methods exist with the parameters clients send. A method that no longer exists answers
/// "Method not found", and one that exists but gets malformed parameters answers "Invalid
/// params", so a method can be checked for existence without its arguments being valid.
/// (wallet_staking_action, since moved to the wallet app, once went missing in a merge and nothing
/// failed for two months.)
#[test]
fn crosslink_rpc_methods_exist() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    tf.push_instr_load_pow(&gen.tip, 0);
    tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);

    tf.push_instr_call_rpc("getblockcount", "[]", 0);
    tf.push_instr_call_rpc("getbestblockhash", "[]", 0);
    tf.push_instr_call_rpc("no_such_method", "[]", SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("Method not found", 0);
    tf.push_instr_call_rpc("getfinalizerrewardbalance", "[]", SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("Invalid params", 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// Once `blocks_first` blocks are on the chain, the node gets a child of genesis whose coinbase says
/// `height`: from a peer that advertises it as the child of the node's own block below `height`, or,
/// with no block on the chain, by local submission. At height 1 it is a valid block. At any other it
/// must be refused for its height, and the node must go on: genesis has no history tree, and the
/// check of a later block's commitment expects one.
fn child_of_genesis_at_height(height: u32, blocks_first: usize, node_config: &str) {
    let params = HARNESS_PARAMETERS;
    let mut tf = TF::new_with_node_config(&params, node_config);
    let network = test_network(&params, node_config);
    let miner = TestKey::new(b"crosslink test miner").address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network.clone(), BlockGen::REGTEST_GENESIS_HASH, &miner);
    let mut chain = vec![gen.tip.clone()];
    while chain.len() < 5 {
        chain.push(gen.next_block(&miner));
    }
    // The generator needs histories for the commitment, and any will do: at height 1 they are unused.
    let child = BlockGen::create_block(
        &network,
        &TestKey::new(b"crosslink other miner").address(),
        BlockHeight(height),
        BlockGen::REGTEST_GENESIS_HASH,
        chain[0].header.time,
        &gen.history_tree,
        &gen.pointer_history,
        chain[0].header.difficulty_threshold,
        &[],
        zebra_chain::amount::Amount::zero(),
        0,
    );
    assert_ne!(child.hash(), chain[0].hash());

    let (before, after) = chain.split_at(blocks_first);
    for block in before {
        tf.push_instr_load_pow(block, 0);
    }
    let flags = if height == 1 { 0 } else { SHOULD_FAIL };
    if blocks_first == 0 {
        tf.push_instr_load_pow(&child, flags);
    } else {
        let parent = if height == 1 { BlockGen::REGTEST_GENESIS_HASH } else { chain[height as usize - 2].hash() };
        let claim = StpClaim { hash: child.hash(), parent, height };
        tf.push_instr_recv_pow_claimed(claim, &child.zcash_serialize_with_signatures().expect("a block serializes"), 0, flags);
    }
    if height != 1 {
        tf.push_instr_expect_rejection_reason("NonSequentialBlock", 0);
    }
    tf.push_instr_expect_node_alive(0);
    for block in after {
        tf.push_instr_load_pow(block, 0);
    }
    tf.push_instr_expect_pow_tip(&gen.tip.hash(), 0);
    tf.push_instr_expect_pow_chain_length(chain.len() + 1, 0);
    test_bytes(tf.write_to_bytes());
}

/// The node's tip is at height 4, but the last block it has finalized is still genesis.
#[test]
fn crosslink_child_of_genesis_at_height_five_from_a_peer_is_refused() {
    set_test_name(function_name!());
    child_of_genesis_at_height(5, 4, "");
}

/// The same block at height 1.
#[test]
fn crosslink_child_of_genesis_at_height_five_from_a_peer_is_refused_control() {
    set_test_name(function_name!());
    child_of_genesis_at_height(1, 4, "");
}

/// Submitted locally, while the node's tip is genesis.
#[test]
fn crosslink_child_of_genesis_at_height_five_at_genesis_is_refused() {
    set_test_name(function_name!());
    child_of_genesis_at_height(5, 0, "");
}

/// The same block at height 1.
#[test]
fn crosslink_child_of_genesis_at_height_five_at_genesis_is_refused_control() {
    set_test_name(function_name!());
    child_of_genesis_at_height(1, 0, "");
}

/// Before NU5 a block commits to the history tree's root alone, which is a check of its own.
#[test]
fn crosslink_child_of_genesis_at_height_five_before_nu5_is_refused() {
    set_test_name(function_name!());
    child_of_genesis_at_height(5, 4, &node_config_before_nu5());
}

/// The same block at height 1.
#[test]
fn crosslink_child_of_genesis_at_height_five_before_nu5_is_refused_control() {
    set_test_name(function_name!());
    child_of_genesis_at_height(1, 4, &node_config_before_nu5());
}

/// Regtest with Canopy at height 1 and NU5 above any block of `child_of_genesis_at_height`.
fn node_config_before_nu5() -> String {
    node_config_with_activation_heights(zebra_chain::parameters::testnet::ConfiguredActivationHeights {
        canopy: Some(1),
        nu5: Some(10),
        ..Default::default()
    })
}

/// A forged body under an honest block's hash is rejected, and must not stop the honest block
/// with that hash from being fetched and committed afterwards (upstream zebra PR 11052: the
/// rejected hash stayed "known" and the honest block was never downloaded).
#[test]
fn crosslink_honest_block_accepted_after_forged_body_with_its_hash() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let mut chain_length = 2;

    // a body that doesn't match the merkle root: from one peer, which is dropped for it, then the
    // honest block from another
    let honest = gen.next_block(&miner);
    let mut forged = honest.as_ref().clone();
    forged.transactions.push(forged.transactions[0].clone());
    assert_eq!(forged.hash(), honest.hash());
    tf.push_instr_recv_pow(&forged, 0, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("merkle", 0);
    tf.push_instr_recv_pow(&honest, 1, 0);
    chain_length += 1;
    tf.push_instr_expect_pow_chain_length(chain_length, 0);

    // the forger is gone, so the next block comes from another peer
    let honest = gen.next_block(&miner);
    tf.push_instr_recv_pow(&honest, 0, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("already killed", 0);
    tf.push_instr_recv_pow(&honest, 4, 0);
    chain_length += 1;
    tf.push_instr_expect_pow_chain_length(chain_length, 0);

    // the same, through the local doorway
    let honest = gen.next_block(&miner);
    let mut forged = honest.as_ref().clone();
    forged.transactions.push(forged.transactions[0].clone());
    tf.push_instr_load_pow(&forged, SHOULD_FAIL);
    tf.push_instr_load_pow(&honest, 0);
    chain_length += 1;
    tf.push_instr_expect_pow_chain_length(chain_length, 0);

    // a forged signature: it passes every check keyed by the hash and fails only the block
    // commitment. The second time, the same forger forges another block: it is asked for that
    // one, a hash it has not served bad bytes under, and the honest block again comes from
    // another peer.
    for (forged_peer, honest_peer) in [(2, 3), (2, 5)] {
        while gen.mature_coinbase_for(&key).is_none() {
            tf.push_instr_load_pow(&gen.next_block(&miner), 0);
            chain_length += 1;
        }
        let spend = transparent_spend(gen.next_upgrade(), &key, gen.mature_coinbase_for(&key).expect("matured above"));
        let honest = gen.next_block_with_txs(&miner, &[spend]);
        let forged = with_forged_signature(&honest);
        assert_eq!(forged.hash(), honest.hash());
        tf.push_instr_recv_pow(&forged, forged_peer, SHOULD_FAIL);
        tf.push_instr_recv_pow(&honest, honest_peer, 0);
        chain_length += 1;
        tf.push_instr_expect_pow_chain_length(chain_length, 0);
    }

    // and through the local doorway
    while gen.mature_coinbase_for(&key).is_none() {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
        chain_length += 1;
    }
    let spend = transparent_spend(gen.next_upgrade(), &key, gen.mature_coinbase_for(&key).expect("matured above"));
    let honest = gen.next_block_with_txs(&miner, &[spend]);
    tf.push_instr_load_pow(&with_forged_signature(&honest), SHOULD_FAIL);
    tf.push_instr_load_pow(&honest, 0);
    chain_length += 1;
    tf.push_instr_expect_pow_chain_length(chain_length, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// Loads a chain whose next block can carry a transparent spend by the key returned.
fn start_with_a_matured_coinbase(tf: &mut TF) -> (BlockGen, TestKey) {
    let key = TestKey::new(b"crosslink test miner");
    let mut gen = BlockGen::init_at_genesis_plus_1(regtest_network(&HARNESS_PARAMETERS), BlockGen::REGTEST_GENESIS_HASH, &key.address());
    tf.push_instr_load_pow(&gen.tip, 0);
    while gen.mature_coinbase_for(&key).is_none() {
        tf.push_instr_load_pow(&gen.next_block(&key.address()), 0);
    }
    (gen, key)
}

/// The node asks `peer` for the last of `blocks` as soon as the peer advertises them: no backoff
/// and no deadline has to run out first, as the clock stands still during a `not_asked` check.
fn push_asked_at_once(tf: &mut TF, blocks: &[Arc<Block>], peer: u64) {
    let hash = blocks.last().expect("a peer advertises a block").hash();
    tf.push_instr_recv_stp_packet_not_asked(&stp_status_of(blocks, 0), peer, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason(&format!("asked peer {peer} for block {hash}"), 0);
}

/// The next block, carrying a transparent spend of `key`'s.
fn next_block_with_spend(gen: &mut BlockGen, key: &TestKey) -> Arc<Block> {
    let spend = transparent_spend(gen.next_upgrade(), key, gen.mature_coinbase_for(key).expect("a coinbase has matured"));
    gen.next_block_with_txs(&key.address(), &[spend])
}

/// The length of the chain that ends at the generator's last block.
fn pow_chain_length(gen: &BlockGen) -> usize {
    gen.tip.coinbase_height().expect("generated blocks have a height").0 as usize + 1
}

/// The STATUS of a peer whose best chain holds `blocks` and then `made_up_n` blocks nobody has.
fn stp_status_of(blocks: &[Arc<Block>], made_up_n: u32) -> Vec<u8> {
    stp_status_with_queue(&[], blocks, made_up_n)
}

/// As `stp_status_of`, from a peer whose commit queue holds `queued`.
fn stp_status_with_queue(queued: &[BlockHash], blocks: &[Arc<Block>], made_up_n: u32) -> Vec<u8> {
    use zebra_state::new_network::{status_packet, NearTipChains, ShadowBlock};
    let mut chain: Vec<ShadowBlock> = blocks
        .iter()
        .map(|block| ShadowBlock {
            this_hash: block.hash(),
            parent_hash: block.header.previous_block_hash,
            this_height: block.coinbase_height().expect("generated blocks have a height").0,
        })
        .collect();
    for i in 0..made_up_n {
        let parent = *chain.last().expect("the chain holds a block");
        let mut this_hash = [0xee; 32];
        this_hash[..4].copy_from_slice(&i.to_le_bytes());
        chain.push(ShadowBlock { this_hash: BlockHash(this_hash), parent_hash: parent.this_hash, this_height: parent.this_height + 1 });
    }
    let mut chains = NearTipChains::default();
    chains.push_chain_unchecked(chain);
    status_packet(queued, &chains, None)
}

/// A peer sends the largest STATUS a node makes, or, if `too_large`, the same with one more hash.
fn largest_status_from_a_peer(too_large: bool) -> Vec<u8> {
    use zebra_state::new_network::STATUS_PACKET_MAX_SIZE;
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let miner = TestKey::new(b"crosslink test miner").address();
    let gen = BlockGen::init_at_genesis_plus_1(regtest_network(&HARNESS_PARAMETERS), BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let queued: Vec<BlockHash> = (0..10).map(|i| BlockHash([i; 32])).collect();
    let mut status = stp_status_with_queue(&queued, &[gen.tip.clone()], 1_000);
    assert!(status.len() <= STATUS_PACKET_MAX_SIZE && status.len() + 32 > STATUS_PACKET_MAX_SIZE);
    if too_large {
        // The type, the queue's length and hashes, the tree's header, the only branch's parent.
        let branch_end = 1 + 1 + 10 * 32 + 10 + 2..1 + 1 + 10 * 32 + 10 + 4;
        let hashes_n = u16::from_le_bytes(status[branch_end.clone()].try_into().expect("two bytes"));
        status[branch_end].copy_from_slice(&(hashes_n + 1).to_le_bytes());
        status.extend_from_slice(&[0xdd; 32]);
    }
    tf.push_instr_recv_stp_packet(&status, 0, if too_large { SHOULD_FAIL } else { 0 });
    if too_large {
        tf.push_instr_expect_rejection_reason("Sent a status of", 0);
    }
    tf.push_instr_expect_node_alive(0);
    tf.write_to_bytes()
}

/// A peer that sends a larger STATUS than any node makes is dropped before the packet is read.
#[test]
fn crosslink_status_larger_than_a_node_makes_drops_its_sender() {
    set_test_name(function_name!());
    test_bytes(largest_status_from_a_peer(true));
}

/// As `crosslink_status_larger_than_a_node_makes_drops_its_sender`, with the largest a node makes.
#[test]
fn crosslink_status_larger_than_a_node_makes_drops_its_sender_control() {
    set_test_name(function_name!());
    test_bytes(largest_status_from_a_peer(false));
}

/// `hostile_n` peers each serve a forged copy of an honest block, if `forge`, then another peer
/// serves the block itself. The copies match the merkle root and not the block commitment.
fn forged_copies_then_the_honest_block(hostile_n: u64, forge: bool) -> Vec<u8> {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, key) = start_with_a_matured_coinbase(&mut tf);
    let honest = next_block_with_spend(&mut gen, &key);
    let forged = with_forged_signature(&honest);
    assert_eq!(forged.hash(), honest.hash());
    if forge {
        for peer in 0..hostile_n {
            tf.push_instr_recv_pow(&forged, peer, SHOULD_FAIL);
            tf.push_instr_expect_rejection_reason("commitment", 0);
        }
        // The first forger is still remembered, however many came after it: it is not asked now, and
        // was not meanwhile, or these bytes, which are no block, would get it killed.
        tf.push_instr_recv_stp_packet_not_asked(&stp_status_of(&[honest.clone()], 0), 0, 0);
        let height = honest.coinbase_height().expect("generated blocks have a height").0;
        for packet in zebra_state::new_network::block_chunk_packets(&[0], height, honest.hash(), 0) {
            tf.push_instr_recv_stp_packet(&packet, 0, 0);
        }
    }
    push_asked_at_once(&mut tf, &[honest.clone()], hostile_n);
    tf.push_instr_recv_pow(&honest, hostile_n + 1, 0);
    tf.push_instr_expect_pow_chain_length(pow_chain_length(&gen), 0);
    tf.push_instr_expect_node_alive(0);
    tf.write_to_bytes()
}

/// Six peers that each serve a forged copy of an honest block do not delay it: the next peer that
/// advertises it is asked at once (#492).
#[test]
fn crosslink_forged_copies_from_six_peers_do_not_delay_the_honest_block() {
    set_test_name(function_name!());
    test_bytes(forged_copies_then_the_honest_block(6, true));
}

/// As `crosslink_forged_copies_from_six_peers_do_not_delay_the_honest_block`, without the copies.
#[test]
fn crosslink_forged_copies_from_six_peers_do_not_delay_the_honest_block_control() {
    set_test_name(function_name!());
    test_bytes(forged_copies_then_the_honest_block(6, false));
}

/// As with six, and no forger is asked again however many there are.
#[test]
fn crosslink_forged_copies_from_twenty_peers_do_not_delay_the_honest_block() {
    set_test_name(function_name!());
    test_bytes(forged_copies_then_the_honest_block(20, true));
}

/// As `crosslink_forged_copies_from_twenty_peers_do_not_delay_the_honest_block`, without the copies.
#[test]
fn crosslink_forged_copies_from_twenty_peers_do_not_delay_the_honest_block_control() {
    set_test_name(function_name!());
    test_bytes(forged_copies_then_the_honest_block(20, false));
}

/// Six peers, if `silent`, advertise a block and answer no request for it, two at a time. They also
/// advertise 40 blocks nobody has on top of it, whose requests fill the node's download budget. A
/// seventh peer then serves the block.
fn silent_peers_then_the_honest_block(silent: bool) -> Vec<u8> {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, key) = start_with_a_matured_coinbase(&mut tf);
    let honest = gen.next_block(&key.address());
    let status = stp_status_of(&[honest.clone()], 40);
    let overdue_millis = zebra_state::new_network::BLOCK_REQUEST_OVERDUE.as_millis() as u64 + 1;
    for first_of_pair in [0, 2, 4] {
        for peer in [first_of_pair, first_of_pair + 1] {
            if silent {
                tf.push_instr_recv_stp_packet_not_asked(&status, peer, SHOULD_FAIL);
                tf.push_instr_expect_rejection_reason(&format!("asked peer {peer} for block {}", honest.hash()), 0);
            }
        }
        tf.push_instr_advance_time(overdue_millis, 0);
    }
    tf.push_instr_recv_pow(&honest, 6, 0);
    tf.push_instr_expect_pow_chain_length(pow_chain_length(&gen), 0);
    tf.push_instr_expect_node_alive(0);
    tf.write_to_bytes()
}

/// Peers that take a request and never answer hold the next block for BLOCK_REQUEST_OVERDUE a pair,
/// not for the minutes until the requests expire (#492).
#[test]
fn crosslink_silent_peers_hold_the_next_block_only_until_overdue() {
    set_test_name(function_name!());
    test_bytes(silent_peers_then_the_honest_block(true));
}

/// As `crosslink_silent_peers_hold_the_next_block_only_until_overdue`, without the silent peers.
#[test]
fn crosslink_silent_peers_hold_the_next_block_only_until_overdue_control() {
    set_test_name(function_name!());
    test_bytes(silent_peers_then_the_honest_block(false));
}

/// BFT needs a block, and every peer that is asked for it by hash has it. If `another`, BFT has first
/// needed a block nobody has, for as long as five requests for it in a row take to go overdue.
fn bft_needs_a_block(another: bool) -> Vec<u8> {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (gen, _, pow) = pow_chain_for(&mut tf, 10);
    let mut side = gen.clone();
    let side: Vec<Arc<Block>> = (0..4).map(|_| side.next_block(&TestKey::new(b"another miner").address())).collect();
    let proposal = create_pos_and_ptr_to_finalize_pow(0, FatPointerToTFC::null(), &side[1..4]);
    let on_a_block_nobody_has = pos_on_a_snapshot_nobody_holds(&pow[2..5], [0xa5; 32], None);
    let peers = 0..12;
    let status = stp_status_of(&[gen.tip.clone()], 0);
    for peer in peers.clone() {
        tf.push_instr_recv_stp_packet(&status, peer, 0);
    }
    for _ in 0..5 {
        if another {
            tf.push_instr_check_pos(&on_a_block_nobody_has, SHOULD_DEFER);
        }
        tf.push_instr_advance_time(zebra_state::new_network::BLOCK_REQUEST_OVERDUE.as_millis() as u64 + 1, 0);
    }
    tf.push_instr_check_pos(&proposal, SHOULD_DEFER);
    tf.push_instr_expect_rejection_reason("NeedsBlock", 0);
    tf.push_instr_advance_time(1_000, 0);
    // The node reads the block only from a peer it asked.
    let height = side[0].coinbase_height().expect("generated blocks have a height").0;
    let bytes = side[0].zcash_serialize_with_signatures().expect("a block serializes");
    for peer in peers {
        for packet in zebra_state::new_network::block_chunk_packets(&bytes, height, side[0].hash(), 0) {
            tf.push_instr_recv_stp_packet(&packet, peer, 0);
        }
    }
    tf.push_instr_check_pos(&proposal, 0);
    tf.push_instr_expect_node_alive(0);
    tf.write_to_bytes()
}

/// Requests for a block nobody has leave room to ask for the next block BFT needs (#492).
#[test]
fn crosslink_block_nobody_has_leaves_room_for_the_next_one_bft_needs() {
    set_test_name(function_name!());
    test_bytes(bft_needs_a_block(true));
}

/// As `crosslink_block_nobody_has_leaves_room_for_the_next_one_bft_needs`, without the block nobody
/// has.
#[test]
fn crosslink_block_nobody_has_leaves_room_for_the_next_one_bft_needs_control() {
    set_test_name(function_name!());
    test_bytes(bft_needs_a_block(false));
}

/// What two peers do when they are asked for a block.
#[derive(Clone, Copy, PartialEq)]
enum FirstAnswer {
    NotAsked,
    Silent,
    Forged,
    Served,
}

/// Two peers are asked for a block and answer as given; another peer serves it. The two then take
/// the requests for the next block and never answer, before a fourth peer advertises it: it is
/// asked at once, unless nothing was wrong with what the two did for the first block.
fn two_peers_then_a_second_block(answer: FirstAnswer) -> Vec<u8> {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, key) = start_with_a_matured_coinbase(&mut tf);
    let first = next_block_with_spend(&mut gen, &key);
    let second = gen.next_block(&key.address());
    let overdue_millis = zebra_state::new_network::BLOCK_REQUEST_OVERDUE.as_millis() as u64 + 1;
    for peer in [0, 1] {
        match answer {
            FirstAnswer::NotAsked => {}
            FirstAnswer::Silent => push_asked_at_once(&mut tf, &[first.clone()], peer),
            FirstAnswer::Forged => {
                tf.push_instr_recv_pow(&with_forged_signature(&first), peer, SHOULD_FAIL);
                tf.push_instr_expect_rejection_reason("commitment", 0);
            }
            FirstAnswer::Served => tf.push_instr_recv_pow(&first, peer, 0),
        }
    }
    tf.push_instr_advance_time(overdue_millis, 0);
    tf.push_instr_recv_pow(&first, 2, 0);
    tf.push_instr_advance_time(zebra_state::new_network::SYNC_STALLED_AFTER.as_millis() as u64 + 1, 0);
    for peer in [0, 1] {
        push_asked_at_once(&mut tf, &[second.clone()], peer);
    }
    if matches!(answer, FirstAnswer::Silent | FirstAnswer::Forged) {
        // Both places are free to them, so neither of the two holds one.
        for peer in [3, 4] {
            push_asked_at_once(&mut tf, &[second.clone()], peer);
        }
        tf.push_instr_recv_pow(&second, 4, 0);
        tf.push_instr_expect_pow_chain_length(pow_chain_length(&gen), 0);
    } else {
        tf.push_instr_recv_stp_packet_not_asked(&stp_status_of(&[second.clone()], 0), 3, 0);
    }
    tf.push_instr_expect_node_alive(0);
    tf.write_to_bytes()
}

/// Peers that let the requests for one block go overdue do not hold up the next one: another peer
/// is asked for it at once (#492).
#[test]
fn crosslink_silent_peers_do_not_hold_a_second_block() {
    set_test_name(function_name!());
    test_bytes(two_peers_then_a_second_block(FirstAnswer::Silent));
}

/// As `crosslink_silent_peers_do_not_hold_a_second_block`, but the two were asked for nothing
/// before, so they hold both places and the fourth peer is not asked yet.
#[test]
fn crosslink_silent_peers_do_not_hold_a_second_block_control() {
    set_test_name(function_name!());
    test_bytes(two_peers_then_a_second_block(FirstAnswer::NotAsked));
}

/// Nor do peers that answered with a forged copy: they could otherwise hold every new block for a
/// while and then send a bad copy, never overdue (#492).
#[test]
fn crosslink_forging_peers_do_not_hold_a_second_block() {
    set_test_name(function_name!());
    test_bytes(two_peers_then_a_second_block(FirstAnswer::Forged));
}

/// As `crosslink_forging_peers_do_not_hold_a_second_block`, but their copies are the block itself,
/// so they hold both places and the fourth peer is not asked yet.
#[test]
fn crosslink_forging_peers_do_not_hold_a_second_block_control() {
    set_test_name(function_name!());
    test_bytes(two_peers_then_a_second_block(FirstAnswer::Served));
}

/// Three peers let the requests for a block go overdue; then the first of them, or another peer,
/// serves it. The other two take the requests for the next block, and then the first advertises it.
fn slow_peer_then_two_blocks(it_serves: bool) -> Vec<u8> {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, key) = start_with_a_matured_coinbase(&mut tf);
    let first = gen.next_block(&key.address());
    let second = gen.next_block(&key.address());
    let overdue_millis = zebra_state::new_network::BLOCK_REQUEST_OVERDUE.as_millis() as u64 + 1;
    tf.push_instr_advance_time(overdue_millis, 0);
    for peers in [&[0, 1][..], &[2]] {
        for &peer in peers {
            push_asked_at_once(&mut tf, &[first.clone()], peer);
        }
        tf.push_instr_advance_time(overdue_millis, 0);
    }
    tf.push_instr_recv_pow(&first, if it_serves { 0 } else { 3 }, 0);
    tf.push_instr_advance_time(overdue_millis, 0);
    for peer in [1, 2] {
        push_asked_at_once(&mut tf, &[second.clone()], peer);
    }
    if it_serves {
        push_asked_at_once(&mut tf, &[second.clone()], 0);
    } else {
        tf.push_instr_recv_stp_packet_not_asked(&stp_status_of(&[second.clone()], 0), 0, 0);
    }
    tf.push_instr_expect_node_alive(0);
    tf.write_to_bytes()
}

/// A slow peer is relied on again once a block it served commits (#492).
#[test]
fn crosslink_slow_peer_is_relied_on_again_once_it_serves() {
    set_test_name(function_name!());
    test_bytes(slow_peer_then_two_blocks(true));
}

/// As `crosslink_slow_peer_is_relied_on_again_once_it_serves`, but another peer serves the block, so
/// the slow peer waits for a place.
#[test]
fn crosslink_slow_peer_is_relied_on_again_once_it_serves_control() {
    set_test_name(function_name!());
    test_bytes(slow_peer_then_two_blocks(false));
}

/// Two peers let the request for a block go overdue, and the block then comes from elsewhere. The two
/// take the requests for the next block, and then a third peer advertises it. With `checkpoint`, the
/// node's config names the first block as its checkpoint, so the two were asked for it as a probe.
fn overdue_checkpoint_probe_then_a_block(checkpoint: bool) -> Vec<u8> {
    let miner = TestKey::new(b"crosslink test miner").address();
    let mut gen = BlockGen::init_at_genesis_plus_1(regtest_network(&HARNESS_PARAMETERS), BlockGen::REGTEST_GENESIS_HASH, &miner);
    let start = gen.tip.clone();
    let first = gen.next_block(&miner);
    let second = gen.next_block(&miner);
    let mut node_config = "[network]\nnetwork = \"Regtest\"\n".to_string();
    if checkpoint {
        node_config += &format!("\n[state.network_checkpoint]\nheight = 2\nhash = \"{}\"\n", first.hash());
    }
    let mut tf = TF::new_with_node_config(&HARNESS_PARAMETERS, &node_config);
    tf.push_instr_load_pow(&start, 0);
    for peer in [0, 1] {
        push_asked_at_once(&mut tf, &[first.clone()], peer);
    }
    tf.push_instr_advance_time(zebra_state::new_network::BLOCK_REQUEST_OVERDUE.as_millis() as u64 + 1, 0);
    tf.push_instr_load_pow(&first, 0);
    tf.push_instr_advance_time(zebra_state::new_network::SYNC_STALLED_AFTER.as_millis() as u64 + 1, 0);
    for peer in [0, 1] {
        push_asked_at_once(&mut tf, &[second.clone()], peer);
    }
    if checkpoint {
        tf.push_instr_recv_stp_packet_not_asked(&stp_status_of(&[second.clone()], 0), 2, 0);
    } else {
        push_asked_at_once(&mut tf, &[second.clone()], 2);
    }
    tf.push_instr_expect_node_alive(0);
    tf.write_to_bytes()
}

/// A peer that leaves the checkpoint probe unanswered loses no standing, as it may never have had
/// the block: the two hold both places for the next block, and the third waits (#492).
#[test]
fn crosslink_overdue_checkpoint_probe_leaves_a_peer_reliable() {
    set_test_name(function_name!());
    test_bytes(overdue_checkpoint_probe_then_a_block(true));
}

/// As `crosslink_overdue_checkpoint_probe_leaves_a_peer_reliable`, but the node has no checkpoint, so
/// the two were asked for a block they advertised, and the third is asked at once.
#[test]
fn crosslink_overdue_checkpoint_probe_leaves_a_peer_reliable_control() {
    set_test_name(function_name!());
    test_bytes(overdue_checkpoint_probe_then_a_block(false));
}

/// Two peers in turn serve `bad`, which fails as `failure`; after each, another peer advertises the
/// block. If every copy fails the same way that peer is not asked: at once after the first failure,
/// nor, after the second, once the clock has run as long as the first wait. If only the copies are
/// bad it is asked at once both times.
fn push_bad_block_from_two_peers(tf: &mut TF, bad: &Arc<Block>, failure: &str, every_copy_fails: bool) {
    for (server, other) in [(0, 2), (1, 3)] {
        tf.push_instr_recv_pow(bad, server, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason(failure, 0);
        if server == 1 {
            tf.push_instr_advance_time(1_001, 0);
        }
        if every_copy_fails {
            tf.push_instr_recv_stp_packet_not_asked(&stp_status_of(&[bad.clone()], 0), other, 0);
        } else {
            push_asked_at_once(tf, &[bad.clone()], other);
        }
        tf.push_instr_advance_time(1_001, 0);
    }
}

/// Two peers serve a block with an invalid signature. The block's header commits to it, or, if
/// `in_the_copy`, to the valid one.
fn invalid_signature_from_two_peers(in_the_copy: bool) -> Vec<u8> {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, key) = start_with_a_matured_coinbase(&mut tf);
    let valid_length = pow_chain_length(&gen);
    let spend = transparent_spend(gen.next_upgrade(), &key, gen.mature_coinbase_for(&key).expect("a coinbase has matured"));
    if in_the_copy {
        let honest = gen.next_block_with_txs(&key.address(), &[spend]);
        push_bad_block_from_two_peers(&mut tf, &Arc::new(with_forged_signature(&honest)), "commitment", false);
    } else {
        let invalid = gen.next_block_with_txs(&key.address(), &[Arc::new(forged_signature(&spend))]);
        push_bad_block_from_two_peers(&mut tf, &invalid, "expensive", true);
    }
    tf.push_instr_expect_pow_chain_length(valid_length, 0);
    tf.push_instr_expect_node_alive(0);
    tf.write_to_bytes()
}

/// A block that is itself invalid fails from every peer, so each failure puts off the next request
/// to any of them, the second for longer than the first (#492).
#[test]
fn crosslink_invalid_block_from_many_peers_is_not_downloaded_from_each() {
    set_test_name(function_name!());
    test_bytes(invalid_signature_from_two_peers(false));
}

/// As `crosslink_invalid_block_from_many_peers_is_not_downloaded_from_each`, but the invalid
/// signature is in the copies only, so another peer is asked at once.
#[test]
fn crosslink_invalid_block_from_many_peers_is_not_downloaded_from_each_control() {
    set_test_name(function_name!());
    test_bytes(invalid_signature_from_two_peers(true));
}

/// Two peers serve the block at `height`, 1 or 2, whose header holds a wrong commitment.
fn wrong_commitment_from_two_peers(height: usize) -> Vec<u8> {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let miner = TestKey::new(b"crosslink test miner").address();
    let mut gen = BlockGen::init_at_genesis_plus_1(regtest_network(&HARNESS_PARAMETERS), BlockGen::REGTEST_GENESIS_HASH, &miner);
    if height == 2 {
        tf.push_instr_load_pow(&gen.tip, 0);
        gen.next_block(&miner);
    }
    let mut bad = gen.tip.as_ref().clone();
    Arc::make_mut(&mut bad.header).commitment_bytes = HexDebug([1; 32]);
    push_bad_block_from_two_peers(&mut tf, &Arc::new(bad), "commitment", height == 1);
    tf.push_instr_expect_pow_chain_length(height, 0);
    tf.push_instr_expect_node_alive(0);
    tf.write_to_bytes()
}

/// The commitment of the block at Heartwood's activation, height 1, must be zero whatever else the
/// block holds. When it is not, every copy of the block fails, so no peer is asked for a while (#492).
#[test]
fn crosslink_wrong_commitment_that_no_copy_can_match_makes_every_peer_wait() {
    set_test_name(function_name!());
    test_bytes(wrong_commitment_from_two_peers(1));
}

/// As `crosslink_wrong_commitment_that_no_copy_can_match_makes_every_peer_wait`, but at height 2,
/// where the commitment covers the signatures. The node cannot tell it from an honest block's copy
/// with forged signatures, so another peer is asked at once.
#[test]
fn crosslink_wrong_commitment_that_no_copy_can_match_makes_every_peer_wait_control() {
    set_test_name(function_name!());
    test_bytes(wrong_commitment_from_two_peers(2));
}

/// Two peers serve a block whose fat pointer names a TFC the node holds and signs for another height.
/// The block's header commits to that pointer, or, if `in_the_copy`, to the TFC's own certificate.
fn invalid_fat_pointer_from_two_peers(in_the_copy: bool) -> Vec<u8> {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, miner, pow) = bonded_six_blocks(&mut tf, regtest_network(&HARNESS_PARAMETERS));
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    push_decided_pos(&mut tf, &next_signed_pos_at_round(pos_h, fat_ptr, &pow[1..4], 0), 0);
    let decided = next_signed_pos_at_round(pos_h, fat_ptr, &pow[2..5], 0);
    push_decided_pos(&mut tf, &decided, 0);
    let valid = decided.0.fat_ptr;
    let mut invalid = valid.clone();
    invalid.vote_for_block_without_finalizer_public_key[32] += 1;

    let valid_length = pow_chain_length(&gen);
    gen.next_block(&miner);
    let bad = if in_the_copy {
        Arc::new(copy_citing(&point_tip_at_bft(&mut gen, &valid), &invalid))
    } else {
        point_tip_at_bft(&mut gen, &invalid)
    };
    push_bad_block_from_two_peers(&mut tf, &bad, "commitment", !in_the_copy);
    tf.push_instr_expect_pow_chain_length(valid_length, 0);
    tf.push_instr_expect_node_alive(0);
    tf.write_to_bytes()
}

/// A block whose commitment binds an invalid fat pointer fails from every peer, so no peer is asked
/// for a while (#492).
#[test]
fn crosslink_invalid_fat_pointer_the_commitment_binds_makes_every_peer_wait() {
    set_test_name(function_name!());
    test_bytes(invalid_fat_pointer_from_two_peers(false));
}

/// As `crosslink_invalid_fat_pointer_the_commitment_binds_makes_every_peer_wait`, but the pointer is
/// in the copies only, so another peer is asked at once.
#[test]
fn crosslink_invalid_fat_pointer_the_commitment_binds_makes_every_peer_wait_control() {
    set_test_name(function_name!());
    test_bytes(invalid_fat_pointer_from_two_peers(true));
}

/// The hash covers who signed a block's certificate and leaves out their signatures. A copy with a bad
/// one is refused, and the next peer that advertises the block is asked at once.
#[test]
fn crosslink_copies_with_a_bad_certificate_signature_do_not_delay_the_honest_block() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, miner, pow) = bonded_six_blocks(&mut tf, regtest_network(&HARNESS_PARAMETERS));
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    push_decided_pos(&mut tf, &next_signed_pos_at_round(pos_h, fat_ptr, &pow[1..4], 0), 0);
    let decided = next_signed_pos_at_round(pos_h, fat_ptr, &pow[2..5], 0);
    push_decided_pos(&mut tf, &decided, 0);
    gen.next_block(&miner);
    let honest = point_tip_at_bft(&mut gen, &decided.0.fat_ptr);
    let copy = copy_citing(&honest, &with_signature_flipped(&decided.0.fat_ptr, 0));
    push_copies_then_the_honest_block(&mut tf, &honest, &[(copy, "signatures: ")]);
    test_bytes(tf.write_to_bytes());
}

/// `honest` with its last transaction repeated. With three transactions, that leaves the merkle root
/// as it was (CVE-2012-2459).
fn copy_with_a_repeated_transaction(honest: &Block) -> Block {
    let mut copy = honest.clone();
    copy.transactions.push(copy.transactions.last().expect("a block has a coinbase").clone());
    let root: merkle::Root = copy.transactions.iter().collect();
    assert_eq!(root == honest.header.merkle_root, honest.transactions.len() == 3);
    copy
}

/// `honest` with a certificate in which the last of the bitmap's 128 seats signed. A block's hash
/// covers no certificate.
fn copy_with_a_signer_past_the_roster(honest: &Block) -> Block {
    let signature = zcash_primitives::bft::scheme::TaggedSignature::ed25519([0; 64]);
    let certificate = Certificate::from_signers([(zcash_primitives::bft::CERTIFICATE_SEATS - 1, signature)]).expect("the last seat is in the bitmap");
    let pointer = FatPointerToTFC::from_parts(honest.fat_pointer_to_tfc.points_at_block_hash(), BftHeight64(1), 0, certificate);
    copy_citing(honest, &pointer)
}

/// A peer, if there is a `forge`, serves a copy of a block that it makes, before the block's parent
/// is here, and is dropped for the reason given. Then another peer serves the block itself, and then
/// the parent comes. The block carries `spends_n` spends and its coinbase.
fn forged_copy_before_its_parent(spends_n: usize, forge: Option<(fn(&Block) -> Block, &str)>) -> Vec<u8> {
    use zebra_state::new_network::block_chunk_packets;
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, key) = start_with_a_matured_coinbase(&mut tf);
    let coinbases = matured_coinbases(&mut tf, &mut gen, &key, spends_n);
    let parent = gen.next_block(&key.address());
    let spends: Vec<_> = coinbases.into_iter().map(|coinbase| transparent_spend(gen.next_upgrade(), &key, coinbase)).collect();
    let honest = gen.next_block_with_txs(&key.address(), &spends);
    let status = stp_status_of(&[parent.clone(), honest.clone()], 0);
    let chunks = |block: &Block| {
        let height = honest.coinbase_height().expect("generated blocks have a height").0;
        block_chunk_packets(&block.zcash_serialize_with_signatures().expect("a block serializes"), height, block.hash(), 0)
    };
    // Both peers are asked for both blocks.
    for peer in [0, 1] {
        tf.push_instr_recv_stp_packet_not_asked(&status, peer, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason(&format!("asked peer {peer}"), 0);
    }
    if let Some((forge, reason)) = forge {
        let forged = forge(&honest);
        assert_eq!(forged.hash(), honest.hash());
        let packets = chunks(&forged);
        let (last, before) = packets.split_last().expect("a block has a chunk");
        for packet in before {
            tf.push_instr_recv_stp_packet(packet, 0, 0);
        }
        tf.push_instr_recv_stp_packet(last, 0, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason(reason, 0);
    }
    for packet in chunks(&honest) {
        tf.push_instr_recv_stp_packet(&packet, 1, 0);
    }
    tf.push_instr_load_pow(&parent, 0);
    // The block commits right after its parent; a child of it commits only if it did.
    tf.push_instr_load_pow(&gen.next_block(&key.address()), 0);
    tf.push_instr_expect_pow_chain_length(pow_chain_length(&gen), 0);
    tf.push_instr_expect_node_alive(0);
    tf.write_to_bytes()
}

/// A forged body does not wait in the queue for its parent in the honest block's place (#492).
#[test]
fn crosslink_forged_copy_before_its_parent_does_not_displace_the_honest_block() {
    set_test_name(function_name!());
    test_bytes(forged_copy_before_its_parent(0, Some((copy_with_a_repeated_transaction, "merkle"))));
}

/// As `crosslink_forged_copy_before_its_parent_does_not_displace_the_honest_block`, without the
/// forged copy.
#[test]
fn crosslink_forged_copy_before_its_parent_does_not_displace_the_honest_block_control() {
    set_test_name(function_name!());
    test_bytes(forged_copy_before_its_parent(0, None));
}

/// Nor does a body whose repeated transaction leaves the merkle root as it was (#492).
#[test]
fn crosslink_repeated_transaction_before_its_parent_does_not_displace_the_honest_block() {
    set_test_name(function_name!());
    test_bytes(forged_copy_before_its_parent(2, Some((copy_with_a_repeated_transaction, "duplicate transactions"))));
}

/// As `crosslink_repeated_transaction_before_its_parent_does_not_displace_the_honest_block`, without
/// the forged copy.
#[test]
fn crosslink_repeated_transaction_before_its_parent_does_not_displace_the_honest_block_control() {
    set_test_name(function_name!());
    test_bytes(forged_copy_before_its_parent(2, None));
}

/// Nor does one whose certificate names a seat that the roster does not have (#492). The control is
/// `crosslink_forged_copy_before_its_parent_does_not_displace_the_honest_block_control`.
#[test]
fn crosslink_copy_with_a_signer_past_the_roster_does_not_displace_the_honest_block() {
    set_test_name(function_name!());
    test_bytes(forged_copy_before_its_parent(0, Some((copy_with_a_signer_past_the_roster, "seats of the active roster"))));
}

/// Peers serve `copies` of `honest` in turn, each failing for its reason; after each, or at once
/// when there is none, another peer advertises the block and is asked for it at once. The last peer
/// asked serves it. At most two copies, as each peer that was asked holds a place.
fn push_copies_then_the_honest_block(tf: &mut TF, honest: &Arc<Block>, copies: &[(Block, &str)]) {
    for (server, (copy, reason)) in (0..).zip(copies) {
        assert_eq!(copy.hash(), honest.hash());
        tf.push_instr_recv_pow(copy, server, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason(reason, 0);
        push_asked_at_once(tf, &[honest.clone()], 2 + server);
    }
    if copies.is_empty() {
        push_asked_at_once(tf, &[honest.clone()], 2);
    }
    tf.push_instr_recv_pow(honest, 1 + copies.len().max(1) as u64, 0);
    tf.push_instr_expect_pow_tip(&honest.hash(), 0);
    tf.push_instr_expect_node_alive(0);
}

/// The hash leaves out the fat pointer, so peers can serve a block with another pointer. If `forge`,
/// one copy cites a TFC the node does not hold, and one carries a pointer that no history can hold.
fn copies_with_another_fat_pointer(forge: bool) -> Vec<u8> {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut gen, miner, pow) = bonded_six_blocks(&mut tf, regtest_network(&HARNESS_PARAMETERS));
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    push_decided_pos(&mut tf, &next_signed_pos_at_round(pos_h, fat_ptr, &pow[1..4], 0), 0);
    let unknown = next_signed_pos_at_round(pos_h, fat_ptr, &pow[2..5], 0).0.fat_ptr;
    let honest = gen.next_block(&miner);
    let citing = copy_citing(&honest, &unknown);
    let no_leaf = copy_whose_pointer_makes_no_leaf(&citing, &unknown);
    let copies = [
        (citing, "commitment: InvalidBlockCommitment(InvalidChainHistoryBlockTxAuthCommitment"),
        (no_leaf, "commitment: InvalidBlockCommitment(InvalidPointerHistory)"),
    ];
    push_copies_then_the_honest_block(&mut tf, &honest, if forge { &copies } else { &[] });
    tf.write_to_bytes()
}

/// Copies of a block with another fat pointer do not delay the block: the next peer that advertises
/// it is asked at once (#492).
#[test]
fn crosslink_copies_with_another_fat_pointer_do_not_delay_the_honest_block() {
    set_test_name(function_name!());
    test_bytes(copies_with_another_fat_pointer(true));
}

/// As `crosslink_copies_with_another_fat_pointer_do_not_delay_the_honest_block`, without the copies.
#[test]
fn crosslink_copies_with_another_fat_pointer_do_not_delay_the_honest_block_control() {
    set_test_name(function_name!());
    test_bytes(copies_with_another_fat_pointer(false));
}

/// The block at height 1, whose commitment can bind no fat pointer, comes to a node at genesis; if
/// `forge`, first in a copy that carries one.
fn copy_with_a_fat_pointer_none_can_bind(forge: bool) -> Vec<u8> {
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let miner = TestKey::new(b"crosslink test miner").address();
    let mut gen = BlockGen::init_at_genesis_plus_1(regtest_network(&HARNESS_PARAMETERS), BlockGen::REGTEST_GENESIS_HASH, &miner);
    let honest = gen.tip.clone();
    let later: Vec<Arc<Block>> = (0..3).map(|_| gen.next_block(&miner)).collect();
    let pointer = next_pos(&mut 0, &mut FatPointerToTFC::null(), &later).0.fat_ptr;
    let copies = [(copy_citing(&honest, &pointer), "commitment: InvalidBlockCommitment(FatPointerWithoutCommitment")];
    push_copies_then_the_honest_block(&mut tf, &honest, if forge { &copies } else { &[] });
    tf.write_to_bytes()
}

/// Nor does a copy with a fat pointer where the block can have none (#492).
#[test]
fn crosslink_copy_with_a_fat_pointer_none_can_bind_does_not_delay_the_honest_block() {
    set_test_name(function_name!());
    test_bytes(copy_with_a_fat_pointer_none_can_bind(true));
}

/// As `crosslink_copy_with_a_fat_pointer_none_can_bind_does_not_delay_the_honest_block`, without
/// the copy.
#[test]
fn crosslink_copy_with_a_fat_pointer_none_can_bind_does_not_delay_the_honest_block_control() {
    set_test_name(function_name!());
    test_bytes(copy_with_a_fat_pointer_none_can_bind(false));
}

/// Gives the generator's tip a version 6 coinbase, which holds the height in its script, and returns
/// it. The version 7 coinbase the generator builds from NU8 states the height in what its id covers.
fn give_tip_a_v6_coinbase(gen: &mut BlockGen) -> Arc<Block> {
    let height = gen.tip.coinbase_height().expect("generated blocks have a height");
    // A coinbase script holds at least two bytes, and a low height takes one.
    let input = zebra_chain::transparent::Input::Coinbase { height, data: vec![0], sequence: u32::MAX };
    let outputs = gen.tip.transactions[0].outputs();
    let coinbase = Transaction::test_v6(NetworkUpgrade::current(&gen.network, height), vec![input], outputs, LockTime::unlocked(), height);
    gen.tip = gen.tip_with_coinbase(&gen.tip, coinbase);
    gen.tip.clone()
}

/// `block` with another height in its coinbase's script. The id of the transaction leaves scripts
/// out (ZIP-244), so the merkle root and the block hash stay the honest block's.
fn with_coinbase_height(block: &Block, height: u32) -> Block {
    let mut copy = block.clone();
    let mut inputs = block.transactions[0].inputs();
    let zebra_chain::transparent::Input::Coinbase { height: in_script, .. } = &mut inputs[0] else {
        panic!("a coinbase has a coinbase input");
    };
    *in_script = BlockHeight(height);
    copy.transactions[0] = Arc::new(block.transactions[0].as_ref().clone().with_transparent_inputs(inputs));
    assert_eq!(copy.transactions[0].hash(), block.transactions[0].hash());
    copy
}

/// BFT decides a snapshot the node does not have, so the node asks for that block by its hash. A
/// peer, if `forge`, first serves a copy whose coinbase names the height of a finalized block; then
/// another peer serves the block itself.
fn decided_snapshot_served_with_another_height(forge: bool) -> Vec<u8> {
    use zebra_state::new_network::block_chunk_packets;
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let mut scene = bft_rounds_scene(&mut tf, &[false]);
    let tip = scene.gen.tip.clone();
    scene.gen.next_block(&scene.miner);
    scene.pow.push(give_tip_a_v6_coinbase(&mut scene.gen));
    for _ in 0..BFT_ROUNDS_PARAMETERS.bc_confirmation_depth_sigma {
        let block = scene.gen.next_block(&scene.miner);
        scene.pow.push(block);
    }
    let snapshot_height = tip.coinbase_height().expect("generated blocks have a height").0 + 1;
    let snapshot = scene.pow_at(snapshot_height).clone();
    // The other finalizers precommit the proposal, which is a decision's worth.
    let proposer = u16::try_from(scene.proposer(1, 0)).expect("the node does not propose 1.0");
    let value = bft_proposal_value(&bft_rounds_decisions(&scene, snapshot_height, 1)[0].1);
    let id = bft_value_id(&value);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_bft_recv_proposal(proposer, 1, 0, -1, 0, &value, 0);
    for k in scene.finalizers {
        tf.push_instr_bft_recv_vote(k, TF_BFT_PRECOMMIT, 1, 0, &id, 0);
    }
    for _ in 0..2 {
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    }

    let mut serve = |peer: u64, copy: &Block, refused: bool| {
        // The peer advertises only the node's own tip, so the request is by hash alone.
        tf.push_instr_recv_stp_packet_not_asked(&stp_status_of(&[tip.clone()], 0), peer, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason(&format!("asked peer {peer} for block {}", snapshot.hash()), 0);
        let height = copy.coinbase_height().expect("a copy has a height").0;
        let packets = block_chunk_packets(&copy.zcash_serialize_with_signatures().expect("a block serializes"), height, copy.hash(), 0);
        let (last, before) = packets.split_last().expect("a block has a chunk");
        for packet in before {
            tf.push_instr_recv_stp_packet(packet, peer, 0);
        }
        tf.push_instr_recv_stp_packet(last, peer, if refused { SHOULD_FAIL } else { 0 });
        if refused {
            tf.push_instr_expect_rejection_reason("coinbase expiry", 0);
        }
        tf.push_instr_expect_bft_dropped(false, None, 0);
    };
    if forge {
        serve(0, &with_coinbase_height(&snapshot, 5), true);
    }
    serve(1, &snapshot, false);
    tf.push_instr_expect_pow_tip(&snapshot.hash(), 0);
    tf.push_instr_expect_node_alive(0);
    tf.write_to_bytes()
}

/// A peer cannot make the node drop BFT, which is permanent, with a copy of a decided block that
/// names a height the node has finalized.
#[test]
fn crosslink_made_up_height_in_a_decided_block_does_not_drop_bft() {
    set_test_name(function_name!());
    test_bytes(decided_snapshot_served_with_another_height(true));
}

/// As `crosslink_made_up_height_in_a_decided_block_does_not_drop_bft`, without the copy.
#[test]
fn crosslink_made_up_height_in_a_decided_block_does_not_drop_bft_control() {
    set_test_name(function_name!());
    test_bytes(decided_snapshot_served_with_another_height(false));
}

/// The clock is the test's. A block's timestamp is judged against a time the test supplies:
/// asked of the checks directly, which answer at once, and through the node on a supplied clock.
/// Nothing here depends on when the test runs or on how long anything takes.
#[test]
fn crosslink_block_time_is_judged_against_a_supplied_clock() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    tf.push_instr_load_pow(&gen.tip, 0);
    let block = gen.next_block(&miner_addr);
    let block_time = block.header.time.timestamp() as u64;
    let three_hours = 3 * 60 * 60;

    // directly: a header more than two hours ahead of the clock is refused, and a body that
    // doesn't match its header is refused by the next stage
    tf.push_instr_check_pow(&block, block_time, 0);
    tf.push_instr_check_pow(&block, block_time - three_hours, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("header", 0);
    let mut tampered = block.as_ref().clone();
    tampered.transactions.push(tampered.transactions[0].clone());
    tf.push_instr_check_pow(&tampered, block_time, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("body", 0);
    tf.push_instr_expect_pow_chain_length(2, 0);

    // through the node: the same block is refused while the clock is behind it, and accepted
    // once the clock reaches it
    tf.push_instr_set_time(block_time - three_hours, 0);
    tf.push_instr_load_pow(&block, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("header", 0);
    tf.push_instr_set_time(block_time, 0);
    tf.push_instr_load_pow(&block, 0);
    tf.push_instr_expect_pow_tip(&block.hash(), 0);
    tf.push_instr_set_time(0, 0);

    test_bytes(tf.write_to_bytes());
}

/// CHECK_POS asks whether a PoS block is valid now and stores nothing: the answer is immediate,
/// and the BFT chain is as it was.
#[test]
fn crosslink_check_pos_answers_without_storing() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let sigma = HARNESS_PARAMETERS.bc_confirmation_depth_sigma as usize;
    let (_gen, _miner_addr, pow) = bonded_pow_chain_for(&mut tf, 8);

    let valid = pos_from_headers(0, FatPointerToTFC::null(), &pow[4..4 + sigma]);
    let short = pos_from_headers(0, FatPointerToTFC::null(), &pow[4..3 + sigma]);
    tf.push_instr_check_pos(&valid, 0);
    tf.push_instr_check_pos(&short, SHOULD_FAIL);
    tf.push_instr_expect_pos_chain_length(0, 0);
    push_decided_pos(&mut tf, &valid, 0);
    tf.push_instr_expect_pos_chain_length(1, 0);

    test_bytes(tf.write_to_bytes());
}

/// Which block is the tip, not just how long the chain is.
///
/// The node keeps the first eligible tip on equal work in either hash order.
/// Restoring a saved tie must preserve that choice.
///
/// A block the node mines itself is named by the slot it was mined into.
#[test]
fn crosslink_pow_tip_first_seen() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let other_miner = Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]));
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    tf.push_instr_expect_pow_tip(&gen.tip.hash(), 0);
    tf.push_instr_expect_finalized_tip(None, 0);

    // two sibling pairs: the lesser hash arrives first in one, the greater in the other
    for greater_arrives_first in [false, true] {
        let mut sibling_gen = gen.clone();
        let ours = gen.next_block(&miner);
        let theirs = sibling_gen.next_block(&other_miner);
        let (lesser, greater) = if ours.hash().0 < theirs.hash().0 { (&ours, &theirs) } else { (&theirs, &ours) };
        let (first, second) = if greater_arrives_first { (greater, lesser) } else { (lesser, greater) };
        tf.push_instr_load_pow(first, 0);
        tf.push_instr_load_pow(second, 0);
        tf.push_instr_expect_pow_tip(&first.hash(), 0);
        tf.push_instr_expect_pow_tip(&second.hash(), SHOULD_FAIL);
        tf.push_instr_restart(false);
        tf.push_instr_expect_pow_tip(&first.hash(), 0);

        // more work ends the tie: a block on our branch makes it the best chain either way
        let heavier = gen.next_block(&miner);
        tf.push_instr_load_pow(&heavier, 0);
        tf.push_instr_expect_pow_tip(&heavier.hash(), 0);
    }

    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_pow_tip(&gen.tip.hash(), SHOULD_FAIL);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_recv_pow_over_stp() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen =
        BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    tf.push_instr_load_pow(&gen.tip, 0);
    for _ in 2..4 {
        tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
    }
    let mut fork = gen.clone();

    // served by a peer instead of submitted
    let served = gen.next_block(&miner_addr);
    tf.push_instr_recv_pow(&served, 0, 0);
    tf.push_instr_expect_pow_chain_length(5, 0);

    // a known block is never requested, which is not a failure
    tf.push_instr_recv_pow(&served, 0, 0);

    // a longer fork from a second peer, one block at a time, reorgs the chain
    let miner_addr2 = zcash_keys::address::Address::Transparent(
        zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]),
    );
    for _ in 4..7 {
        tf.push_instr_recv_pow(&fork.next_block(&miner_addr2), 1, 0);
    }
    tf.push_instr_expect_pow_chain_length(7, 0);

    // the header still hashes as advertised, so the node downloads the body before refusing it
    let mut tampered = fork.next_block(&miner_addr2).as_ref().clone();
    tampered.transactions.push(tampered.transactions[0].clone());
    tf.push_instr_recv_pow(&tampered, 1, SHOULD_FAIL);
    tf.push_instr_expect_pow_chain_length(7, 0);

    // an unknown packet type is ignored; a truncated chunk header gets the peer killed, for good
    tf.push_instr_recv_stp_packet(&[0x63, 1, 2, 3], 2, 0);
    tf.push_instr_recv_stp_packet(&[2, 1, 2], 2, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("chunk header", 0);
    tf.push_instr_recv_pow(&fork.next_block(&miner_addr2), 2, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("already killed", 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// A block whose header is invalid cannot exist under its hash, so the peer serving it is killed.
/// A block whose parent is unknown is answered at once, then committed when the parent arrives.
#[test]
fn crosslink_invalid_header_kills_peer_and_orphans_answer_at_once() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen =
        BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    tf.push_instr_load_pow(&gen.tip, 0);

    let honest = gen.next_block(&miner_addr);
    let mut bad = honest.as_ref().clone();
    let mut bad_header = BlockHeader::clone(&bad.header);
    bad_header.difficulty_threshold = work::difficulty::INVALID_COMPACT_DIFFICULTY;
    bad.header = Arc::new(bad_header);
    tf.push_instr_recv_pow(&bad, 0, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("header", 0);
    tf.push_instr_recv_pow(&honest, 0, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("already killed", 0);
    tf.push_instr_recv_pow(&honest, 1, 0);
    tf.push_instr_expect_pow_chain_length(3, 0);

    let parent = gen.next_block(&miner_addr);
    let orphan = gen.next_block(&miner_addr);
    tf.push_instr_load_pow(&orphan, SHOULD_DEFER);
    tf.push_instr_expect_rejection_reason("not committed yet", 0);
    tf.push_instr_load_pow(&parent, 0);
    // The orphan commits right after its parent; a child of it commits only if it did.
    tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
    tf.push_instr_expect_pow_chain_length(6, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

// NOTE: a staking action is the only transaction we can synthesize without spendable
// UTXOs or shielded proofs: `has_inputs_and_outputs` waives the inputs/outputs rule for
// it. A new bond needs an amount and so an input that pays for it
// (`staking_tx_create_bond_funded`): this one is for blocks and transactions the node refuses.
// `target_finalizer` is a FinalizerAddress, `K` and `r`: consensus checks its work stamp on the
// chain, and the scenes use fixtures' addresses (`fixture_finalizer`). The bond key is a real key
// because consensus verifies the action's signature against it (check::staking_action_signature),
// so `bond_seed` names a key rather than supplying the pubkey bytes directly.
fn staking_tx_create_bond(
    upgrade: NetworkUpgrade,
    bond_seed: &[u8],
    target_finalizer: zcash_primitives::bft::FinalizerAddress,
    amount_zats: u64,
) -> Arc<Transaction> {
    use zcash_primitives::transaction::StakingAction;

    signed_staking_tx(upgrade, bond_seed, 0, |unique_pubkey, signature| StakingAction::Create {
        amount_zats,
        unique_pubkey,
        bond_salt: zcash_primitives::bft::BondSalt([0; 32]), tag: zcash_primitives::bft::BondTag([0; 32]),
        target_finalizer,
        signature,
    })
}

/// The bond key of the test bond named `seed`: [test_bond_key]'s public key.
fn bond_key_of(seed: &[u8]) -> zcash_primitives::bft::BondKey {
    test_bond_key(seed).public_key()
}

/// A staking-only transaction whose action is signed by the bond key `bond_seed` names. `action`
/// builds the action from the bond's public key and a signature: it is called once with a blank
/// signature to find the sighash, then again with the real one. `expiry_height` only tells apart
/// transactions that would otherwise be identical; 0 means none.
fn signed_staking_tx(
    upgrade: NetworkUpgrade,
    bond_seed: &[u8],
    expiry_height: u32,
    action: impl Fn(zcash_primitives::bft::BondKey, Option<zcash_primitives::bft::BondSignature>) -> zcash_primitives::transaction::StakingAction,
) -> Arc<Transaction> {
    signed_tx(upgrade, None, &[], Vec::new(), Some((bond_seed, &action)), expiry_height)
}

/// A transparent key a test holds. BlockGen can mine to its address, so the test can spend what
/// the coinbase pays it.
#[derive(Clone)]
struct TestKey {
    secret: secp256k1::SecretKey,
    public: secp256k1::PublicKey,
}

impl TestKey {
    fn new(seed: &[u8]) -> Self {
        use sha2::Digest;

        let secret = secp256k1::SecretKey::from_secret_bytes(sha2::Sha256::digest(seed).into())
            .expect("a SHA-256 digest is a valid secret key");
        let public = secp256k1::PublicKey::from_secret_key(&secret);
        TestKey { secret, public }
    }

    fn pub_key_hash(&self) -> [u8; 20] {
        use ripemd::Digest as _;
        use sha2::Digest as _;

        ripemd::Ripemd160::digest(sha2::Sha256::digest(self.public.serialize())).into()
    }

    /// The address to pass BlockGen as its miner address.
    fn address(&self) -> Address {
        Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash(self.pub_key_hash()))
    }

    fn lock_script(&self) -> zebra_chain::transparent::Script {
        zebra_chain::transparent::Address::from_pub_key_hash(zebra_chain::parameters::NetworkKind::Regtest, self.pub_key_hash())
            .script()
    }

    /// A P2PKH unlock script: the signature over `sighash` (SIGHASH_ALL), then the public key.
    fn unlock_script(&self, sighash: &[u8]) -> zebra_chain::transparent::Script {
        let message = secp256k1::Message::from_digest(sighash.try_into().expect("a sighash is 32 bytes"));
        let signature = secp256k1::ecdsa::sign(message, &self.secret).serialize_der();
        let public = self.public.serialize();

        let mut script = Vec::new();
        script.push(signature.len() as u8 + 1);
        script.extend_from_slice(&signature);
        script.push(0x01);
        script.push(public.len() as u8);
        script.extend_from_slice(&public);
        zebra_chain::transparent::Script::new(&script)
    }
}

/// A version 7 transaction spending `inputs`, all locked to `key`, into `outputs`, optionally
/// carrying a staking action signed by the bond key its seed names. The fee is whatever the inputs
/// leave over; the caller picks it by choosing the outputs.
///
/// Signing order doesn't matter: the bond key and each input sign digests that cover the action and
/// the inputs' outpoints and amounts, and no digest covers a signature or an unlock script.
///
/// `upgrade` must be the network upgrade at the height of the block the transaction goes in: its
/// consensus branch id is signed over and checked. `BlockGen::next_upgrade` gives it for the next
/// block.
fn signed_tx(
    upgrade: NetworkUpgrade,
    key: Option<&TestKey>,
    inputs: &[(zebra_chain::transparent::OutPoint, zebra_chain::transparent::Output)],
    outputs: Vec<zebra_chain::transparent::Output>,
    staking: Option<(&[u8], &dyn Fn(zcash_primitives::bft::BondKey, Option<zcash_primitives::bft::BondSignature>) -> zcash_primitives::transaction::StakingAction)>,
    expiry_height: u32,
) -> Arc<Transaction> {
    use zebra_chain::transaction::HashType;

    let network_upgrade = upgrade;
    let total = |values: &mut dyn Iterator<Item = &zebra_chain::transparent::Output>| -> i64 {
        values.map(|output| i64::from(output.value)).sum()
    };
    let transparent_delta = (total(&mut inputs.iter().map(|(_, output)| output)) - total(&mut outputs.iter()))
        .try_into()
        .expect("test amounts are valid amounts");
    let build = |unlock_scripts: &[zebra_chain::transparent::Script], staking_signature: Option<zcash_primitives::bft::BondSignature>| {
        let inputs = inputs
            .iter()
            .zip(unlock_scripts)
            .map(|((outpoint, _), unlock_script)| zebra_chain::transparent::Input::PrevOut {
                outpoint: *outpoint,
                unlock_script: unlock_script.clone(),
                sequence: u32::MAX,
            })
            .collect();
        let staking_action = staking.map(|(bond_seed, action)| {
            action(bond_key_of(bond_seed), staking_signature)
        });
        Arc::new(Transaction::test_v7_with_staking_deltas(
            network_upgrade,
            inputs,
            outputs.clone(),
            LockTime::unlocked(),
            BlockHeight(expiry_height),
            staking_action,
            Some(transparent_delta),
        ))
    };

    let blank_scripts = vec![zebra_chain::transparent::Script::new(&[]); inputs.len()];
    let previous_outputs = Arc::new(inputs.iter().map(|(_, output)| output.clone()).collect::<Vec<_>>());

    let staking_signature = match staking {
        Some((bond_seed, _)) => {
            let sighash = build(&blank_scripts, None)
                .sighasher(network_upgrade, previous_outputs.clone(), Default::default())
                .expect("each input has its previous output")
                .v7_staking_sighash()
                .expect("the transaction has a staking action");
            Some(test_bond_key(bond_seed).sign(sighash.as_ref()).expect("a bond key signs"))
        }
        None => None,
    };

    let unsigned = build(&blank_scripts, staking_signature.clone());
    let unlock_scripts: Vec<_> = inputs
        .iter()
        .enumerate()
        .map(|(index, (_, output))| {
            let key = key.expect("a transaction with inputs needs the key they are locked to");
            let script_code = output.lock_script.as_raw_bytes().to_vec();
            let sighash = unsigned
                .sighash(network_upgrade, HashType::ALL, previous_outputs.clone(), Default::default(), Some((index, script_code)))
                .expect("each input has its previous output");
            key.unlock_script(sighash.as_ref())
        })
        .collect();
    build(&unlock_scripts, staking_signature)
}

/// The fee a test transaction pays for the mempool to accept it: the ZIP-317 conventional fee, and
/// at least the cap of the size-based minimum relay fee.
fn mempool_fee(draft: &Transaction) -> zebra_chain::amount::Amount<zebra_chain::amount::NonNegative> {
    use zebra_chain::transaction::zip317;

    let relay_cap = zebra_chain::amount::Amount::<zebra_chain::amount::NonNegative>::try_from(
        zip317::MEMPOOL_TX_FEE_REQUIREMENT_CAP as u64,
    )
    .expect("the relay fee cap is a valid amount");
    std::cmp::max(zip317::conventional_fee(draft), relay_cap)
}

/// Spends `input` back to `key`, paying `mempool_fee`.
fn transparent_spend(
    upgrade: NetworkUpgrade,
    key: &TestKey,
    input: (zebra_chain::transparent::OutPoint, zebra_chain::transparent::Output),
) -> Arc<Transaction> {
    let input_value = input.1.value;
    let change = |fee: zebra_chain::amount::Amount<zebra_chain::amount::NonNegative>| {
        vec![zebra_chain::transparent::Output::new(
            (input_value - fee).expect("the input covers the fee"),
            key.lock_script(),
        )]
    };
    // The conventional fee depends only on the transaction's shape, not its amounts.
    let draft = signed_tx(upgrade, Some(key), &[input.clone()], change(zebra_chain::amount::Amount::zero()), None, 0);
    let fee = mempool_fee(&draft);
    signed_tx(upgrade, Some(key), &[input], change(fee), None, 0)
}

/// `action` in a transaction for the next block of `gen` that spends `coin`, pays the conventional
/// fee and keeps the rest, so the mempool admits it. The bond key `bond_seed` names signs it; `None`
/// is for an action that no bond key signs.
fn funded_staking_tx(
    gen: &BlockGen,
    bond_seed: Option<&[u8]>,
    action: zcash_primitives::transaction::StakingAction,
    coin: &IronwoodCoin,
) -> Arc<Transaction> {
    let height = BlockHeight(gen.tip.coinbase_height().expect("generated blocks have a height").0 + 1);
    let bond_key = bond_seed.map(test_bond_key);
    Arc::new(
        gen.ironwood
            .staking_transaction(&gen.network, height, coin, &action, bond_key)
            .expect("the coin covers the action and the fee"),
    )
}

/// Bonds `amount_zats` to `target_finalizer`, for the next block of `gen`, funded by `coin`.
fn staking_tx_create_bond_funded(
    gen: &BlockGen,
    bond_seed: &[u8],
    target_finalizer: zcash_primitives::bft::FinalizerAddress,
    amount_zats: u64,
    coin: &IronwoodCoin,
) -> Arc<Transaction> {
    let create = zcash_primitives::transaction::StakingAction::Create {
        amount_zats,
        unique_pubkey: bond_key_of(bond_seed),
        bond_salt: zcash_primitives::bft::BondSalt([0; 32]), tag: zcash_primitives::bft::BondTag([0; 32]),
        target_finalizer,
        signature: None,
    };
    funded_staking_tx(gen, Some(bond_seed), create, coin)
}

/// An action on an existing bond spends the bond's current transaction, `prior`: the one that made
/// it, or the last one that acted on it.
fn staking_tx_unbond(upgrade: NetworkUpgrade, bond_seed: &[u8], prior: &Arc<Transaction>) -> Arc<Transaction> {
    use zcash_primitives::transaction::StakingAction;

    signed_staking_tx(upgrade, bond_seed, 0, |unique_pubkey, signature| StakingAction::Unbond {
        unique_pubkey,
        signature,
        spends: TxId::from(prior.hash()),
    })
}

/// See `staking_tx_unbond` for `prior`.
fn staking_tx_withdraw(
    upgrade: NetworkUpgrade,
    bond_seed: &[u8],
    amount_zats: u64,
    expiry_height: u32,
    prior: &Arc<Transaction>,
) -> Arc<Transaction> {
    use zcash_primitives::transaction::StakingAction;

    signed_staking_tx(upgrade, bond_seed, expiry_height, |unique_pubkey, signature| StakingAction::Withdraw {
        amount_zats,
        unique_pubkey,
        signature,
        spends: TxId::from(prior.hash()),
    })
}

/// See `staking_tx_unbond` for `prior`.
fn staking_tx_redelegate(
    upgrade: NetworkUpgrade,
    bond_seed: &[u8],
    from_finalizer: zcash_primitives::bft::FinalizerAddress,
    to_finalizer: zcash_primitives::bft::FinalizerAddress,
    prior: &Arc<Transaction>,
) -> Arc<Transaction> {
    use zcash_primitives::transaction::StakingAction;

    signed_staking_tx(upgrade, bond_seed, 0, |unique_pubkey, signature| StakingAction::Redelegate {
        unique_pubkey,
        signature,
        from_finalizer,
        to_finalizer,
        spends: TxId::from(prior.hash()),
    })
}

#[test]
fn crosslink_pow_block_with_staking_tx() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(regtest_network(&HARNESS_PARAMETERS), BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);

    // A valid finalizer target: a fixture's address. It publishes no hot key, so the block holds
    // the bond alone.
    let target = zebrad::crosslink::test_format::test_finalizer_address(b"staking-target");
    let [first, second] = <[_; 2]>::try_from(bond_coins(&mut tf, &mut gen, 2)).expect("two coins");

    // The block's commitment is the ZIP-244 hashBlockCommitments, so this exercises both the
    // merkle root and the auth-data commitment accounting for the extra transaction.
    let bond = staking_tx_create_bond_funded(&gen, b"staking-bond", target, 100_000_000, &first);
    let block_with_tx = gen.next_block_with_txs(&miner, &[bond]);
    assert_eq!(block_with_tx.transactions.len(), 2);
    tf.push_instr_load_pow(&block_with_tx, 0);

    for _ in 0..2 {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }
    let length = gen.tip.coinbase_height().expect("generated blocks have a height").0 as usize + 1;
    tf.push_instr_expect_pow_chain_length(length, 0);

    // Appending a transaction without rebuilding the header must be rejected: the merkle root and
    // commitment no longer match the transaction list.
    let appended = staking_tx_create_bond_funded(&gen, b"staking-bond-tampered", target, 100_000_000, &second);
    let mut tampered = gen.next_block(&miner).as_ref().clone();
    tampered.transactions.push(appended);
    tf.push_instr_load_pow(&tampered, SHOULD_FAIL);
    tf.push_instr_expect_pow_chain_length(length, 0);

    test_bytes(tf.write_to_bytes());
}

// Every TFC commits to the certificates of all the TFCs below it, and every PoW block to those its
// branch cites. The generators below remember which certificates each TFC they built commits to. A
// test builds its file on one thread.
thread_local! {
    /// For each TFC built, by hash, the certificates below it.
    static TFC_HISTORIES: std::cell::RefCell<std::collections::HashMap<[u8; 32], History>> = Default::default();
}

/// `history` with the certificate `pointer` cited after it. A citation the node refuses adds
/// nothing, so the block or TFC carrying it is wrong in that alone.
fn cited_history(history: &History, pointer: &FatPointerToTFC) -> History {
    let mut history = history.clone();
    if let Some(leaf) = Leaf::from_pointer(pointer) {
        let _ = history.extend(Some(leaf));
    }
    history
}

/// The certificates below a TFC on `parent`.
fn history_on(parent: &FatPointerToTFC) -> History {
    let below_parent = TFC_HISTORIES.with_borrow(|all| all.get(&parent.points_at_block_hash().0).cloned());
    cited_history(&below_parent.unwrap_or_else(|| History::new(Layer::Bft)), parent)
}

/// Remembers `block`'s history, for the TFCs on it.
fn record_history(block: &TFC) {
    let history = history_on(&block.previous_block_fat_ptr);
    TFC_HISTORIES.with_borrow_mut(|all| all.insert(block.blake3_hash().0, history));
}

/// `block`, committing to the certificates below it.
fn with_history(mut block: TFC) -> TFC {
    block.set_parent_history(&history_on(&block.previous_block_fat_ptr));
    record_history(&block);
    block
}

/// `create_pos_and_ptr_to_finalize_pow_at_round` at round 1, as the scenes were built: the
/// pointer is header bytes of every PoW block citing it, so the recorded block hashes
/// (`crosslink_block_hashes_are_pinned`) depend on the round.
fn create_pos_and_ptr_to_finalize_pow(
    bft_height: u32,
    parent_fat_ptr: FatPointerToTFC,
    pow_blocks: &[Arc<Block>],
) -> TFCAndFatPointerToItWrap {
    create_pos_and_ptr_to_finalize_pow_at_round(bft_height, parent_fat_ptr, pow_blocks, 1)
}

/// A TFC at `bft_height` over `pow_blocks`, with an unsigned fat pointer to it at `round`; the
/// genesis has no round but 0. Under the nil roster of `HARNESS_PARAMETERS` the only certificate the
/// node admits is an empty one at round 0 (`certificate_is_valid`).
fn create_pos_and_ptr_to_finalize_pow_at_round(
    bft_height: u32,
    parent_fat_ptr: FatPointerToTFC,
    pow_blocks: &[Arc<Block>],
    round: u32,
) -> TFCAndFatPointerToItWrap {
    assert_eq!(
        pow_blocks.len(),
        HARNESS_PARAMETERS.bc_confirmation_depth_sigma as usize
    );

    let mut hdrs = Vec::with_capacity(pow_blocks.len());
    for pow_block in pow_blocks {
        // TFC::new takes BcBlockHeader (zcash_primitives), not zebra's
        // Header; convert via the same helper production code uses (lib.rs).
        hdrs.push(zebrad::crosslink::bc_hdr_to_lrz(pow_block.header.as_ref()));
    }

    // The `snapshot` -- the block this TFC finalizes -- is the PARENT of the deepest
    // carried header: the sigma carried headers are the confirmations built on top of it, and
    // the snapshot is not carried.
    let block = TFC::new(
        &HARNESS_PARAMETERS,
        TFC_VERSION,
        BftHeight(bft_height),
        parent_fat_ptr,
        hdrs,
        Vec::new(),
        BlockHeight64(0),
    )
    .expect("valid PoS block");
    let block = with_history(block);
    let round = if bft_height == 0 { 0 } else { round };

    TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(block, BftHeight64::from(BftHeight(bft_height)), round, Certificate::EMPTY))
}

/// `next_pos_at_round` at round 1; see `create_pos_and_ptr_to_finalize_pow`.
fn next_pos(
    cur_bft_height: &mut u32,
    cur_fat_ptr: &mut FatPointerToTFC,
    pow_blocks: &[Arc<Block>],
) -> TFCAndFatPointerToItWrap {
    next_pos_at_round(cur_bft_height, cur_fat_ptr, pow_blocks, 1)
}

fn next_pos_at_round(
    cur_bft_height: &mut u32,
    cur_fat_ptr: &mut FatPointerToTFC,
    pow_blocks: &[Arc<Block>],
    round: u32,
) -> TFCAndFatPointerToItWrap {
    // NOTE: BFT heights are 0-based: a block's height is the chain position it will
    // occupy (validate_tfc), so the first block is at height 0. Incrementing
    // *after* keeps the counter equal to the resulting chain *length*, which is what
    // EXPECT_POS_CHAIN_LENGTH callers pass it in as.
    let bft = create_pos_and_ptr_to_finalize_pow_at_round(*cur_bft_height, cur_fat_ptr.clone(), pow_blocks, round);
    *cur_bft_height += 1;
    *cur_fat_ptr = bft.0.fat_ptr.clone();
    bft
}

/// The TFC a finalizer would propose at `bft_height` on top of `parent`, finalizing the
/// block just below `tail`: `tail` is the sigma PoW blocks above that snapshot, as the node's own
/// proposer takes them. `do_not_include_until_bc_height` is carried from the parent, as the node
/// proposes when no slashfork is scheduled at this height.
fn bft_proposal(
    params: &zcash_primitives::bft::ZcashCrosslinkParameters,
    bft_height: u32,
    parent: FatPointerToTFC,
    parent_do_not_include: u64,
    tail: &[Arc<Block>],
) -> TFC {
    let headers = tail.iter().map(|b| zebrad::crosslink::bc_hdr_to_lrz(b.header.as_ref())).collect();
    let block = TFC::new(params, TFC_VERSION, BftHeight(bft_height), parent, headers, Vec::new(), BlockHeight64(parent_do_not_include)).expect("a proposal over sigma linked headers");
    with_history(block)
}

/// The bytes a proposer sends for `block`: what tenderlink carries as the proposal value.
fn bft_proposal_value(block: &TFC) -> Vec<u8> {
    block.to_proposal_bytes().expect("the parent's certificate has its signatures")
}

/// The fat pointer finalizers make by precommitting `block` at BFT `height` and `round`: one
/// signature per signer, each over the vote (its key, the block's hash, the height, and the
/// round with the commit bit), with the height's vote namespace appended unless it is nil.
/// Finalizers are named by the seeds their keys come from, as everywhere in these tests, and
/// each signer's bit is its position in `roster`, the height's active roster in roster order.
fn signed_fat_pointer(
    block: &TFC,
    height: u64,
    round: u32,
    roster: &[PubKeyID],
    signer_seeds: &[&[u8]],
    vote_namespace: &VoteNamespace,
) -> FatPointerToTFC {
    // The test may have changed the block since it was built.
    record_history(block);
    let unsigned = FatPointerToTFC::from_parts(block.blake3_hash(), BftHeight64(height), round, Certificate::EMPTY);
    certificate_over(unsigned.vote_for_block_without_finalizer_public_key, roster, signer_seeds, vote_namespace)
}

/// The identities of the finalizers with these seeds, in the order given: the roster of a scene
/// whose finalizers are just these, in roster order.
fn roster_of(seeds: &[&[u8]]) -> Vec<PubKeyID> {
    seeds.iter().map(|seed| zebrad::crosslink::test_format::test_finalizer_identity(seed)).collect()
}

/// The signature the finalizer with `seed` makes over `template` (block hash, height, round with
/// the commit bit): over its key, the template and the namespace, under the vote context.
fn vote_signature_over(template: [u8; 44], seed: &[u8], vote_namespace: &VoteNamespace) -> zcash_primitives::bft::scheme::TaggedSignature {
    let pub_key = zebrad::crosslink::test_format::test_finalizer_identity(seed);
    let mut signed = pub_key.0.to_vec();
    signed.extend_from_slice(&template);
    signed.extend_from_slice(&vote_namespace.0);
    let signature = zebrad::crosslink::test_format::test_finalizer_hot_key(seed)
        .sign(zcash_primitives::bft::VOTE_SIGNATURE_CONTEXT, &signed)
        .expect("a hot key signs");
    (&signature).into()
}

/// A fat pointer whose vote bytes are `template`, signed by the finalizers with `signer_seeds`,
/// each at its position in `roster`; the bitmap puts the signatures in roster order whatever order
/// the seeds come in. For certificates
/// a node would not make: the template is taken as given.
fn certificate_over(template: [u8; 44], roster: &[PubKeyID], signer_seeds: &[&[u8]], vote_namespace: &VoteNamespace) -> FatPointerToTFC {
    let mut signed: Vec<_> = signer_seeds
        .iter()
        .map(|seed| {
            let pub_key = zebrad::crosslink::test_format::test_finalizer_identity(seed);
            let position = roster.iter().position(|member| *member == pub_key).expect("a signer is in the roster");
            (position, vote_signature_over(template, seed, vote_namespace))
        })
        .collect();
    signed.sort_by_key(|(position, _)| *position);
    let certificate = Certificate::from_signers(signed).expect("distinct signers within the bitmap's seats");
    FatPointerToTFC { vote_for_block_without_finalizer_public_key: template, certificate }
}

/// `pointer` with the first byte after the tag of its `index`th signature flipped: the same
/// signers, one signature that no longer verifies.
fn with_signature_flipped(pointer: &FatPointerToTFC, index: usize) -> FatPointerToTFC {
    let mut signatures = pointer.certificate.signatures().to_vec();
    signatures[index].body_mut()[0] ^= 1;
    let certificate = Certificate::from_parts(*pointer.certificate.signer_bitmap(), signatures)
        .expect("the same bitmap and count");
    FatPointerToTFC { certificate, ..pointer.clone() }
}

/// A fat pointer signed by these helpers verifies as the node verifies one, under the namespace it
/// was signed for and no other. Needs no node.
#[test]
fn signed_fat_pointer_verifies_under_its_own_namespace_only() {
    let (_gen, _miner, pow) = {
        let network = regtest_network(&HARNESS_PARAMETERS);
        let miner = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
        let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
        let mut pow = vec![gen.tip.clone()];
        for _ in 0..HARNESS_PARAMETERS.bc_confirmation_depth_sigma {
            pow.push(gen.next_block(&miner));
        }
        (gen, miner, pow)
    };
    let sigma = HARNESS_PARAMETERS.bc_confirmation_depth_sigma as usize;
    let block = bft_proposal(&HARNESS_PARAMETERS, 0, FatPointerToTFC::null(), 0, &pow[1..1 + sigma]);
    assert_eq!(block.version, TFC_VERSION);
    let value = bft_proposal_value(&block);
    assert_eq!(TFC::from_proposal_bytes(&value).expect("the value parses as a proposal"), block);

    let seeds: [&[u8]; 3] = [b"finalizer-0", b"finalizer-1", b"finalizer-2"];
    for seed in seeds {
        fixture_finalizer(seed);
    }
    let namespace = VoteNamespace([7; 32]);
    for (signed_for, checked_with, verifies) in
        [(VoteNamespace::NIL, VoteNamespace::NIL, true), (namespace, namespace, true), (namespace, VoteNamespace::NIL, false), (VoteNamespace::NIL, namespace, false)]
    {
        let roster = roster_of(&seeds);
        let fat_ptr = signed_fat_pointer(&block, 0, 1, &roster, &seeds, &signed_for);
        assert_eq!(fat_ptr.certificate.len(), seeds.len());
        assert_eq!(fat_ptr.points_at_block_hash(), block.blake3_hash());
        let keys = fixture_roster_keys(&roster);
        assert_eq!(fat_ptr.validate_signatures_with(&checked_with, member_of(&keys)), verifies, "signed for {signed_for:?}, checked with {checked_with:?}");
    }
}

/// A BFT genesis over a chain where nothing is bonded is refused: a real network has a roster from
/// its BFT genesis on, and with none BFT could never decide again. PoW carries on without it.
#[test]
fn crosslink_bft_genesis_with_no_roster_is_refused() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen =
        BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);

    let mut pow_common = vec![gen.tip.clone()];
    for _ in 2..4 {
        pow_common.push(gen.next_block(&miner_addr));
    }
    for block in &pow_common {
        tf.push_instr_load_pow(block, 0);
    }

    let fat_ptr = &mut FatPointerToTFC::null();
    let pos_h = &mut 0;
    let bft = next_pos(pos_h, fat_ptr, &pow_common[0..3]);
    tf.push_instr_load_pos(&bft, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("nothing is bonded", 0);
    tf.push_instr_expect_pos_chain_length(0, 0);

    for _ in 4..7 {
        tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
    }
    tf.push_instr_expect_pow_chain_length(7, 0);

    test_bytes(tf.write_to_bytes());
}

fn incumbent_excluded_at(height: u64) -> TF {
    let incumbent = test_finalizer_identity(synthetic_finalizer_seed(SUPPLIED_FINALIZER).as_bytes());
    let config = format!(
        "[network]\nnetwork = \"Regtest\"\n\n[[state.slashforks]]\npow_activation_height = {}\n\
         bft_certificate_height = {height}\nterminated_finalizers = [\"{incumbent}\"]\n",
        2 * u64::from(zcash_primitives::transaction::STAKING_PERIOD),
    );
    TF::new_with_node_config(&HARNESS_PARAMETERS, &config)
}

/// VR5. Genesis exists even though its only funded finalizer is excluded from height 1.
#[test]
fn crosslink_roster_empty_after_slash_fork() {
    set_test_name(function_name!());
    let mut tf = incumbent_excluded_at(1);
    let (_, _, pow) = bonded_pow_chain_for(&mut tf, 8);
    let genesis = next_signed_pos(&mut 0, &mut FatPointerToTFC::null(), &pow[4..7]);
    push_decided_pos(&mut tf, &genesis, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_pos_chain_length(1, 0);
    test_bytes(tf.write_to_bytes());
}

// S2 and VR1. Only the transient branch's citation differs between these runs.
// Both nodes end up on the same best chain, with the same off-chain TFC snapshot.
fn roster_source_scene(later: bool) {

    // The incumbent votes through height 3. At height 4 only the newcomer is eligible.
    let mut tf = incumbent_excluded_at(4);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = bonded_start(&mut tf, regtest_network(&HARNESS_PARAMETERS));
    let mut pow = vec![gen.tip.clone()];
    for i in 0..8 {
        // One block's reward funds the newcomer's bond, on the branch made below.
        pow.push(if i == 0 { gen.next_coin_block(1) } else { gen.next_block(&miner) });
        tf.push_instr_load_pow(&gen.tip, 0);
    }
    let (mut height, mut ptr) = (0, FatPointerToTFC::null());
    let mut decisions = Vec::new();
    for i in 0..3 {
        let decision = next_signed_pos(&mut height, &mut ptr, &pow[i..i + 3]);
        push_decided_pos(&mut tf, &decision, 0);
        decisions.push(decision);
    }

    let i = usize::from(later);
    let mut transient = gen.clone();
    transient.next_block(&diagram_fork_miner());
    tf.push_instr_load_pow(&point_tip_at_bft(&mut transient, &decisions[i + 1].0.fat_ptr), 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[i].hash()), 0);

    let mut best = gen.clone();
    for _ in 0..6 {
        tf.push_instr_load_pow(&best.next_block(&miner), 0);
    }

    // Only the sibling snapshot has the newcomer.
    let new = fixture_finalizer(b"snapshot newcomer");
    let newcomer = new.identity(&test_chain_id());
    let bond = staking_tx_create_bond_funded(
        &gen, b"new stake", new, 100_000_000, &gen.ironwood.unspent()[0],
    );
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[bond]), 0);
    let mut tail = Vec::new();
    for _ in 0..3 {
        tail.push(gen.next_block(&miner));
        tf.push_instr_load_pow(&gen.tip, 0);
    }
    let decision = next_signed_pos(&mut height, &mut ptr, &tail);
    push_decided_pos(&mut tf, &decision, 0);
    tf.push_instr_expect_pow_tip(&best.tip.hash(), 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[i].hash()), 0);
    tf.push_instr_expect_roster_includes(newcomer.0, TEST_STAKE_IGNORED, 0);
    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_roster_source_early_fin() {
    set_test_name(function_name!());
    roster_source_scene(false);
}

#[test]
fn crosslink_roster_source_late_fin() {
    set_test_name(function_name!());
    roster_source_scene(true);
}

#[test]
fn crosslink_force_roster() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    tf.push_instr_expect_roster_includes([0xab; 32], 42, SHOULD_FAIL);

    tf.push_instr_roster_force_include([0xab; 32], 42, 0);

    tf.push_instr_expect_roster_includes([0xab; 32], 42, 0);
    tf.push_instr_expect_roster_includes([0xab; 32], TEST_STAKE_IGNORED, 0);
    tf.push_instr_expect_roster_includes([0xab; 32], 43, SHOULD_FAIL);
    tf.push_instr_expect_roster_includes([0xba; 32], 42, SHOULD_FAIL);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_add_newcomer_to_roster_via_pow() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner = TestKey::new(b"newcomer miner");
    let miner_addr = miner.address();
    // The roster is keyed on the finalizer address's identity, so EXPECT_ROSTER_INCLUDES(pub_key)
    // below matches.
    let target = fixture_finalizer(b"some_pub_key");
    let pub_key = target.identity(&test_chain_id());
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    let mut pow_common = vec![gen.tip.clone()];
    pow_common.push(gen.next_coin_block(1));
    let coin = gen.ironwood.unspent()[0];
    let bond = staking_tx_create_bond_funded(&gen, b"newcomer-bond", target, 100_000_000, &coin);
    pow_common.push(gen.next_block_with_txs(&miner_addr, &[bond]));
    for _ in 0..3 {
        pow_common.push(gen.next_block(&miner_addr));
    }
    for block in &pow_common {
        tf.push_instr_load_pow(block, 0);
    }

    // The three headers after the bond point back to its positive-stake block.
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft = next_pos(pos_h, fat_ptr, &pow_common[pow_common.len() - 3..]);
    tf.push_instr_load_pos(&bft, 0);
    tf.push_instr_expect_roster_includes(pub_key.0, TEST_STAKE_IGNORED, 0);

    test_bytes(tf.write_to_bytes());
}

/// A bond names its finalizer by a zfinv2 address, `K` and `r`, and consensus refuses one whose
/// work stamp fails on the chain: the block bonding a matured coinbase to a fixture's address with
/// one bit of `r` flipped is refused, with nothing bonded and no hot key published. `_control`
/// bonds to the address as it is: the block is taken, and the stake reaches the roster under the
/// identity the chain derives from `K` and `BLAKE3(r)`, computed here from the identity's
/// definition (`zcash_primitives::bft::identity`) with BLAKE3 alone, not by the node's code.
fn bond_stamp_scene(name: &'static str, control: bool) {
    set_test_name(name);
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let network = regtest_network(&HARNESS_PARAMETERS);
    let chain_id = network.genesis_hash().0;
    let miner = TestKey::new(b"stamp miner");
    let miner_addr = miner.address();

    let address = fixture_finalizer(b"stamp-target");
    let mut target = address;
    if !control {
        target.intent_secret[0] ^= 1;
    }
    assert_eq!(target.stamp_passes(&chain_id), control);

    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    let mut pow_common = vec![gen.tip.clone()];
    pow_common.push(gen.next_coin_block(1));
    for block in &pow_common {
        tf.push_instr_load_pow(block, 0);
    }
    let coin = gen.ironwood.unspent()[0];
    let bond = staking_tx_create_bond_funded(&gen, b"stamp-bond", target, 100_000_000, &coin);
    let bonded = gen.next_block_with_txs(&miner_addr, &[bond]);
    if !control {
        assert_eq!(bonded.transactions.len(), 2, "no hot key is published for an address no fixture has");
        tf.push_instr_load_pow_rejected(&bonded, "work stamp fails on this chain");
        // The genesis block and those loaded above.
        tf.push_instr_expect_pow_chain_length(1 + pow_common.len(), 0);
        test_bytes(tf.write_to_bytes());
        return;
    }
    tf.push_instr_load_pow(&bonded, 0);
    pow_common.push(bonded);

    // The three headers after the bond point back to its block, so the TFC over them takes its
    // stake into the roster (as `crosslink_add_newcomer_to_roster_via_pow`).
    let mut after = Vec::new();
    for _ in 0..3 {
        let block = gen.next_block(&miner_addr);
        tf.push_instr_load_pow(&block, 0);
        after.push(block);
    }
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft = next_pos(pos_h, fat_ptr, &after);
    tf.push_instr_load_pos(&bft, 0);

    let derive = |context: &str, material: &[u8]| {
        let mut out = [0u8; 32];
        zcash_primitives::bft::scheme::derive(context, material, &mut out);
        out
    };
    let intent_commitment = derive("Crosslink intent v1", &address.intent_secret);
    let identity = derive("Crosslink identity v1", &[chain_id, address.cold_key_hash, intent_commitment].concat());
    assert_eq!(PubKeyID(identity), zebrad::crosslink::test_format::test_finalizer_identity(b"stamp-target"));
    tf.push_instr_expect_roster_includes(identity, TEST_STAKE_IGNORED, 0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_bond_to_an_address_whose_stamp_fails_is_refused() {
    bond_stamp_scene(function_name!(), false);
}

#[test]
fn crosslink_bond_to_an_address_whose_stamp_fails_is_refused_control() {
    bond_stamp_scene(function_name!(), true);
}


// ---------------------------------------------------------------------------------------
// The scenes drawn in FINALITY_DIAGRAM.html, as test-format files.
//
// These exist to be looked at: load one with the GUI's "View (no consensus)" button and the
// picture is built from the file's own blocks, so the third scene -- a best chain forking
// below the finalized block -- can be seen even though this node refuses it. "Load into
// zebra" runs the first two through the real admission path as well.
//
// Heights are chosen so this node's own finalized marker lands where the diagram writes
// `fin`. The marker is the snapshot of the newest TFC, `parent(headers[0])`
// (Snapshots and confirmation depth in the Trailing Finality ZIP), so the BFT chain in each scene stops at the block whose snapshot is the
// diagram's `fin`. The drawing reaches the same block with `LF` two TFCs behind the
// one the tip cites, and this tree has neither the LF lag nor the `candidate` clamp, so
// matching the drawn arrows and matching the drawn marker are different files. These match
// the marker. VIZ_GUI_FINALITY_RULES.md records the rest.
// ---------------------------------------------------------------------------------------

/// Where the scene files live: beside the other test-format data.
fn diagram_scene_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../crosslink-test-data")
        .join(name)
}

/// Re-stamps the generator's tip with a BFT pointer, giving that block a `context_bft`.
/// The merkle root still matches the transaction list; the commitment binds the pointer, so it is
/// recomputed. The block hash changes with it, which is why this has to happen before the next
/// block is generated from this one.
fn point_tip_at_bft(gen: &mut BlockGen, fat_ptr: &FatPointerToTFC) -> Arc<Block> {
    let root = cited_history(&gen.pointer_history, fat_ptr).root();
    point_tip_with_history(gen, fat_ptr, root)
}

/// As `point_tip_at_bft`, committing to `root` as the root of the cited certificates.
fn point_tip_with_history(gen: &mut BlockGen, fat_ptr: &FatPointerToTFC, root: [u8; 32]) -> Arc<Block> {
    let height = gen.tip.coinbase_height().expect("generated blocks have a height");
    // The generator pushes a block into its histories only when it builds the next one, so they
    // still end at the tip's parent.
    let commitment_bytes =
        BlockGen::commitment_bytes(&gen.network, height, &gen.history_tree, &gen.tip.transactions, &root);
    gen.tip = Arc::new(Block {
        fat_pointer_to_tfc: fat_ptr.clone(),
        header: Arc::new(BlockHeader {
            commitment_bytes: HexDebug(commitment_bytes),
            ..*gen.tip.header
        }),
        ..gen.tip.as_ref().clone()
    });
    gen.tip.clone()
}

/// A second valid transparent P2PKH miner, so a competing branch has different coinbases
/// and therefore different block hashes. Tex addresses are rejected by the Ironwood v6
/// coinbase builder ("Address not supported for miner rewards").
fn diagram_fork_miner() -> Address {
    Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash(
        [1u8; 20],
    ))
}

/// Scene 1 of the diagram: one PoW chain of ten blocks, three TFCs over sliding
/// sigma-windows, and the finalized marker on P5.
///
/// ```text
///   PoW           BFT             snapshot   file order
///   P1..P6        -                          P1..P6
///   -             bft0 [P4,P5,P6] P3         bft0
///   P7 -> bft0    -                          P7
///   -             bft1 [P5,P6,P7] P4         bft1
///   P8 -> bft1    -                          P8
///   -             bft2 [P6,P7,P8] P5         bft2
///   P9..P10 -> bft2                          P9, P10
/// ```
///
/// Each TFC finalizes the PARENT of its deepest header -- the carried headers are the
/// sigma confirmations above it -- so bft2 over [P6,P7,P8] is what puts the marker on P5. The
/// interleave cites each certificate in the first block built after it.
///
/// A TFC can only carry headers of PoW blocks that already exist, and a PoW block
/// can only point at a TFC that already exists, so the two chains have to be
/// interleaved this way; the diagram's `P10.context_bft = S6` with `S6` covering P8..P10
/// is not constructible at all, since the pointer is inside the hashed header.
fn diagram_scene_1(bonded: bool) -> (TF, Vec<Arc<Block>>) {
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = diagram_start(&mut tf, network, &miner_addr, bonded);
    let next = |pos_h: &mut u32, fat_ptr: &mut FatPointerToTFC, window: &[Arc<Block>]| diagram_next_pos(bonded, pos_h, fat_ptr, window);
    let push = |tf: &mut TF, bft: &TFCAndFatPointerToItWrap| diagram_push_pos(bonded, tf, bft);

    // pow[i] is the diagram's P(i + 1), so pow[4] is its P5. Bonded, it is at height
    // i + 1 + BONDED_SHIFT; unbonded, at height i + 1, as the diagram draws it.
    let mut pow: Vec<Arc<Block>> = vec![gen.tip.clone()];
    for _ in 2..=6 {
        pow.push(gen.next_block(&miner_addr));
    }
    for block in &pow {
        tf.push_instr_load_pow(block, 0);
    }

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());

    // bft0 over [P4,P5,P6], snapshot P3; P7 then cites it.
    let bft0 = next(pos_h, fat_ptr, &pow[3..6]);
    push(&mut tf, &bft0);
    gen.next_block(&miner_addr);
    pow.push(point_tip_at_bft(&mut gen, &bft0.0.fat_ptr));
    tf.push_instr_load_pow(pow.last().unwrap(), 0);

    // bft1 over [P5,P6,P7], snapshot P4; P8 then cites it.
    let bft1 = next(pos_h, fat_ptr, &pow[4..7]);
    push(&mut tf, &bft1);
    gen.next_block(&miner_addr);
    pow.push(point_tip_at_bft(&mut gen, &bft1.0.fat_ptr));
    tf.push_instr_load_pow(pow.last().unwrap(), 0);

    // bft2 over [P6,P7,P8]. Its snapshot is P5, so the finalized marker lands there.
    let bft2 = next(pos_h, fat_ptr, &pow[5..8]);
    push(&mut tf, &bft2);
    for _ in 9..=10 {
        gen.next_block(&miner_addr);
        pow.push(point_tip_at_bft(&mut gen, &bft2.0.fat_ptr));
        tf.push_instr_load_pow(pow.last().unwrap(), 0);
    }

    assert_eq!(pow.len(), 10);
    assert_eq!(
        bft2.0.block.snapshot_block_hash().0,
        pow[4].hash().0,
        "the newest TFC's snapshot must be P5, the diagram's fin"
    );

    (tf, pow)
}

// NOTE: the diagram scenes are built UNBONDED (`bonded == false`) for two readers only:
// - `crosslink_write_finality_diagram_scenes`: the files are pictures for the GUI's "View (no
//   consensus)" path and for `viz_responder::scene_tests`, which assert the diagram's own heights (P1 at 1, fin
//   at 5); bonding would put six blocks under P1.
// - `crosslink_block_hashes_are_pinned`: it pins scene 1's hashes, with no roster and unsigned
//   certificates.
// A real network has a roster from its BFT genesis on, so the tests that run a scene through the
// node build it bonded. If the pictures and the pin are ever re-recorded from the bonded scenes,
// delete `bonded` and these three helpers.

fn diagram_start(tf: &mut TF, network: Network, miner_addr: &Address, bonded: bool) -> BlockGen {
    match bonded {
        true => bonded_start(tf, network),
        false => BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, miner_addr),
    }
}

fn diagram_next_pos(bonded: bool, pos_h: &mut u32, fat_ptr: &mut FatPointerToTFC, window: &[Arc<Block>]) -> TFCAndFatPointerToItWrap {
    match bonded {
        true => next_signed_pos(pos_h, fat_ptr, window),
        false => next_pos(pos_h, fat_ptr, window),
    }
}

fn diagram_push_pos(bonded: bool, tf: &mut TF, bft: &TFCAndFatPointerToItWrap) {
    match bonded {
        true => push_decided_pos(tf, bft, 0),
        false => tf.push_instr_load_pos(bft, 0),
    }
}

/// Scene 2: the benign case, where a reorganization exposes an older BFT context so the
/// derived candidate moves backward while the whole new best chain still contains `fin`.
///
/// Scene 1, then a branch off P8 whose blocks cite `bft1` rather than `bft2`. The diagram
/// replaces P8-P10 with three Q blocks of higher work; regtest difficulty is constant, so
/// here the branch wins by being one block longer instead, Q9..Q11.
fn diagram_scene_2(bonded: bool) -> (TF, Vec<Arc<Block>>, Vec<Arc<Block>>) {
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let fork_addr = diagram_fork_miner();
    let mut gen = diagram_start(&mut tf, network, &miner_addr, bonded);

    let mut pow: Vec<Arc<Block>> = vec![gen.tip.clone()];
    for _ in 2..=6 {
        pow.push(gen.next_block(&miner_addr));
    }
    for block in &pow {
        tf.push_instr_load_pow(block, 0);
    }

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());

    let bft0 = diagram_next_pos(bonded, pos_h, fat_ptr, &pow[3..6]);
    diagram_push_pos(bonded, &mut tf, &bft0);
    gen.next_block(&miner_addr);
    pow.push(point_tip_at_bft(&mut gen, &bft0.0.fat_ptr));
    tf.push_instr_load_pow(pow.last().unwrap(), 0);

    let bft1 = diagram_next_pos(bonded, pos_h, fat_ptr, &pow[4..7]);
    diagram_push_pos(bonded, &mut tf, &bft1);
    gen.next_block(&miner_addr);
    pow.push(point_tip_at_bft(&mut gen, &bft1.0.fat_ptr));
    tf.push_instr_load_pow(pow.last().unwrap(), 0);

    // The competing branch starts from P8, which already carries its bft1 pointer, so both
    // branches descend from the same block.
    let mut fork_gen = gen.clone();

    let bft2 = diagram_next_pos(bonded, pos_h, fat_ptr, &pow[5..8]);
    diagram_push_pos(bonded, &mut tf, &bft2);
    for _ in 9..=10 {
        gen.next_block(&miner_addr);
        pow.push(point_tip_at_bft(&mut gen, &bft2.0.fat_ptr));
        tf.push_instr_load_pow(pow.last().unwrap(), 0);
    }

    // Q9..Q11 cite bft1: an older context than P9..P10's bft2, which is what makes the
    // derived candidate move backward. The Extension rule still holds -- their parent P8
    // cites bft1 too, so the pointer never regresses along the branch.
    let mut fork: Vec<Arc<Block>> = Vec::new();
    for _ in 9..=11 {
        fork_gen.next_block(&fork_addr);
        fork.push(point_tip_at_bft(&mut fork_gen, &bft1.0.fat_ptr));
        tf.push_instr_load_pow(fork.last().unwrap(), 0);
    }

    assert_eq!(pow.len(), 10);
    assert_eq!(fork.len(), 3);
    assert_eq!(
        fork[0].header.previous_block_hash,
        pow[7].hash(),
        "the branch must fork from P8"
    );

    (tf, pow, fork)
}

/// Scene 3: the exceptional case, where the raw best chain forks below `fin`.
///
/// P1..P8 with the BFT chain finalizing P5, then C4..C9 forking from P3 -- one block
/// longer than P4..P8, so it is the heaviest chain -- and citing `bft0`, whose own headers
/// sit on the branch it conflicts with.
///
/// This node will not hold this state: committing `fin` discards the non-finalized
/// branches that do not hold it, and a fork below the finalized block is
/// refused on ingest. It is a view-only scene, and there is no test that runs it through
/// the node, because the behaviour under test would be the refusal rather than the
/// picture.
fn diagram_scene_3(bonded: bool, fork_flags: u32) -> (TF, Vec<Arc<Block>>, Vec<Arc<Block>>) {
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let fork_addr = diagram_fork_miner();
    let mut gen = diagram_start(&mut tf, network, &miner_addr, bonded);

    let mut pow: Vec<Arc<Block>> = vec![gen.tip.clone()];
    for _ in 2..=3 {
        pow.push(gen.next_block(&miner_addr));
    }
    // The conflicting branch forks from P3, below everything the BFT chain finalizes.
    let mut fork_gen = gen.clone();
    for _ in 4..=6 {
        pow.push(gen.next_block(&miner_addr));
    }
    for block in &pow {
        tf.push_instr_load_pow(block, 0);
    }

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());

    let bft0 = diagram_next_pos(bonded, pos_h, fat_ptr, &pow[3..6]);
    diagram_push_pos(bonded, &mut tf, &bft0);
    gen.next_block(&miner_addr);
    pow.push(point_tip_at_bft(&mut gen, &bft0.0.fat_ptr));
    tf.push_instr_load_pow(pow.last().unwrap(), 0);

    let bft1 = diagram_next_pos(bonded, pos_h, fat_ptr, &pow[4..7]);
    diagram_push_pos(bonded, &mut tf, &bft1);
    gen.next_block(&miner_addr);
    pow.push(point_tip_at_bft(&mut gen, &bft1.0.fat_ptr));
    tf.push_instr_load_pow(pow.last().unwrap(), 0);

    // Snapshot P5. Everything after this conflicts with it. Without P9's citation,
    // `fin` would stop at P4 under Rule L1 of the Trailing Finality ZIP.
    let bft2 = diagram_next_pos(bonded, pos_h, fat_ptr, &pow[5..8]);
    diagram_push_pos(bonded, &mut tf, &bft2);
    gen.next_block(&miner_addr);
    pow.push(point_tip_at_bft(&mut gen, &bft2.0.fat_ptr));
    tf.push_instr_load_pow(pow.last().unwrap(), 0);

    // C4..C6 carry no BFT pointer: bft0's snapshot is P3, and the depth rule in the fat-pointer
    // check lets nothing below P3 + sigma + 1 = 7 carry that certificate.
    // C7..C10 then cite bft0, whose headers sit on the branch this one conflicts with -- the
    // point of the scene.
    let mut fork: Vec<Arc<Block>> = Vec::new();
    for height in 4..=10 {
        fork_gen.next_block(&fork_addr);
        if height >= 7 {
            fork.push(point_tip_at_bft(&mut fork_gen, &bft0.0.fat_ptr));
        } else {
            fork.push(fork_gen.tip.clone());
        }
        // A refused fork is refused at its first block; the rest wait on a parent that never
        // commits, so the node answers them pending.
        let flags = if fork_flags != 0 && height > 4 { SHOULD_DEFER } else { fork_flags };
        tf.push_instr_load_pow(fork.last().unwrap(), flags);
    }

    assert_eq!(pow.len(), 9);
    assert_eq!(fork.len(), 7);
    assert_eq!(
        fork[0].header.previous_block_hash,
        pow[2].hash(),
        "the conflicting branch must fork from P3"
    );

    (tf, pow, fork)
}

/// Writes the three diagram scenes to `crosslink-test-data/`. Boots nothing: the files are
/// built from `BlockGen` alone, so this runs alongside anything else.
#[test]
fn crosslink_write_finality_diagram_scenes() {
    let (tf1, pow1) = diagram_scene_1(false);
    let (tf2, pow2, fork2) = diagram_scene_2(false);
    let (tf3, pow3, fork3) = diagram_scene_3(false, 0);

    // The first two scenes share their common prefix exactly, so scene 2 really is scene 1
    // plus a branch rather than a differently-generated chain.
    assert_eq!(
        pow1.iter().map(|b| b.hash()).collect::<Vec<_>>(),
        pow2.iter().map(|b| b.hash()).collect::<Vec<_>>()
    );
    assert_eq!(pow3.len() + fork3.len(), 16);
    assert_eq!(fork2.len(), 3);

    for (tf, name) in [
        (tf1, "finality_diagram_1_candidate.zeccltf"),
        (tf2, "finality_diagram_2_benign_reorg.zeccltf"),
        (tf3, "finality_diagram_3_conflicting_fork.zeccltf"),
    ] {
        let path = diagram_scene_path(name);
        assert!(tf.write_to_file(&path), "could not write {}", path.display());
    }
}

/// Scene 1 through the real admission path: the chain reaches P10 and the finalized marker
/// sits on P5.
#[test]
fn crosslink_finality_diagram_1_candidate() {
    set_test_name(function_name!());
    let (mut tf, pow) = diagram_scene_1(true);

    tf.push_instr_expect_pow_chain_length(11 + BONDED_SHIFT, 0);
    tf.push_instr_expect_pos_chain_length(3, 0);
    tf.push_instr_expect_pow_block_finality(&pow[4].hash(), Some(TFLBlockFinality::Finalized), 0);
    tf.push_instr_expect_pow_block_finality(
        &pow[5].hash(),
        Some(TFLBlockFinality::NotYetFinalized),
        0,
    );

    tf.push_instr_expect_pow_tip(&pow[9].hash(), 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[4].hash()), 0);
    test_bytes(tf.write_to_bytes());
}

/// L3. The activation block has no pointer. Its roster ancestor is already final
/// before the first vote, and the marker survives a crash at this boundary.
#[test]
fn crosslink_fin_at_activation_survives_restart() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let bootstrap = BFT_ROUNDS_PARAMETERS.bootstrap;
    let activation = bootstrap.finality_height().unwrap();
    let scene = bft_rounds_scene_loading_to(&mut tf, &[true], activation - 1);
    let roster = scene.pow_at(bootstrap.roster_height().unwrap()).hash();
    tf.push_instr_expect_finalized_tip(None, 0);
    tf.push_instr_load_pow(scene.pow_at(activation), 0);
    tf.push_instr_expect_finalized_tip(Some(&roster), 0);
    tf.push_instr_restart(true);
    tf.push_instr_expect_finalized_tip(Some(&roster), 0);
    test_bytes(tf.write_to_bytes());
}

/// L2. The same database must yield the exact marker after both kinds of restart.
#[test]
fn crosslink_fin_survives_restarts() {
    set_test_name(function_name!());
    let (mut tf, pow) = diagram_scene_1(true);
    let finalized = pow[4].hash();
    tf.push_instr_expect_finalized_tip(Some(&finalized), 0);
    for abort in [true, false] {
        tf.push_instr_restart(abort);
        tf.push_instr_expect_finalized_tip(Some(&finalized), 0);
    }
    test_bytes(tf.write_to_bytes());
}

/// Scene 2 through the real admission path: the longer branch off P8 becomes the best
/// chain, and the finalized marker does not move, because no TFC decided.
#[test]
fn crosslink_finality_diagram_2_benign_reorg() {
    set_test_name(function_name!());
    let (mut tf, pow, fork) = diagram_scene_2(true);

    tf.push_instr_expect_pow_chain_length(12 + BONDED_SHIFT, 0);
    tf.push_instr_expect_pos_chain_length(3, 0);
    tf.push_instr_expect_pow_block_finality(&pow[4].hash(), Some(TFLBlockFinality::Finalized), 0);

    tf.push_instr_expect_pow_tip(&fork[2].hash(), 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[4].hash()), 0);
    test_bytes(tf.write_to_bytes());
}

/// Scene 2's best chain and decided TFCs, as `export-chain` would read them from the node
/// that ran it: genesis, the BONDED_SHIFT blocks `bonded_start` loads below P1, P1..P8, Q9..Q11,
/// and bft0..bft2.
fn diagram_scene_2_chain_prefix() -> zebra_state::ChainPrefix {
    let (tf, pow, fork) = diagram_scene_2(true);
    let bytes = tf.write_to_bytes();
    let instrs = TF::read_from_bytes(&bytes).expect("the scene reads back").instrs;
    // `bonded_start` loads its blocks first, then P1, so the scene's first BONDED_SHIFT LOAD_POW
    // blocks are the ones below P1.
    let setup: Vec<Arc<Block>> = instrs
        .iter()
        .filter(|instr| instr.kind == TFInstr::LOAD_POW)
        .take(BONDED_SHIFT)
        .map(|instr| Arc::new(Block::zcash_deserialize_with_signatures(instr.data_slice(&bytes)).expect("the scene's blocks parse")))
        .collect();
    assert_eq!(setup.last().map(|block| block.hash()), Some(pow[0].header.previous_block_hash), "the setup ends below P1");
    let decisions = instrs
        .iter()
        .filter_map(|instr| read_load_pos(&bytes, instr))
        .map(|(block, fat_pointer)| zebra_state::BftDecision { block, fat_pointer })
        .collect();
    let best_chain = std::iter::once(zebra_chain::block::genesis::regtest_genesis_block())
        .chain(setup)
        .chain(pow[..8].iter().cloned())
        .chain(fork)
        .collect();
    zebra_state::ChainPrefix::new(best_chain, decisions).expect("P8 is Q9's parent")
}

/// A chain prefix file of scene 2 loads through the real admission paths. The node ends on the
/// file's best chain and holds the TFCs the cutoff kept. Its finalized marker sits where
/// following that chain puts it: on P4, which the branch's own pointer to bft1 finalizes. The
/// scene's node had moved it to P5 while the abandoned P9..P10 were its best chain, and that
/// memory is not part of the chain.
fn chain_prefix_of_scene_2_loads(cutoff: zebra_state::BftCutoff, trusted: bool) {
    let prefix = diagram_scene_2_chain_prefix();
    let mut tf = zebrad::crosslink::chain_prefix::prefix_tf(&HARNESS_PARAMETERS, &prefix, cutoff);
    let (_, tip) = prefix.tip().expect("the prefix has blocks");
    let p4 = prefix.blocks[4 + BONDED_SHIFT].hash();
    let p5 = prefix.blocks[5 + BONDED_SHIFT].hash();

    tf.push_instr_expect_pow_chain_length(prefix.blocks.len(), 0);
    tf.push_instr_expect_pow_tip(&tip, 0);
    tf.push_instr_expect_pos_chain_length(prefix.bft_count(cutoff), 0);
    tf.push_instr_expect_finalized_tip(Some(&p4), 0);
    tf.push_instr_expect_pow_block_finality(&p4, Some(TFLBlockFinality::Finalized), 0);
    tf.push_instr_expect_pow_block_finality(&p5, Some(TFLBlockFinality::NotYetFinalized), 0);

    let trusted_before = if trusted { tf.instrs.len() } else { 0 };
    *zebrad::crosslink::TEST_READ_OPTIONS.lock().unwrap() = zebrad::crosslink::test_format::ReadOptions { trusted_before, race: false, importing_prefix: true, ..zebrad::crosslink::test_format::ReadOptions::UNTRUSTED };
    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_chain_prefix_cited_loads() {
    set_test_name(function_name!());
    let prefix = diagram_scene_2_chain_prefix();
    // Q9..Q11 and P8 cite bft1; bft2 was cited only by the abandoned P9..P10.
    assert_eq!(prefix.bft_count(zebra_state::BftCutoff::Cited), 2);
    chain_prefix_of_scene_2_loads(zebra_state::BftCutoff::Cited, false);
}

#[test]
fn crosslink_chain_prefix_supported_loads() {
    set_test_name(function_name!());
    let prefix = diagram_scene_2_chain_prefix();
    // bft2's snapshot, P5, is on the best chain, so the prefix can validate it.
    assert_eq!(prefix.bft_count(zebra_state::BftCutoff::Supported), 3);
    chain_prefix_of_scene_2_loads(zebra_state::BftCutoff::Supported, false);
}

#[test]
fn crosslink_chain_prefix_trusted_loads() {
    set_test_name(function_name!());
    chain_prefix_of_scene_2_loads(zebra_state::BftCutoff::Cited, true);
}

/// A chain prefix carrying a decision of height 1 that was decided on a re-proposal: round 1's
/// proposer re-proposed the value locked in round 0, so its chunk signatures cover valid round 0.
/// The database does not store the valid round, so the exporter reads it back from the signatures
/// (`BftDecision::recover_valid_round`, as `chain_prefix` in zebra-state's read service does) and
/// writes the decision as `export-chain` does (`push_decision`: LOAD_POS with those signatures and
/// that valid round). `proposer_signs_certificate` picks whether round 1's proposer is among the
/// precommit signatures of the certificate; the other signers are a two-thirds quorum either way.
fn exported_reproposal_scene(proposer_signs_certificate: bool) -> TF {
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    // A synthetic finalizer proposes both rounds, so the test can sign as either.
    let scene = bft_rounds_scene(&mut tf, &[false, false]);
    let proposer = scene.proposer(1, 1);
    assert_ne!(proposer, TF_BFT_THE_NODE, "the scene puts a synthetic finalizer at 1.1");
    // Waits for BFT to have started, so height 1 is the one being decided.
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);

    let block = scene.height_1_proposal(20);
    let proposer_seed = synthetic_finalizer_seed(proposer);
    let other_seeds: Vec<String> = scene
        .finalizers
        .iter()
        .map(|&k| u64::from(k))
        .filter(|&k| k != proposer)
        .map(synthetic_finalizer_seed)
        .collect();
    let mut signer_seeds: Vec<&[u8]> = std::iter::once(TEST_NODE_FINALIZER_SEED.as_bytes())
        .chain(other_seeds.iter().map(|seed| seed.as_bytes()))
        .collect();
    if proposer_signs_certificate {
        signer_seeds.push(proposer_seed.as_bytes());
    }
    // The node and the two other synthetic finalizers hold more than two-thirds of the stake: the
    // node's is at least each synthetic finalizer's (`bft_rounds_scene`).
    let fat_pointer = signed_fat_pointer(&block, 1, 1, &signer_seeds, &[0; 32]);
    let proposer_key = zebra_crosslink::rng_private_public_key_from_address(proposer_seed.as_bytes()).0;
    let proposal_sigs = bft_proposal_sigs(&proposer_key, &block, 1, 0, &[0; 32]);

    // What the exporter writes: the valid round it can recover, else -1 (and a warning).
    let mut decision = zebra_state::BftDecision { block, fat_pointer, proposal_sigs, valid_round: -1 };
    if let Some(valid_round) = decision.recover_valid_round(&[]) {
        decision.valid_round = valid_round;
    }
    let zebra_state::BftDecision { block, fat_pointer, proposal_sigs, valid_round } = decision;
    let data = BftBlockAndFatPointerToItWrap(BftBlockAndFatPointerToIt { block, fat_ptr: fat_pointer });
    tf.push_instr_load_pos_signed(&data, &proposal_sigs, valid_round, 0);
    tf.push_instr_expect_pos_chain_length(2, 0);
    tf
}

/// A re-proposed decision whose proposer also signed the certificate survives export and import:
/// the exporter finds the valid round under the proposer's key among the signers.
#[test]
fn crosslink_chain_prefix_keeps_a_reproposal_its_proposer_certified() {
    set_test_name(function_name!());
    test_bytes(exported_reproposal_scene(true).write_to_bytes());
}

/// A re-proposed decision whose proposer did not sign the certificate must survive export and
/// import too: the network decided it, and its certificate is a quorum. The exporter tries only
/// the certificate's signers as the proposer, so it cannot recover valid round 0 and writes -1,
/// and the import refuses the proposer's signatures ("proposal chunk 0 is not signed by …").
/// After that refusal every later PoW block of a real prefix waits behind the missing decision.
/// Seen on the featurenet at BFT height 2272, decided in round 5.
#[test]
fn crosslink_chain_prefix_keeps_a_reproposal_its_proposer_did_not_certify() {
    set_test_name(function_name!());
    test_bytes(exported_reproposal_scene(false).write_to_bytes());
}

// TODO:
// - reject signatures from outside the roster
// - reject pos block with < 2/3rds roster stake
// - reject pos block with signatures from the previous, but not current roster
// > require correctly-signed incorrect data:
//   - reject pos block with > sigma headers
//   - reject pos block with < sigma headers
//   - reject pos block where headers don't form subchain (hdrs[i].hash() != hdrs[i+1].previous_block_hash)
//   - repeat all signature tests but for the *next* pos block's fat pointer back
// - reject pos block that does have the correct fat pointer *hash* to prev block
// ...

/// Scene 3 through the real admission path, which refuses it: the conflicting branch
/// forks below the finalized block, so none of it is admitted and the best chain stays
/// P8. The scene file itself carries no SHOULD_FAIL flags -- it is a picture for the
/// GUI's "View (no consensus)" path, where the branch is drawn as the diagram draws it.
#[test]
fn crosslink_finality_diagram_3_conflicting_fork_is_refused() {
    set_test_name(function_name!());
    let (mut tf, pow, _fork) = diagram_scene_3(true, SHOULD_FAIL);

    tf.push_instr_expect_pow_chain_length(10 + BONDED_SHIFT, 0);
    tf.push_instr_expect_pos_chain_length(3, 0);
    tf.push_instr_expect_pow_block_finality(&pow[4].hash(), Some(TFLBlockFinality::Finalized), 0);

    tf.push_instr_expect_pow_tip(&pow[8].hash(), 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[4].hash()), 0);
    test_bytes(tf.write_to_bytes());
}

/// A staking amount above MAX_MONEY is rejected like any invalid block. It used to abort the node:
/// the amount comes off the wire unchecked, converting it to an Amount asserted, and the profiles
/// set panic = "abort". The amount is a power of 10, as a new bond's must be.
#[test]
fn crosslink_reject_pow_block_with_oversized_staking_amount() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen =
        BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    tf.push_instr_load_pow(&gen.tip, 0);

    let target = fixture_finalizer(b"staking-target");
    let oversized = 10_000_000_000_000_000;
    assert!(oversized > zebra_chain::amount::MAX_MONEY as u64);
    let block = gen.next_block_with_txs(
        &miner_addr,
        &[staking_tx_create_bond(gen.next_upgrade(), b"oversized-bond", target, oversized)],
    );
    tf.push_instr_load_pow(&block, SHOULD_FAIL);

    // Answering this needs the node still running, with its chain unchanged.
    tf.push_instr_expect_pow_chain_length(2, 0);

    test_bytes(tf.write_to_bytes());
}

/// Harness parameters with a staking calendar a scene can withdraw on after `bonded_start`.
///
/// `bonded_start` bonds the supplied finalizer at height BONDED_SHIFT, which the day window
/// must reach, and three withdrawals must fit in a staking day after finality reaches the
/// start of it (rule D, or C with one period), which takes sigma + 1 blocks and one more for
/// the TFC that says so. The short calendar's window is shorter than either.
fn withdrawal_parameters() -> zcash_primitives::bft::ZcashCrosslinkParameters {
    let params = HARNESS_PARAMETERS;
    let short = short_staking(&params);
    let day_window = short.day_window.max(BONDED_SHIFT as u32 + 1).max(2 * params.bc_confirmation_depth_sigma as u32 + 4);
    let action_delay = short.action_delay.max(day_window + 1);
    let staking = zcash_primitives::bft::StakingParameters { day_window, action_delay, period: short.period.max(day_window + action_delay) };
    assert!(staking.is_valid());
    zcash_primitives::bft::ZcashCrosslinkParameters { staking, ..params }
}

/// Takes three bonds through a lifecycle in real blocks, and at each stage offers a block with a
/// pair of actions that each apply alone but not together: unbond then redelegate (STAKING_AUDIT
/// S3), and one bond withdrawn twice. The second action of each pair spends the first, so only the
/// bond's state can refuse it. Each bad block is built on a copy of the generator, so the good block
/// at the same height follows it; the node must reject the bad one and still accept the good one.
#[test]
fn crosslink_reject_action_on_a_bond_after_it_unbonds_or_withdraws_in_the_block() {
    set_test_name(function_name!());
    const AMOUNT: u64 = 10_000_000;

    let params = withdrawal_parameters();
    let staking = params.staking;
    let sigma = params.bc_confirmation_depth_sigma as u32;
    let mut tf = TF::new(&params);
    let network = regtest_network(&params);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let finalizer = |seed: &[u8]| {
        fixture_finalizer(seed)
    };
    let supplied = finalizer(synthetic_finalizer_seed(SUPPLIED_FINALIZER).as_bytes());
    let (target, other) = (finalizer(b"finalizer-a"), finalizer(b"finalizer-b"));

    let mut gen = bonded_start(&mut tf, network.clone());
    let height = |gen: &BlockGen| gen.tip.coinbase_height().expect("generated blocks have a height").0;
    let mut blocks = std::collections::BTreeMap::new();
    let mut load = |tf: &mut TF, block: Arc<Block>| {
        tf.push_instr_load_pow(&block, 0);
        blocks.insert(block.coinbase_height().expect("generated blocks have a height").0, block);
    };

    // The bonds are made on one staking day, act on the next and withdraw on the one after, once
    // the chain has finalized what the withdrawal rule asks for.
    let (created_at, unbonded_at) = (staking.period, 2 * staking.period);
    let rule = zcash_primitives::bft::WITHDRAWAL_FINALITY.expect("a withdrawal finality rule is selected");
    let required = staking.withdrawal_required_finalized(rule, unbonded_at);
    let withdrawn_at = (3 * staking.period).max(required + sigma + 2);
    assert!(withdrawn_at + 1 < 3 * staking.period + staking.day_window);

    let seeds: [&[u8]; 3] = [b"bond-a", b"bond-b", b"bond-c"];
    load(&mut tf, gen.next_coin_block(seeds.len()));
    while height(&gen) + 1 < created_at {
        load(&mut tf, gen.next_block(&miner));
    }
    let upgrade = gen.next_upgrade();
    let creates: Vec<_> = seeds
        .iter()
        .zip(gen.ironwood.unspent())
        .map(|(seed, coin)| staking_tx_create_bond_funded(&gen, seed, target, AMOUNT, coin))
        .collect();
    load(&mut tf, gen.next_block_with_txs(&miner, &creates));
    assert_eq!(height(&gen), created_at);

    // A bond withdraws exactly what it holds: what it earned up to the block before it unbonded.
    let bond_key = |seed: &[u8]| bond_key_of(seed);
    let mut model = PayoutModel::new(&network, &[(bond_key(b"supplied-bond"), SUPPLIED_STAKE, supplied.identity(&test_chain_id()).0)]);
    for height in BONDED_SHIFT as u32..unbonded_at {
        if height == created_at {
            for seed in seeds {
                model.create(bond_key(seed), AMOUNT, target.identity(&test_chain_id()).0);
            }
        }
        model.pay_split(pos_issuance(&network, height));
    }
    let holds = |seed: &[u8]| model.value(bond_key(seed));

    while height(&gen) + 1 < unbonded_at {
        load(&mut tf, gen.next_block(&miner));
    }
    let [create_a, create_b, create_c] = <[_; 3]>::try_from(creates).expect("three bonds");
    let unbond_a = staking_tx_unbond(upgrade, b"bond-a", &create_a);
    let unbond_b = staking_tx_unbond(upgrade, b"bond-b", &create_b);
    load(&mut tf, gen.next_block_with_txs(&miner, &[unbond_a.clone(), unbond_b.clone()]));
    assert_eq!(height(&gen), unbonded_at);

    // Bond C unbonds, then redelegates in the same block. Each is valid on its own here.
    let unbond_c = staking_tx_unbond(upgrade, b"bond-c", &create_c);
    let redelegate_unbonded = staking_tx_redelegate(upgrade, b"bond-c", target, other, &unbond_c);
    tf.push_instr_load_pow_rejected(&gen.clone().next_block_with_txs(&miner, &[unbond_c, redelegate_unbonded]), "cannot redelegate unbonding bond");
    tf.push_instr_expect_pow_chain_length(unbonded_at as usize + 1, 0);
    load(&mut tf, gen.next_block_with_txs(&miner, &[staking_tx_redelegate(upgrade, b"bond-c", target, other, &create_c)]));

    while height(&gen) + 1 < withdrawn_at - 1 {
        load(&mut tf, gen.next_block(&miner));
    }
    let tail: Vec<Arc<Block>> = (required + 1..=required + sigma).map(|height| blocks[&height].clone()).collect();
    let decision = next_signed_pos_at_round(&mut 0, &mut FatPointerToTFC::null(), &tail, 0);
    push_decided_pos(&mut tf, &decision, 0);
    let citing = |gen: &mut BlockGen, txs: &[Arc<Transaction>]| {
        gen.next_block_with_txs(&miner, txs);
        point_tip_at_bft(gen, &decision.0.fat_ptr)
    };
    tf.push_instr_load_pow(&citing(&mut gen, &[]), 0);
    let withdraw_b = staking_tx_withdraw(upgrade, b"bond-b", holds(b"bond-b"), 0, &unbond_b);
    tf.push_instr_load_pow(&citing(&mut gen, &[withdraw_b]), 0);
    assert_eq!(height(&gen), withdrawn_at);

    // Bond A withdrawn twice in one block.
    let withdraw_a = staking_tx_withdraw(upgrade, b"bond-a", holds(b"bond-a"), 0, &unbond_a);
    let again = staking_tx_withdraw(upgrade, b"bond-a", holds(b"bond-a"), 0, &withdraw_a);
    tf.push_instr_load_pow_rejected(&citing(&mut gen.clone(), &[withdraw_a.clone(), again]), "of a bond that does not exist");
    tf.push_instr_expect_pow_chain_length(withdrawn_at as usize + 1, 0);
    tf.push_instr_load_pow(&citing(&mut gen, &[withdraw_a]), 0);
    tf.push_instr_expect_pow_chain_length(withdrawn_at as usize + 2, 0);

    test_bytes(tf.write_to_bytes());
}

/// A bond withdraws only once the chain the block extends has finalized the height the
/// selected withdrawal finality rule requires (#287). A withdrawal waits while
/// finality is stalled, so the stake stays slashable.
///
/// The bond unbonds on one staking day and is withdrawn on the next. No block cites a TFC,
/// so finality is stalled and the withdrawal is refused. Then the tip cites a TFC finalizing
/// the block just below the required height, which is still refused, and then one finalizing the
/// required height itself, which lets it through. The heights follow the selected rule, so the
/// scene holds for each of `zcash_primitives::bft::WithdrawalFinality`'s rules. With the rule off
/// (`WITHDRAWAL_FINALITY` is `None`) both refusals are accepted and this fails.
#[test]
fn crosslink_withdrawal_waits_for_finality() {
    set_test_name(function_name!());
    test_bytes(withdrawal_finality_scene(WithdrawalCase::Boundary));
}

/// As `crosslink_withdrawal_waits_for_finality`, with the TFC
/// that finalizes far enough cited before the first withdrawal, which then goes through: the
/// refusals there come from finality alone.
#[test]
fn crosslink_withdrawal_waits_for_finality_control() {
    set_test_name(function_name!());
    test_bytes(withdrawal_finality_scene(WithdrawalCase::Early));
}

/// S2 / WD5. Neither the local marker nor the withdrawal block's own citation
/// may stand in for the citation on its parent.
#[test]
fn crosslink_withdrawal_uses_its_own_parent() {
    set_test_name(function_name!());
    test_bytes(withdrawal_finality_scene(WithdrawalCase::Fork));
}

enum WithdrawalCase {
    Boundary,
    Early,
    Fork,
}

fn withdrawal_finality_scene(case: WithdrawalCase) -> Vec<u8> {
    const BOND: &[u8] = b"withdrawal-finality-bond";
    const REFUSAL: &str = "withdrawal waits for finality";

    let params = withdrawal_parameters();
    let staking = params.staking;
    let sigma = params.bc_confirmation_depth_sigma as u32;
    // While no rule is selected the scene is built for D, so the control still runs.
    let rule = zcash_primitives::bft::WITHDRAWAL_FINALITY.unwrap_or(zcash_primitives::bft::WithdrawalFinality::NextStakingPeriod);
    let mut tf = TF::new(&params);
    let network = regtest_network(&params);

    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = bonded_start(&mut tf, network.clone());
    let height = |gen: &BlockGen| gen.tip.coinbase_height().expect("generated blocks have a height").0;

    // The bond is created on one staking day, unbonds on the next and withdraws on the one after,
    // where the action delay has passed. A withdrawal needs the chain to have finalized
    // `required`. A TFC finalizing it carries the sigma blocks above it, and a block may cite
    // it from sigma + 1 above that, so the first attempt, at `first_try`, is late enough for the
    // control to cite it the block before.
    let (created_at, unbonded_at) = (staking.period, 2 * staking.period);
    let required = staking.withdrawal_required_finalized(rule, unbonded_at);
    let first_try = (3 * staking.period).max(required + sigma + 2);
    assert!(first_try >= unbonded_at + staking.action_delay);
    assert!(first_try + 2 < 3 * staking.period + staking.day_window, "three withdrawal attempts fit in one staking day under {rule:?}");

    // Every block loaded from here on, by height, for the TFCs to carry.
    let mut blocks: BTreeMap<u32, Arc<Block>> = BTreeMap::new();
    fn load(tf: &mut TF, blocks: &mut BTreeMap<u32, Arc<Block>>, block: Arc<Block>) {
        tf.push_instr_load_pow(&block, 0);
        blocks.insert(block.coinbase_height().expect("generated blocks have a height").0, block);
    }
    let mine_until = |gen: &mut BlockGen, tf: &mut TF, blocks: &mut BTreeMap<u32, Arc<Block>>, next_height: u32| {
        while height(gen) + 1 < next_height {
            load(tf, blocks, gen.next_block(&miner));
        }
    };
    // The next block with `txs`, citing `fat_ptr`. Once a block cites a TFC, every block
    // after it must cite one at least as far on (Extension), and a new block cites none.
    let next_citing = |gen: &mut BlockGen, txs: &[Arc<Transaction>], fat_ptr: &FatPointerToTFC| {
        gen.next_block_with_txs(&miner, txs);
        point_tip_at_bft(gen, fat_ptr)
    };
    let target = fixture_finalizer(synthetic_finalizer_seed(SUPPLIED_FINALIZER).as_bytes());

    // Decides the next TFC, finalizing `snapshot`: it carries the sigma blocks above it.
    let finalizing = |tf: &mut TF, blocks: &BTreeMap<u32, Arc<Block>>, pos_h: &mut u32, fat_ptr: &mut FatPointerToTFC, snapshot: u32| {
        let tail: Vec<Arc<Block>> = (snapshot + 1..=snapshot + sigma).map(|height| blocks[&height].clone()).collect();
        let bft = next_signed_pos_at_round(pos_h, fat_ptr, &tail, 0);
        assert_eq!(bft.0.block.snapshot_block_hash().0, blocks[&snapshot].hash().0);
        push_decided_pos(tf, &bft, 0);
        bft
    };

    // A bond earns from the block that creates it to the one before it unbonds, and withdraws
    // exactly what it then holds. `bonded_start` bonded the supplied finalizer at BONDED_SHIFT.
    const BONDED: u64 = 10_000_000;
    let bond_key = bond_key_of(BOND);
    let withdrawn = {
        let supplied = bond_key_of(b"supplied-bond");
        let mut model = PayoutModel::new(&network, &[(supplied, SUPPLIED_STAKE, target.identity(&test_chain_id()).0)]);
        for height in BONDED_SHIFT as u32..unbonded_at {
            if height == created_at {
                model.create(bond_key, BONDED, target.identity(&test_chain_id()).0);
            }
            model.pay_split(pos_issuance(&network, height));
        }
        model.value(bond_key)
    };

    let block = gen.next_coin_block(1);
    load(&mut tf, &mut blocks, block);
    mine_until(&mut gen, &mut tf, &mut blocks, created_at);
    let create = staking_tx_create_bond_funded(&gen, BOND, target, BONDED, &gen.ironwood.unspent()[0]);
    let block = gen.next_block_with_txs(&miner, &[create.clone()]);
    load(&mut tf, &mut blocks, block);
    assert_eq!(height(&gen), created_at);

    mine_until(&mut gen, &mut tf, &mut blocks, unbonded_at);
    let unbond = staking_tx_unbond(gen.next_upgrade(), BOND, &create);
    let block = gen.next_block_with_txs(&miner, &[unbond.clone()]);
    load(&mut tf, &mut blocks, block);
    assert_eq!(height(&gen), unbonded_at);

    let withdraw = staking_tx_withdraw(gen.next_upgrade(), BOND, withdrawn, 0, &unbond);

    mine_until(&mut gen, &mut tf, &mut blocks, first_try - 1);
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());

    if matches!(case, WithdrawalCase::Fork) {
        let enough = finalizing(&mut tf, &blocks, pos_h, fat_ptr, required);
        let pointer = &enough.0.fat_ptr;
        let mut citing = gen.clone();
        for _ in 0..3 {
            tf.push_instr_load_pow(&gen.next_block(&miner), 0);
        }
        // A shorter chain cites the decision. The withdrawal is valid here,
        // although the best tip has no citation and fin is still unset.
        tf.push_instr_load_pow(&next_citing(&mut citing, &[], pointer), 0);
        tf.push_instr_load_pow(&next_citing(&mut citing, &[withdraw.clone()], pointer), 0);
        tf.push_instr_expect_pow_tip(&gen.tip.hash(), 0);
        tf.push_instr_expect_finalized_tip(None, 0);

        // Let that chain overtake. The same transaction extending the old
        // best tip now fails, even though fin and the child both suffice.
        for _ in 0..2 {
            tf.push_instr_load_pow(&next_citing(&mut citing, &[], pointer), 0);
        }
        tf.push_instr_expect_pow_tip(&citing.tip.hash(), 0);
        tf.push_instr_expect_finalized_tip(Some(&blocks[&required].hash()), 0);
        tf.push_instr_load_pow(&next_citing(&mut gen, &[withdraw], pointer), SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason(REFUSAL, 0);
        return tf.write_to_bytes();
    }

    if matches!(case, WithdrawalCase::Early) {
        let enough = finalizing(&mut tf, &blocks, pos_h, fat_ptr, required);
        let block = next_citing(&mut gen, &[], &enough.0.fat_ptr);
        load(&mut tf, &mut blocks, block);
        assert_eq!(height(&gen), first_try - 1);

        let block = next_citing(&mut gen, &[withdraw.clone()], &enough.0.fat_ptr);
        load(&mut tf, &mut blocks, block);
        tf.push_instr_expect_pow_chain_length(first_try as usize + 1, 0);
        return tf.write_to_bytes();
    }

    let block = gen.next_block(&miner);
    load(&mut tf, &mut blocks, block);
    assert_eq!(height(&gen), first_try - 1);

    // Stalled: no block on the chain has cited a TFC.
    tf.push_instr_load_pow(&gen.clone().next_block_with_txs(&miner, &[withdraw.clone()]), SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason(REFUSAL, 0);

    // The tip cites a TFC finalizing the block just below `required`.
    let just_short = finalizing(&mut tf, &blocks, pos_h, fat_ptr, required - 1);
    let block = next_citing(&mut gen, &[], &just_short.0.fat_ptr);
    load(&mut tf, &mut blocks, block);
    tf.push_instr_load_pow(&next_citing(&mut gen.clone(), &[withdraw.clone()], &just_short.0.fat_ptr), SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason(REFUSAL, 0);

    let enough = finalizing(&mut tf, &blocks, pos_h, fat_ptr, required);
    let block = next_citing(&mut gen, &[], &enough.0.fat_ptr);
    load(&mut tf, &mut blocks, block);
    let block = next_citing(&mut gen, &[withdraw.clone()], &enough.0.fat_ptr);
    load(&mut tf, &mut blocks, block);
    assert_eq!(height(&gen), first_try + 2);
    tf.push_instr_expect_pow_chain_length(first_try as usize + 3, 0);

    tf.write_to_bytes()
}

/// A conversion of `amount_zats` of finalizer `bank`'s rewards into the bond `bond`, after `last`, the
/// finalizer's last conversion.
fn convert_reward(upgrade: NetworkUpgrade, bank: &[u8], bond: &[u8], amount_zats: u64, last: Option<&Arc<Transaction>>) -> Arc<Transaction> {
    use zcash_primitives::{bft::{sign_finalizer_reward_conversion, BondSalt}, transaction::StakingAction};
    let this_finalizer = fixture_finalizer(bank).identity(&test_chain_id());
    let key = fixture_hot_secret(bank, 0);
    let last_conversion = last.map_or(TxId::NULL, |last| TxId::from(last.hash()));
    signed_staking_tx(upgrade, bond, 0, |unique_pubkey, signature| StakingAction::ConvertFinalizerReward {
        unique_pubkey,
        signature,
        bond_salt: BondSalt([0; 32]), tag: zcash_primitives::bft::BondTag([0; 32]),
        this_finalizer,
        amount_zats,
        last_conversion,
        finalizer_signature: sign_finalizer_reward_conversion(&key, &test_chain_id(), this_finalizer, &unique_pubkey, amount_zats, last_conversion)
            .expect("a hot key signs"),
    })
}

/// S2. Each branch has its own current bond transaction, target, and finalizer rewards.
/// Two draws can exhaust the parent balance. No draw can spend this block's pay.
#[test]
fn crosslink_staking_actions_follow_their_branch() {

    set_test_name(function_name!());
    let staking = short_staking(&HARNESS_PARAMETERS);
    let params = zcash_primitives::bft::ZcashCrosslinkParameters { staking, ..HARNESS_PARAMETERS };
    let network = regtest_network(&params);
    let mut tf = TF::new(&params);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut right = BlockGen::init_at_genesis_plus_1(network.clone(), BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&right.tip, 0);
    let height = |g: &BlockGen| g.tip.coinbase_height().unwrap().0;
    let coin = bond_coins(&mut tf, &mut right, 1)[0];
    while height(&right) + 1 < staking.period {
        tf.push_instr_load_pow(&right.next_block(&miner), 0);
    }
    let upgrade = right.next_upgrade();
    let finalizer = |seed: &[u8]| fixture_finalizer(seed);
    let (a, b, c) = (finalizer(b"A"), finalizer(b"B"), finalizer(b"C"));
    const BOND: &[u8] = b"fork-bond";
    let redelegate = |from, to, prior: &Arc<Transaction>| staking_tx_redelegate(upgrade, BOND, from, to, prior);
    let unbond = |prior: &Arc<Transaction>| staking_tx_unbond(upgrade, BOND, prior);
    let create = staking_tx_create_bond_funded(&right, BOND, a, 100_000_000, &coin);
    tf.push_instr_load_pow_rejected(&right.clone().next_block_with_txs(&miner, &[create.clone(), unbond(&create)]), "staking action delay");
    let first = redelegate(a, b, &create);
    tf.push_instr_load_pow(&right.next_block_with_txs(&miner, &[create, first.clone()]), 0);
    let bank = {
        let mut model = PayoutModel::new(&network, &[(bond_key_of(BOND), 100_000_000, a.identity(&test_chain_id()).0)]);
        model.redelegate(bond_key_of(BOND), b.identity(&test_chain_id()).0);
        model.pay_split(pos_issuance(&network, staking.period));
        model.bank(b.identity(&test_chain_id()).0)
    };
    // From the description alone: B, the only finalizer, takes the whole commission, rounded.
    assert!(bank.abs_diff(pos_issuance(&network, staking.period) / 10) <= 1, "{bank}");
    tf.push_instr_expect_finalizer_bank(b.identity(&test_chain_id()).0, bank, 0);

    let mut left = right.clone();
    let draw = |name: &[u8], amount, last| convert_reward(upgrade, b"B", name, amount, last);
    let one = draw(b"first", 7, None);
    let two = draw(b"second", bank - 7, Some(&one));
    let reject = |tf: &mut TF, g: &BlockGen, txs: &[Arc<Transaction>], why: &str| {
        tf.push_instr_load_pow_rejected(&g.clone().next_block_with_txs(&miner, txs), why);
    };
    reject(&mut tf, &left, &[one.clone(), draw(b"second", bank - 7, None)], "the finalizer's last conversion");
    reject(&mut tf, &left, &[one.clone(), draw(b"second", bank - 6, Some(&one))], "cannot cover conversion");
    reject(&mut tf, &left, &[one.clone(), draw(b"first", 8, Some(&one))], "duplicate bond");
    let second = redelegate(b, c, &first);
    tf.push_instr_load_pow(&left.next_block_with_txs(&miner, &[second.clone(), one, two]), 0);

    // The move from B spends a stale transaction here. Even a fresh txid
    // cannot authorize it with the wrong source. On the sibling it works.
    let sibling = redelegate(b, a, &first);
    reject(&mut tf, &left, &[sibling.clone()], "current txid");
    reject(&mut tf, &left, &[redelegate(b, a, &second)], "current target");
    let back = redelegate(c, b, &second);
    let again = redelegate(b, c, &back);
    tf.push_instr_load_pow(&left.next_block_with_txs(&miner, &[back, again]), 0);
    while height(&left) % staking.period < staking.day_window {
        tf.push_instr_load_pow(&left.next_block(&miner), 0);
    }
    tf.push_instr_load_pow(&left.next_block_with_txs(&miner, &[convert_reward(upgrade, b"C", b"outside-day", 1, None)]), 0);
    tf.push_instr_load_pow(&right.next_block_with_txs(&miner, &[sibling.clone()]), 0);
    tf.push_instr_expect_pow_tip(&left.tip.hash(), 0);
    tf.push_instr_expect_staking_replay_matches(0);

    // Overtaking removes all three conversions. Redelegating a mature bond
    // does not restart the delay, even immediately before unbonding.
    while height(&right) + 1 < 2 * staking.period {
        tf.push_instr_load_pow(&right.next_block(&miner), 0);
    }
    let moved = redelegate(a, c, &sibling);
    tf.push_instr_load_pow(&right.next_block_with_txs(&miner, &[moved.clone(), unbond(&moved)]), 0);
    tf.push_instr_expect_pow_tip(&right.tip.hash(), 0);
    tf.push_instr_expect_bond(bond_key_of(b"first"), TF_BOND_ABSENT, TEST_STAKE_IGNORED, 0);
    tf.push_instr_expect_staking_replay_matches(0);
    test_bytes(tf.write_to_bytes());
}

/// The slash window includes the first block's ending state and every
/// redelegate away in its interior, including visits lasting less than a block.
#[test]
fn crosslink_staking_burns_precede_actions() {

    set_test_name(function_name!());
    // Regtest subsidy reaches zero before TOML's first allowed activation
    // on the seven-day calendar (24,192). Supply the rule directly for this short staking calendar.
    let staking = zcash_primitives::bft::StakingParameters { period: 14, day_window: 3, action_delay: 4 };
    let activation = 3 * staking.period;
    let params = zcash_primitives::bft::ZcashCrosslinkParameters { staking, ..HARNESS_PARAMETERS };
    let start = activation - staking.slash_analysis_window();
    let bad = fixture_finalizer(b"terminated");
    let safe = fixture_finalizer(b"survives");
    let network = regtest_network(&params);
    let mut tf = TF::new(&params);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let until = |tf: &mut TF, g: &mut BlockGen, n: u32| {
        while g.tip.coinbase_height().unwrap().0 + 1 < n {
            tf.push_instr_load_pow(&g.next_block(&miner), 0);
        }
        assert_eq!(g.tip.coinbase_height().unwrap().0 + 1, n);
    };
    let seeds: [&[u8]; 5] = [b"edge", b"inside", b"visit", b"unbond", b"active"];
    let mut coins = bond_coins(&mut tf, &mut gen, seeds.len() + 1);
    let last = coins.pop().unwrap();
    until(&mut tf, &mut gen, activation - 2 * staking.period);
    let upgrade = gen.next_upgrade();
    let bonds = seeds.into_iter().zip(&coins).map(|(seed, coin)| {
        let target = if seed == b"visit" { safe } else { bad };
        staking_tx_create_bond_funded(&gen, seed, target, 10_000_000, coin)
    }).collect::<Vec<_>>();
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &bonds), 0);

    until(&mut tf, &mut gen, start);
    let [edge, inside, visit, unbond, active] = <[_; 5]>::try_from(bonds).expect("one bond for each seed");
    let leave = |seed, prior| staking_tx_redelegate(upgrade, seed, bad, safe, prior);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[leave(b"edge", &edge)]), 0);
    let arrive = staking_tx_redelegate(upgrade, b"visit", safe, bad, &visit);
    let depart = leave(b"visit", &arrive);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[leave(b"inside", &inside), arrive.clone(), depart]), 0);
    until(&mut tf, &mut gen, activation - staking.period);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[staking_tx_unbond(upgrade, b"unbond", &unbond)]), 0);
    until(&mut tf, &mut gen, activation);
    tf.push_instr_expect_finalizer_bank(bad.identity(&test_chain_id()).0, 0, SHOULD_FAIL);
    tf.push_instr_load_pow_rejected(&gen.clone().next_block_with_txs(&miner, &[leave(b"active", &active)]), "of a bond that does not exist");
    // The old balance burned before the first transaction. A new bond's
    // commission arrives after every transaction in the activation block.
    let new = staking_tx_create_bond_funded(&gen, b"new", bad, 100_000_000, &last);
    let draw = convert_reward(upgrade, b"terminated", b"draw", 1, None);
    tf.push_instr_load_pow_rejected(
        &gen.clone().next_block_with_txs(&miner, &[new.clone(), draw.clone()]),
        "reward bank 0 cannot cover conversion",
    );
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[new]), 0);
    for seed in seeds {
        let status = if seed == b"edge" { TF_BOND_ACTIVE } else { TF_BOND_ABSENT };
        tf.push_instr_expect_bond(bond_key_of(seed), status, TEST_STAKE_IGNORED, 0);
    }
    tf.push_instr_expect_bond(bond_key_of(b"new"), TF_BOND_ACTIVE, TEST_STAKE_IGNORED, 0);
    tf.push_instr_expect_finalizer_bank(bad.identity(&test_chain_id()).0, 0, SHOULD_FAIL);
    tf.push_instr_expect_staking_replay_matches(0);
    // The very same signed conversion can spend the credit in the next block.
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[draw]), 0);
    tf.push_instr_expect_bond(bond_key_of(b"draw"), TF_BOND_ACTIVE, TEST_STAKE_IGNORED, 0);
    tf.push_instr_expect_staking_replay_matches(0);
    *zebrad::crosslink::TEST_INSTR_BYTES.lock().unwrap() = tf.write_to_bytes();
    start_with_slashfork(Some(zebra_chain::parameters::SlashForkConfig {
        pow_activation_height: BlockHeight64(u64::from(activation)),
        bft_certificate_height: BftHeight64(1),
        terminated_finalizers: vec![bad.identity(&test_chain_id())],
    }));
}

/// A test can mine to a key it holds and spend the coinbase with a fee: first a plain transparent
/// spend, then a bond creation funded by a shielded coinbase. Each passes the mempool's ZIP-317
/// rules, and the block that mines it credits the fee to its coinbase (NU6 onward requires coinbase
/// outputs to equal the subsidy, less the staking share, plus the fees exactly), so the node
/// accepts the block and drops the transaction from its mempool.
#[test]
fn crosslink_spend_matured_coinbase_with_a_fee() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    while gen.mature_coinbase_for(&key).is_none() {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }

    let spend = transparent_spend(gen.next_upgrade(), &key, gen.mature_coinbase_for(&key).expect("matured above"));
    tf.push_instr_submit_tx(&spend, 0);
    tf.push_instr_expect_mempool_contains(&spend, 0);

    let block = gen.next_block_with_txs(&miner, &[spend.clone()]);
    tf.push_instr_load_pow(&block, 0);
    tf.push_instr_expect_mempool_absent(&spend, 0);

    let coin = bond_coins(&mut tf, &mut gen, 1)[0];
    load_until_staking_day(&mut tf, &mut gen, &miner);
    let target = fixture_finalizer(b"staking-target");
    let bond_seed = b"funded-bond";
    let bond = staking_tx_create_bond_funded(
        &gen,
        bond_seed,
        target,
        100_000_000,
        &coin,
    );
    tf.push_instr_submit_tx(&bond, 0);
    tf.push_instr_expect_mempool_contains(&bond, 0);

    let block = gen.next_block_with_txs(&miner, &[bond.clone()]);
    tf.push_instr_load_pow(&block, 0);
    tf.push_instr_expect_mempool_absent(&bond, 0);
    // Stakers are paid every block, so the bond's amount moves on from the one bonded; the block
    // being accepted is what shows the value balanced.
    let bond_key = bond_key_of(bond_seed);
    tf.push_instr_expect_bond(bond_key, TF_BOND_ACTIVE, TEST_STAKE_IGNORED, 0);

    test_bytes(tf.write_to_bytes());
}

/// The staking state a scenario's blocks act on, in the node's share pool: the scenario's own
/// bonds, created and redelegated as its description says, and each block's PoS issuance paid,
/// so the scenarios check the node's wiring (which blocks pay, which bonds take part, the roster,
/// the value pools) against a pool driven by the description alone. The pool's arithmetic is
/// checked against exact rules in `bond-accel`'s tests.
struct PayoutModel {
    pool: zebra_state::staking_pool::StakingPool,
    /// The bonds the scenario made, in order, by key.
    bonds: Vec<zcash_primitives::bft::BondKey>,
}

impl PayoutModel {
    /// The pool of `network`, whose roster cap it takes, holding `bonds` (key, amount, target).
    fn new(network: &Network, bonds: &[(zcash_primitives::bft::BondKey, u64, [u8; 32])]) -> Self {
        let pool = zebra_state::staking_pool::StakingPool::with_keys(
            zebra_state::staking_pool::staking_pool_policy(network),
            zebra_state::staking_pool::staking_pool_options(),
        );
        let mut model = PayoutModel { pool, bonds: Vec::new() };
        for &(key, amount, target) in bonds {
            model.create(key, amount, target);
        }
        model
    }

    fn create(&mut self, key: zcash_primitives::bft::BondKey, amount: u64, target: [u8; 32]) {
        self.pool.create(key, amount, PubKeyID(target));
        self.bonds.push(key);
    }

    fn redelegate(&mut self, key: zcash_primitives::bft::BondKey, to: [u8; 32]) {
        self.pool.redelegate(key, PubKeyID(to));
    }

    /// What the bond `key` holds.
    fn value(&self, key: zcash_primitives::bft::BondKey) -> u64 {
        self.pool.value(key)
    }

    fn bank(&self, finalizer: [u8; 32]) -> u64 {
        self.pool.bank(PubKeyID(finalizer))
    }

    /// Pays one block's staking issuance: a tenth, rounded down, to the roster's banks by stake,
    /// the rest to every bond and roster bank by worth.
    fn pay_split(&mut self, issuance: u64) {
        self.pool.pay(issuance);
    }

    fn expect(&self, tf: &mut TF) {
        for &key in &self.bonds {
            tf.push_instr_expect_bond(key, TF_BOND_ACTIVE, self.value(key), 0);
        }
        for (finalizer, _) in self.pool.stakes() {
            tf.push_instr_expect_finalizer_bank(finalizer.0, self.bank(finalizer.0), 0);
        }
        let pools = self.pool.pool_values();
        tf.push_instr_expect_pool_totals(pools.delegated, pools.unbonding, pools.banks, 0);
    }
}

/// The staking issuance of the block at `height`.
fn pos_issuance(network: &Network, height: u32) -> u64 {
    use zebra_chain::parameters::subsidy::{block_subsidy, pos_subsidy};

    let height = zebra_chain::block::Height(height);
    let subsidy = block_subsidy(height, network).expect("a regtest height has a subsidy");
    u64::from(pos_subsidy(height, network, subsidy).expect("the staking share is a valid amount"))
}

/// Tied stakes, where neither pool divides evenly: seven tied bonds share the bond pool, and only
/// the four largest finalizer keys, which win the roster's ties, share the commission. Three
/// would divide the regtest commission exactly. Every bond, bank and pool total is the share
/// pool's, whatever the rounding leaves to no holder.
#[test]
fn crosslink_reward_rounding_with_tied_stakes() {
    set_test_name(function_name!());
    const SEATS: usize = 4;
    let params = zcash_primitives::bft::ZcashCrosslinkParameters { active_roster_max_n: SEATS, ..HARNESS_PARAMETERS };
    let network = regtest_network(&params);
    let mut tf = TF::new(&params);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network.clone(), BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let coins = bond_coins(&mut tf, &mut gen, 7);
    let mut model = PayoutModel::new(&network, &[]);
    let bonds = coins.iter().enumerate().map(|(i, coin)| {
        let target = fixture_finalizer(format!("tie-finalizer-{i}").as_bytes());
        let tx = staking_tx_create_bond_funded(&gen, format!("tie-bond-{i}").as_bytes(), target, 10_000_000, coin);
        model.create(tx.staking_action().unwrap().bond_key().expect("a bond action"), 10_000_000, target.identity(&test_chain_id()).0);
        tx
    }).collect::<Vec<_>>();
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &bonds), 0);
    let issue = pos_issuance(&network, gen.tip.coinbase_height().unwrap().0);
    assert_ne!((issue - issue / 10) % 7, 0);
    assert_ne!((issue / 10) % SEATS as u64, 0);
    model.pay_split(issue);
    // From the description alone: the commission goes to exactly the four largest keys.
    let finalizers: Vec<[u8; 32]> = (0..7).map(|i| fixture_finalizer(format!("tie-finalizer-{i}").as_bytes()).identity(&test_chain_id()).0).collect();
    let mut largest = finalizers.clone();
    largest.sort_by(|a, b| b.cmp(a));
    largest.truncate(SEATS);
    for finalizer in &finalizers {
        assert_eq!(model.bank(*finalizer) > 0, largest.contains(finalizer), "only the {SEATS} largest keys earn commission");
    }
    model.expect(&mut tf);
    test_bytes(tf.write_to_bytes());
}

/// How a block's staking issuance is paid out. One more finalizer than the roster has seats has a
/// bond each, so the smallest is outside it. After the bond block and the next, every bond, every
/// bank and the pool totals are checked.
///
/// The finalizer outside the roster is what shows the split: its bond gets its share of nine tenths
/// like any other, and the roster always gets the full tenth. With every finalizer in the roster,
/// commission taken bond by bond would pay the same, rounding aside.
#[test]
fn crosslink_payout_splits_the_issuance_over_the_roster() {
    set_test_name(function_name!());
    const SEATS: usize = 12;
    let params = zcash_primitives::bft::ZcashCrosslinkParameters { active_roster_max_n: SEATS, ..HARNESS_PARAMETERS };
    let network = regtest_network(&params);
    let mut tf = TF::new(&params);

    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network.clone(), BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let coins = bond_coins(&mut tf, &mut gen, SEATS + 1);

    // Twelve bonds of 1 ZEC and one of 0.1 ZEC, each to its own finalizer.
    let mut model = PayoutModel::new(&network, &[]);
    let mut bonds = Vec::new();
    for (index, coin) in coins.iter().enumerate() {
        // Not a registered fixture, so no hot-key certificate follows its bond: the payout rules
        // read no hot key.
        let finalizer = zebrad::crosslink::test_format::test_finalizer_address(format!("payout-finalizer-{index}").as_bytes());
        let amount = if index == SEATS { 10_000_000 } else { 100_000_000 };
        let bond = staking_tx_create_bond_funded(
            &gen,
            format!("payout-bond-{index}").as_bytes(),
            finalizer,
            amount,
            coin,
        );
        model.create(bond.staking_action().expect("a staking transaction").bond_key().expect("a bond action"), amount, finalizer.identity(&test_chain_id()).0);
        bonds.push(bond);
    }
    for txs in [&bonds[..], &[]] {
        tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, txs), 0);
        model.pay_split(pos_issuance(&network, gen.tip.coinbase_height().expect("generated blocks have a height").0));
        // From the description alone: the 0.1 ZEC finalizer is outside the roster and earns no
        // commission; the twelve inside all do.
        for index in 0..=SEATS {
            let finalizer = zebrad::crosslink::test_format::test_finalizer_address(format!("payout-finalizer-{index}").as_bytes()).identity(&test_chain_id()).0;
            assert_eq!(model.bank(finalizer) > 0, index != SEATS, "payout-finalizer-{index}");
        }
        model.expect(&mut tf);
    }
    // The replay the wallet scanner uses agrees with the node.
    tf.push_instr_expect_staking_replay_matches(0);

    test_bytes(tf.write_to_bytes());
}

/// A new bond must be a power of 10 zats. One that is not is refused, and a power of 10 accepted in
/// its place.
#[test]
fn crosslink_new_bonds_must_be_a_power_of_10() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(regtest_network(&HARNESS_PARAMETERS), BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let coin = bond_coins(&mut tf, &mut gen, 1)[0];
    let target = fixture_finalizer(b"power-of-10-target");
    let bond = |gen: &BlockGen, amount: u64| {
        staking_tx_create_bond_funded(gen, b"power-of-10", target, amount, &coin)
    };

    let refused = bond(&gen, 50_000_000);
    tf.push_instr_load_pow_rejected(&gen.clone().next_block_with_txs(&miner, &[refused]), "power of 10");
    let accepted = bond(&gen, 100_000_000);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[accepted]), 0);
    tf.push_instr_expect_staking_replay_matches(0);

    test_bytes(tf.write_to_bytes());
}

/// How deep a reorganization the node follows.
const REORG_LIMIT: u32 = zebra_state::MAX_BLOCK_REORG_HEIGHT;

/// The height at which BFT starts under BFT_ROUNDS_PARAMETERS.
const BFT_ROUNDS_ACTIVATION: u32 = 10 + REORG_LIMIT + 1;

/// Crosslink parameters whose bootstrap a scenario can reach: the roster is the stakes at height
/// 10, and BFT starts at the first height more than the reorganization limit above it.
const BFT_ROUNDS_PARAMETERS: zcash_primitives::bft::ZcashCrosslinkParameters = zcash_primitives::bft::ZcashCrosslinkParameters {
    bootstrap: zcash_primitives::bft::BftBootstrap::FromChain { activation_height: 0, roster_offset: 10, finality_offset: BFT_ROUNDS_ACTIVATION },
    ..HARNESS_PARAMETERS
};

/// More than tenderlink's 250 ms send tick, so every ADVANCE_TIME by it runs exactly one tick.
const BFT_TICK_MILLIS: u64 = 251;

/// The node's tenderlink timeouts: milliseconds in round 0, and how many more each round adds.
const BFT_TIMEOUTS: tenderlink::engine::Timeouts = tenderlink::engine::runtime::DEFAULT_TIMEOUTS;
const BFT_PROPOSE_TIMEOUT_MILLIS: (u64, u64) = (BFT_TIMEOUTS.propose, BFT_TIMEOUTS.inc_propose);
const BFT_PREVOTE_TIMEOUT_MILLIS: (u64, u64) = (BFT_TIMEOUTS.prevote, BFT_TIMEOUTS.inc_prevote);
const BFT_PRECOMMIT_TIMEOUT_MILLIS: (u64, u64) = (BFT_TIMEOUTS.precommit, BFT_TIMEOUTS.inc_precommit);

/// One of the BFT_*_TIMEOUT_MILLIS in `round`.
fn bft_timeout_millis((base, per_round): (u64, u64), round: u32) -> u64 {
    let timeouts = tenderlink::engine::Timeouts { propose: base, inc_propose: per_round, ..BFT_TIMEOUTS };
    timeouts.at(0, round.into()).expect("a test round's timeout fits in a u64")
}

/// Bonds the node and three synthetic finalizers and loads blocks up to BFT activation, so the
/// node runs BFT from height 1 with those four. The synthetic finalizers, and the node's stake (a
/// small multiple of theirs, at most half the total, so no decision is the node's alone), are
/// picked so that the node proposes round r of height 1 exactly when `node_proposes[r]`. Which
/// member proposes follows from the stakes and keys alone, so it is known before the node runs.
fn bft_rounds_scene(tf: &mut TF, node_proposes: &[bool]) -> BftRoundsScene {
    bft_rounds_scene_loading_to(tf, node_proposes, BFT_ROUNDS_ACTIVATION)
}

/// As `bft_rounds_scene`, generating the same blocks up to BFT activation but loading those
/// above the bonds only up to `last_loaded`. The rest are in `pow` for the scenario to load.
fn bft_rounds_scene_loading_to(tf: &mut TF, node_proposes: &[bool], last_loaded: u32) -> BftRoundsScene {
    bft_rounds_with_params(tf, node_proposes, last_loaded, &BFT_ROUNDS_PARAMETERS)
}

fn bft_rounds_with_params(
    tf: &mut TF,
    node_proposes: &[bool],
    last_loaded: u32,
    params: &zcash_primitives::bft::ZcashCrosslinkParameters,
) -> BftRoundsScene {
    bft_rounds_scene_with(tf, node_proposes, last_loaded, params, &|_, _, _| Vec::new())
}

/// As `bft_rounds_scene_loading_to`, with the block at each height above the bonds carrying the
/// transactions `txs_at(height, upgrade, finalizers)` gives for it.
fn bft_rounds_scene_with_txs(
    tf: &mut TF,
    node_proposes: &[bool],
    last_loaded: u32,
    txs_at: &dyn Fn(u32, NetworkUpgrade, &[u16; 3]) -> Vec<Arc<Transaction>>,
) -> BftRoundsScene {
    bft_rounds_scene_with(tf, node_proposes, last_loaded, &BFT_ROUNDS_PARAMETERS, txs_at)
}

fn bft_rounds_scene_with(
    tf: &mut TF,
    node_proposes: &[bool],
    last_loaded: u32,
    params: &zcash_primitives::bft::ZcashCrosslinkParameters,
    txs_at: &dyn Fn(u32, NetworkUpgrade, &[u16; 3]) -> Vec<Arc<Transaction>>,
) -> BftRoundsScene {
    bft_rounds_scene_with_prefunded_coins(tf, node_proposes, last_loaded, params, txs_at, false)
}

const FROZEN_ROSTER_BONDS: usize = 8;

/// Optionally mine early, one-note coinbases for the frozen roster's late challenger.
fn bft_rounds_scene_with_prefunded_coins(
    tf: &mut TF,
    node_proposes: &[bool],
    last_loaded: u32,
    params: &zcash_primitives::bft::ZcashCrosslinkParameters,
    txs_at: &dyn Fn(u32, NetworkUpgrade, &[u16; 3]) -> Vec<Arc<Transaction>>,
    prefund_late_bonds: bool,
) -> BftRoundsScene {
    const STAKE: u64 = 10_000_000;
    let network = regtest_network(params);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);

    // Each member's stake is its base stake plus the one of RANK_STAKES for its place in identity
    // order, so members of one base stake keep the roster order their identities give them as
    // rewards accrue: issuance pays a rounding remainder of a few zats to one member, which would
    // otherwise reorder members of equal stake, and a certificate's signers must be in roster
    // order.
    const RANK_STAKES: [u64; 4] = [0, 10_000, 100_000, 1_000_000];
    let node = node_finalizer().identity(&test_chain_id());
    // Within the indices the harness connects by itself.
    let n = SYNTHETIC_FINALIZERS_MAX_N;
    let pub_keys: Vec<[u8; 32]> = (0..n).map(|k| synthetic_finalizer_identity(k.into())).collect();
    let staked = |node_stake: u64, finalizers: &[u16; 3]| -> Vec<([u8; 32], u64)> {
        let mut members: Vec<([u8; 32], u64)> = std::iter::once((node.0, node_stake))
            .chain(finalizers.iter().map(|&k| (pub_keys[usize::from(k)], STAKE)))
            .collect();
        let identities: Vec<[u8; 32]> = members.iter().map(|(identity, _)| *identity).collect();
        for (identity, stake) in &mut members {
            *stake += RANK_STAKES[identities.iter().filter(|other| *other < identity).count()];
        }
        members
    };
    let (node_stake, finalizers) = [1, 2, 3]
        .into_iter()
        .flat_map(|factor| {
            (0..n).flat_map(move |a| (a + 1..n).flat_map(move |b| (b + 1..n).map(move |c| (factor * STAKE, [a, b, c]))))
        })
        .find(|(node_stake, finalizers)| {
            let members = staked(*node_stake, finalizers);
            node_proposes.iter().enumerate().all(|(round, &is_node)| (bft_proposer(&members, params.active_roster_max_n, 1, round as u32) == Some(node.0)) == is_node)
        })
        .expect("some stakes and three synthetic finalizers put the proposer where asked");
    let member_pub_keys = staked(node_stake, &finalizers);

    let addresses = std::iter::once(node_finalizer())
        .chain(finalizers.iter().map(|&k| fixture_finalizer(synthetic_finalizer_seed(k.into()).as_bytes())));
    // A bond is a power of 10, so a member has a bond for each unit of each digit of its stake.
    let members: Vec<_> = addresses
        .zip(member_pub_keys.iter().map(|&(_, stake)| stake))
        .flat_map(|(finalizer, stake)| {
            (1..=8)
                .map(|exponent| 10u64.pow(exponent))
                .flat_map(move |power| (0..stake / power % 10).map(move |_| (finalizer, power)))
        })
        .collect();
    for _ in 0..3 {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }
    tf.push_instr_load_pow(&gen.next_coin_block(members.len()), 0);
    let bonds: Vec<Arc<Transaction>> = gen
        .ironwood
        .unspent()
        .iter()
        .zip(members)
        .enumerate()
        .map(|(i, (coin, (finalizer, amount)))| {
            staking_tx_create_bond_funded(&gen, format!("bft-rounds-bond-{i}").as_bytes(), finalizer, amount, coin)
        })
        .collect();
    let height = |gen: &BlockGen| gen.tip.coinbase_height().expect("generated blocks have a height").0;
    assert!(height(&gen) < 10, "the bonds land by the roster height");
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &bonds), 0);
    let mut pow = Vec::new();
    while height(&gen) < BFT_ROUNDS_ACTIVATION {
        let txs = txs_at(height(&gen) + 1, gen.next_upgrade(), &finalizers);
        let block = if prefund_late_bonds && pow.len() < FROZEN_ROSTER_BONDS {
            assert!(txs.is_empty());
            gen.next_coin_block(1)
        } else {
            gen.next_block_with_txs(&miner, &txs)
        };
        if height(&gen) <= last_loaded {
            tf.push_instr_load_pow(&block, 0);
        }
        pow.push(block);
    }
    let total_stake = member_pub_keys.iter().map(|&(_, stake)| stake).sum();
    let node_stake = member_pub_keys[0].1;
    BftRoundsScene { finalizers, node_stake, total_stake, member_pub_keys, active_roster_max_n: params.active_roster_max_n, pow, gen, miner }
}

/// What `bft_rounds_scene` built.
struct BftRoundsScene {
    finalizers: [u16; 3],
    node_stake: u64,
    total_stake: u64,
    /// The node first, then `finalizers` in order, as `bft_proposer` takes them.
    member_pub_keys: Vec<([u8; 32], u64)>,
    /// The roster cap the scene's network runs.
    active_roster_max_n: usize,
    /// The blocks loaded after the bonds, which include every height above the roster height.
    pow: Vec<Arc<Block>>,
    /// At the last block loaded, for scenarios that extend the chain.
    gen: BlockGen,
    miner: Address,
}

impl BftRoundsScene {
    /// The active roster, in roster order: whom a certificate's bits name.
    fn roster(&self) -> Vec<PubKeyID> {
        bft_roster(&self.member_pub_keys, self.active_roster_max_n)
    }

    /// The synthetic finalizer that proposes at `height` and `round`, or TF_BFT_THE_NODE.
    fn proposer(&self, height: u64, round: u32) -> u64 {
        let proposer = bft_proposer(&self.member_pub_keys, self.active_roster_max_n, height, round).expect("a roster has a proposer");
        match self.member_pub_keys.iter().position(|(pub_key, _)| *pub_key == proposer) {
            Some(0) => TF_BFT_THE_NODE,
            Some(i) => self.finalizers[i - 1].into(),
            None => unreachable!("the proposer is a member"),
        }
    }

    fn pow_at(&self, height: u32) -> &Arc<Block> {
        self.pow
            .iter()
            .find(|b| b.coinbase_height().map(|h| h.0) == Some(height))
            .expect("the scene loaded that height")
    }

    /// The BFT genesis the node decides at activation, finalizing the roster height.
    fn genesis(&self) -> TFC {
        let roster_height = BFT_ROUNDS_PARAMETERS.bootstrap.roster_height().unwrap();
        bft_proposal(&BFT_ROUNDS_PARAMETERS, 0, FatPointerToTFC::null(), 0, &self.tail_above(roster_height))
    }

    /// The sigma blocks above `snapshot`: the headers of a TFC finalizing it.
    fn tail_above(&self, snapshot: u32) -> Vec<Arc<Block>> {
        let sigma = BFT_ROUNDS_PARAMETERS.bc_confirmation_depth_sigma as u32;
        (snapshot + 1..=snapshot + sigma).map(|h| self.pow_at(h).clone()).collect()
    }

    /// A valid height-1 proposal, on the genesis, finalizing `snapshot`.
    fn height_1_proposal(&self, snapshot: u32) -> TFC {
        let parent = FatPointerToTFC::from_parts(self.genesis().blake3_hash(), BftHeight64(0), 0, Certificate::EMPTY);
        bft_proposal(&BFT_ROUNDS_PARAMETERS, 1, parent, 0, &self.tail_above(snapshot))
    }
}

/// VR3–4. Four finalizers, of one base stake apart from the scene's rank stakes, compete for two
/// seats. A newcomer's bonds on the same branch, more than any of them holds, must not change the
/// installed voters in the middle of height 1. A tie at the cap is zebra-state's
/// `a_tie_at_the_roster_cap_seats_the_larger_identity`.
#[test]
fn crosslink_voting_roster_frozen_while_pow_advances() {
    set_test_name(function_name!());
    let params = zcash_primitives::bft::ZcashCrosslinkParameters {
        active_roster_max_n: 2,
        ..BFT_ROUNDS_PARAMETERS
    };
    let mut tf = TF::new(&params);
    // The incumbent stakes accrue rewards until activation. Eight 1-ZEC bonds
    // put the newcomer above even the largest incumbent at the new PoW tip.
    let mut scene = bft_rounds_scene_with_prefunded_coins(
        &mut tf,
        &[],
        BFT_ROUNDS_ACTIVATION,
        &params,
        &|_, _, _| Vec::new(),
        true,
    );
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(1, 0, None, 0);

    // Advance PoW, not the BFT clock, until the next block can carry bonds.
    let staking = params.staking;
    assert!(staking.day_window > 0);
    while (scene.gen.tip.coinbase_height().unwrap().0 + 1) % staking.period >= staking.day_window {
        tf.push_instr_load_pow(&scene.gen.next_block(&scene.miner), 0);
    }
    let newcomer = fixture_finalizer(b"after-roster-cut");
    assert_eq!(scene.gen.ironwood.unspent().len(), FROZEN_ROSTER_BONDS);
    let bonds: Vec<_> = scene.gen.ironwood.unspent()
        .iter().enumerate().map(|(i, coin)| staking_tx_create_bond_funded(
            &scene.gen, format!("late-stake-{i}").as_bytes(), newcomer, 100_000_000, coin,
        )).collect();
    tf.push_instr_load_pow(&scene.gen.next_block_with_txs(&scene.miner, &bonds), 0);
    tf.push_instr_expect_pow_tip(&scene.gen.tip.hash(), 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(1, 0, None, 0);
    tf.push_instr_expect_pos_chain_length(1, 0);
    test_bytes(tf.write_to_bytes());
}

/// The node proposes at height 1, round 0; three synthetic finalizers prevote and precommit its
/// proposal, and it decides the height: the whole round through the node's own engine, with the
/// clock moved only by the test.
#[test]
fn crosslink_bft_round_decides_the_nodes_proposal() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let finalizers = bft_rounds_scene(&mut tf, &[true]).finalizers;

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_proposer(TF_BFT_THE_NODE, 1, 0, 0);
    tf.push_instr_expect_bft_step(1, 0, None, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(2, 1, 0, None, 0);

    for k in finalizers {
        tf.push_instr_bft_recv_vote(k, TF_BFT_FOR_NODE_PROPOSAL, 1, 0, &[0; 32], 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(1, 0, Some(BftStep::Precommit), 0);
    tf.push_instr_expect_bft_vote_for_own_proposal(0, 1, 0, 0);
    tf.push_instr_expect_bft_vote_for_own_proposal(1, 1, 0, 0);

    for k in finalizers {
        tf.push_instr_bft_recv_vote(k, TF_BFT_FOR_NODE_PROPOSAL | TF_BFT_PRECOMMIT, 1, 0, &[0; 32], 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(2, 0, None, 0);
    tf.push_instr_expect_pos_chain_length(2, 0);

    test_bytes(tf.write_to_bytes());
}

/// #422: a node syncing from empty, behind a peer that holds decided BFT heights, runs
/// tenderlink from the head of what it fetched, not from height 1.
///
/// The peer answers the node's first BFT_REQ while PoW is still below the finality height. Those
/// decisions wait for the BFT genesis, which the node derives only at that height, and the peer has
/// nothing more to send, so no BFT answer arrives for longer than the catch-up evidence lasts
/// (`BFT_EVIDENCE_WINDOW`). Then PoW reaches it, the node decides the genesis, and the
/// fetched decisions are stored. A live tenderlink would otherwise re-decide every stored height
/// from its peers' rounds, which on the featurenet took hours.
///
/// The node still starts tenderlink at height 1 when PoW reaches activation, since the peer's
/// answer no longer counts as evidence; tenderlink then takes the stored decisions as decided.
#[test]
fn crosslink_bft_fresh_node_behind_its_peers_runs_tenderlink_from_the_fetched_head() {
    set_test_name(function_name!());
    test_bytes(fresh_node_behind_its_peers_scene(30_000));
}

/// As crosslink_bft_fresh_node_behind_its_peers_runs_tenderlink_from_the_fetched_head, but PoW
/// reaches activation while the peer's answer is still recent catch-up evidence, as it did on
/// loopback in 37910f1f's live run. Shows the scene's checks can pass, so the test above fails
/// only for the evidence running out.
#[test]
fn crosslink_bft_fresh_node_behind_its_peers_runs_tenderlink_from_the_fetched_head_control() {
    set_test_name(function_name!());
    test_bytes(fresh_node_behind_its_peers_scene(1_000));
}

/// The scene for crosslink_bft_fresh_node_behind_its_peers_runs_tenderlink_from_the_fetched_head,
/// with PoW reaching activation `lapse_millis` after the peer's answer.
fn fresh_node_behind_its_peers_scene(lapse_millis: u64) -> Vec<u8> {
    /// Decided heights the peer holds above the genesis.
    const DECIDED: u64 = 20;
    /// The last PoW height loaded before the fetch: below activation, above every snapshot's tail.
    const BEFORE_ACTIVATION: u32 = BFT_ROUNDS_ACTIVATION - 11;
    const PEER: u64 = 7;
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene_loading_to(&mut tf, &[false], BEFORE_ACTIVATION);
    assert!(
        3 * (scene.total_stake - scene.node_stake) >= 2 * scene.total_stake,
        "the synthetic finalizers decide without the node",
    );

    // Each finalizes the block after its parent's snapshot, starting above the genesis's.
    let decided = bft_rounds_decisions(&scene, 21, DECIDED);
    assert!(20 + DECIDED as u32 + BFT_ROUNDS_PARAMETERS.bc_confirmation_depth_sigma as u32 <= BEFORE_ACTIVATION);

    // The peer says it holds the genesis and DECIDED heights above it, then answers the BFT_REQ
    // that makes the node send.
    use zebra_state::new_network::bft_sync;
    // The node's clock follows real time until a test first moves it. Taking it over here means
    // the answer ages by `lapse_millis` alone, however long the harness takes.
    tf.push_instr_advance_time(1, 0);
    tf.push_instr_recv_stp_packet(&bft_sync::bft_status_packet(DECIDED + 1), PEER, 0);
    let answer = bft_sync::bft_decisions_packet(decided.iter().map(|(height, block, fat_ptr)| (BftHeight64(*height), block, fat_ptr)));
    tf.push_instr_recv_stp_packet(&answer, PEER, 0);
    tf.push_instr_expect_pos_chain_length(0, 0);
    tf.push_instr_advance_time(lapse_millis, 0);
    for block in scene.pow.iter().filter(|block| block.coinbase_height().is_some_and(|h| h.0 > BEFORE_ACTIVATION)) {
        tf.push_instr_load_pow(block, 0);
    }

    // The decisions are stored on the sync loop's passes after the genesis: a tick, settled.
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_pos_chain_length(DECIDED as usize + 1, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(DECIDED + 1, 0, None, 0);

    tf.write_to_bytes()
}

/// A decided BFT height as a scene builds it: the height, the block and its certificate.
type SceneDecision = (u64, TFC, FatPointerToTFC);

/// `n` heights from 1 decided on the scene's chain by its three synthetic finalizers: height `h`
/// finalizes block `first_snapshot + h - 1`, proposed in round 0 by that round's proposer and
/// certified by the three. The node votes in none of them.
/// The certificate the scene's three synthetic finalizers make for `block` at `height`, round 0:
/// their precommits, listed in roster order (by stake and then key, both descending; the three
/// have the same stake).
fn scene_certificate(scene: &BftRoundsScene, block: &TFC, height: u64) -> FatPointerToTFC {
    let mut signers: Vec<u64> = scene.finalizers.iter().map(|&k| u64::from(k)).collect();
    signers.sort_by_key(|&k| std::cmp::Reverse(synthetic_finalizer_identity(k)));
    let seeds: Vec<String> = signers.iter().map(|&k| synthetic_finalizer_seed(k)).collect();
    let seeds: Vec<&[u8]> = seeds.iter().map(|seed| seed.as_bytes()).collect();
    signed_fat_pointer(block, height, 0, &scene.roster(), &seeds, &VoteNamespace::NIL)
}

fn bft_rounds_decisions(scene: &BftRoundsScene, first_snapshot: u32, n: u64) -> Vec<SceneDecision> {
    let mut parent = FatPointerToTFC::from_parts(scene.genesis().blake3_hash(), BftHeight64(0), 0, Certificate::EMPTY);
    let mut decided = Vec::new();
    for height in 1..=n {
        let snapshot = first_snapshot + u32::try_from(height - 1).expect("a small height");
        let block = bft_proposal(&BFT_ROUNDS_PARAMETERS, height as u32, parent.clone(), 0, &scene.tail_above(snapshot));
        let fat_ptr = scene_certificate(scene, &block, height);
        parent = fat_ptr.clone();
        decided.push((height, block, fat_ptr));
    }
    decided
}

/// NewNet must parse the whole signed decision message before applying its first
/// height. The synthetic peers exercise the production receive loop; the scene
/// does not measure transport authentication or socket delivery.
#[test]
fn crosslink_malformed_decided_chain_message_keeps_the_applied_tip() {
    set_test_name(function_name!());
    use zebra_state::new_network::bft_sync;

    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let genesis = scene.genesis().blake3_hash();
    tf.push_instr_expect_pos_chain_tip(1, genesis, 0);
    let decisions = bft_rounds_decisions(&scene, 20, 2);
    let packet = bft_sync::bft_decisions_packet(decisions.iter()
        .map(|(height, block, pointer)| (BftHeight64(*height), block, pointer)));
    let mut trailing = packet.clone();
    trailing.push(0);
    let truncated = packet[..packet.len() - 1].to_vec();

    for (peer, malformed) in [(7, trailing), (8, truncated)] {
        tf.push_instr_recv_stp_packet(&malformed, peer, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason("Malformed BFT_DECISIONS", 0);
        tf.push_instr_expect_pos_chain_tip(1, genesis, 0);
        tf.push_instr_expect_bft_dropped(false, None, 0);
    }

    // A separate peer sends the complete packet without a preceding request.
    // Both consecutive heights are admissible in order, starting at our next.
    tf.push_instr_recv_stp_packet(&packet, 9, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let second = decisions[1].1.blake3_hash();
    tf.push_instr_expect_pos_chain_tip(3, second, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_restart(true);
    tf.push_instr_expect_pos_chain_tip(3, second, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_node_alive(0);
    test_bytes(tf.write_to_bytes());
}

/// Loads `decision` as an import does: checked and stored by the node, while tenderlink runs.
fn push_scene_decision(tf: &mut TF, (_, block, fat_ptr): &SceneDecision, flags: u32) {
    let data = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block: block.clone(), fat_ptr: fat_ptr.clone() });
    tf.push_instr_load_pos(&data, flags);
}

/// #469: a node importing a chain prefix with its finalizer key signs nothing at the heights the
/// file decides. The node would propose 1.0; the file decides height 1 as an import, a little
/// after BFT reaches it. Read the way `import-chain` reads it, the file holds tenderlink back until the
/// decided chain passes its last TFC, so the node never proposes a value of its own that races
/// the file's.
#[test]
fn crosslink_chain_prefix_import_signs_nothing_at_the_heights_it_loads() {
    import_signing_floor_scene(function_name!(), true);
}

/// As crosslink_chain_prefix_import_signs_nothing_at_the_heights_it_loads, but the file is run
/// without `import-chain`'s hold. The node proposes 1.0 before the file's TFC arrives, which shows
/// the scene reaches the race the hold prevents.
#[test]
fn crosslink_chain_prefix_import_signs_nothing_at_the_heights_it_loads_control() {
    import_signing_floor_scene(function_name!(), false);
}

fn import_signing_floor_scene(test_name: &'static str, held: bool) {
    set_test_name(test_name);
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[true]);
    let decided = bft_rounds_decisions(&scene, 20, 1);

    // BFT reaches height 1, where the node proposes round 0, before the file's TFC loads. Held,
    // Tenderlink does not start below the file's last TFC at all; without the hold it runs and proposes.
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    if !held {
        tf.push_instr_expect_bft_proposer(TF_BFT_THE_NODE, 1, 0, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    if held {
        // Not running, tenderlink has signed nothing at 1.0 before the file's TFC arrives.
        tf.push_instr_expect_bft_restores(1, Some(true), 0);
    } else {
        // Any proposal of the node's at 1.0: signing it goes through the signing image, as every vote does.
        tf.push_instr_expect_bft_sent(2, 1, 0, None, 0);
    }

    push_scene_decision(&mut tf, &decided[0], 0);
    tf.push_instr_expect_pos_chain_length(2, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    // Above the file's last TFC, tenderlink starts.
    tf.push_instr_expect_bft_step(2, 0, None, 0);
    // Everything the node sent is still on record at 2.0. Held, it sent no proposal at 1.0; the
    // control's proposal there still counts, so this check sees what was sent below the floor.
    tf.push_instr_expect_bft_sent(2, 1, 0, None, if held { SHOULD_FAIL } else { 0 });
    tf.push_instr_expect_node_alive(0);

    let bytes = tf.write_to_bytes();
    if held {
        let dir = tempfile::Builder::new().prefix("crosslink-import-floor-").tempdir().unwrap();
        let path = dir.path().join("prefix.zeccltf");
        std::fs::write(&path, &bytes).unwrap();
        let import = zebrad::crosslink::chain_prefix::ChainImport::read(path, false, None, false).expect("the scene reads as an import");
        assert_eq!(import.last_tfc, Some(BftHeight(1)), "the file's last TFC");
        zebrad::crosslink::chain_prefix::hold_signing_for(&import);
    }
    *zebrad::crosslink::TEST_READ_OPTIONS.lock().unwrap() = zebrad::crosslink::test_format::ReadOptions { trusted_before: 0, race: false, importing_prefix: true, ..zebrad::crosslink::test_format::ReadOptions::UNTRUSTED };
    test_bytes(bytes);
}

/// #422: a tenderlink in the middle of a round takes the heights the node stores as decided. The
/// node has the proposal for 1.0 and the three synthetic finalizers' prevotes, so it has
/// precommitted it; then heights 1 to 3 arrive decided, as an import, height 1 with that value.
/// Tenderlink moves to height 4 on its next tick instead of waiting for consensus on each.
#[test]
fn crosslink_bft_engine_mid_round_takes_the_heights_the_node_stores_as_decided() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    let proposer = u16::try_from(scene.proposer(1, 0)).expect("the node does not propose 1.0");
    let decided = bft_rounds_decisions(&scene, 20, 3);
    let value = bft_proposal_value(&decided[0].1);
    let id = bft_value_id(&value);

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_bft_recv_proposal(proposer, 1, 0, -1, 0, &value, 0);
    for k in scene.finalizers {
        tf.push_instr_bft_recv_vote(k, 0, 1, 0, &id, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(1, 0, Some(BftStep::Precommit), 0);

    for decision in &decided {
        push_scene_decision(&mut tf, decision, 0);
    }
    tf.push_instr_expect_pos_chain_length(4, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(4, 0, None, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);

    test_bytes(tf.write_to_bytes());
}

/// Complete one live precommit obligation through the historical NewNet path.
/// The synthetic finalizers withhold their live decision frame. A historical
/// response missing that first height cannot skip it; the complete response can
/// finish it and advance the host and engine together.
#[test]
fn crosslink_live_precommit_is_completed_by_historical_peer_decisions() {
    set_test_name(function_name!());
    use zebra_state::new_network::bft_sync;

    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    let proposer = u16::try_from(scene.proposer(1, 0)).expect("the node does not propose 1.0");
    let decided = bft_rounds_decisions(&scene, 20, 3);
    let value = bft_proposal_value(&decided[0].1);
    let id = bft_value_id(&value);

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_bft_recv_proposal(proposer, 1, 0, -1, 0, &value, 0);
    for finalizer in scene.finalizers {
        tf.push_instr_bft_recv_vote(finalizer, 0, 1, 0, &id, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(1, 0, Some(BftStep::Precommit), 0);
    tf.push_instr_expect_bft_sent(1, 1, 0, Some(&id), 0);
    for _ in 0..2 {
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    }
    tf.push_instr_expect_bft_step(1, 0, Some(BftStep::Precommit), 0);
    let genesis = scene.genesis().blake3_hash();
    tf.push_instr_expect_pos_chain_tip(1, genesis, 0);

    // Without a prior request, heights beyond the next are discarded. The
    // later certificate alone does not replace the still missing height 1.
    let missing_first = bft_sync::bft_decisions_packet(decided[1..].iter()
        .map(|(height, block, pointer)| (BftHeight64(*height), block, pointer)));
    tf.push_instr_recv_stp_packet(&missing_first, 7, 0);
    tf.push_instr_expect_pos_chain_tip(1, genesis, 0);
    tf.push_instr_expect_bft_step(1, 0, Some(BftStep::Precommit), 0);

    let complete = bft_sync::bft_decisions_packet(decided.iter()
        .map(|(height, block, pointer)| (BftHeight64(*height), block, pointer)));
    tf.push_instr_recv_stp_packet(&complete, 8, 0);
    let tip = decided[2].1.blake3_hash();
    tf.push_instr_expect_pos_chain_tip(4, tip, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(4, 0, None, 0);
    // Replay cannot revive the old live obligation or move the applied tip.
    tf.push_instr_recv_stp_packet(&complete, 8, 0);
    tf.push_instr_expect_pos_chain_tip(4, tip, 0);
    tf.push_instr_expect_bft_step(4, 0, None, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_restart(true);
    tf.push_instr_expect_pos_chain_tip(4, tip, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(4, 0, None, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_node_alive(0);
    test_bytes(tf.write_to_bytes());
}

#[test]
#[cfg_attr(windows, ignore = "gives each node its own address with network_bind_ip, which only Linux supports")]
fn crosslink_native_archive_repairs_a_lagging_node() {
    set_test_name(function_name!());
    native_repair::run();
}

/// Fetch three archived decisions, then decide the next height through live
/// Tenderlink input and restore the resulting prefix after an abrupt restart.
#[test]
#[cfg_attr(windows, ignore = "gives each node its own address with network_bind_ip, which only Linux supports")]
fn crosslink_native_archive_hands_over_to_live_round() {
    set_test_name(function_name!());
    native_repair::run_handover();
}

/// Feed the live proposal and all three precommits over one authenticated STP session.
#[test]
#[cfg_attr(windows, ignore = "gives each node its own address with network_bind_ip, which only Linux supports")]
fn crosslink_native_archive_hands_over_to_live_wire() {
    set_test_name(function_name!());
    native_repair::run_wire_handover();
}

/// Continue ordinary native archive fetching on the replacement session after
/// restoring the first fixed prefix, then restore the extended prefix once more.
#[test]
#[cfg_attr(windows, ignore = "gives each node its own address with network_bind_ip, which only Linux supports")]
fn crosslink_native_archive_continues_after_receiver_restart() {
    set_test_name(function_name!());
    native_repair::run_continuation();
}

/// One native peer obtains the same archived decision as the engine advances.
/// Reopening the node requires a fresh authenticated session with the same identities.
#[test]
fn crosslink_native_decision_service_crosses_retirement_and_reopen() {
    set_test_name(function_name!());
    use zebra_state::new_network::bft_sync;
    let socket = std::net::UdpSocket::bind("[::1]:0").unwrap();
    *TEST_NATIVE_STP_PORT.lock().unwrap() = Some(socket.local_addr().unwrap().port());
    drop(socket);
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    let decisions = bft_rounds_decisions(&scene, 20, 3);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(1, 0, None, 0);
    push_scene_decision(&mut tf, &decisions[0], 0);
    let (height, block, pointer) = &decisions[0];
    let reply = bft_sync::bft_decisions_packet(std::iter::once((BftHeight64(*height), block, pointer)));
    println!("NativeRepair Decision {height} {} {}", block.blake3_hash(), hex::encode(&reply));
    tf.push_instr_ex(TFInstr::NATIVE_BFT_REQUEST, 0, &reply, [*height, 0]);
    // Native connection events can wake catch-up before the request completes.
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(2, 0, None, 0);
    for decision in &decisions[1..] {
        push_scene_decision(&mut tf, decision, 0);
    }
    let tip = decisions[2].1.blake3_hash();
    tf.push_instr_expect_pos_chain_tip(4, tip, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(4, 0, None, 0);
    tf.push_instr_ex(TFInstr::NATIVE_BFT_REQUEST, 0, &reply, [*height, 0]);
    tf.push_instr_restart(true);
    tf.push_instr_expect_pos_chain_tip(4, tip, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(4, 0, None, 0);
    tf.push_instr_ex(TFInstr::NATIVE_BFT_REQUEST, 0, &reply, [*height, 0]);
    tf.push_instr_expect_pos_chain_tip(4, tip, 0);
    tf.push_instr_expect_node_alive(0);
    test_bytes(tf.write_to_bytes());
}

/// Once higher INIT has retired the live height, its complete signed archive
/// still answers an ordinary request with the exact old decision, also after reopen.
/// Synthetic output observes NewNet's sender, not STP delivery or continuous handover.
#[test]
fn crosslink_retired_decision_is_served_from_the_archive_after_reopen() {
    set_test_name(function_name!());
    use zebra_state::new_network::bft_sync;

    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    let decisions = bft_rounds_decisions(&scene, 20, 3);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(1, 0, None, 0);
    for decision in &decisions {
        push_scene_decision(&mut tf, decision, 0);
    }
    let tip = decisions[2].1.blake3_hash();
    tf.push_instr_expect_pos_chain_tip(4, tip, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(4, 0, None, 0);

    // The oracle is the independently constructed height-1 fixture, never read
    // back from the archive or inferred from the outgoing packet. Codec correctness
    // has a separate known-answer vector; this scene checks sender routing/identity.
    let (height, block, pointer) = &decisions[0];
    assert_eq!(*height, 1);
    let reply = bft_sync::bft_decisions_packet(std::iter::once((BftHeight64(*height), block, pointer)));
    let decoded = bft_sync::read_bft_decisions(&reply[1..]).unwrap();
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].height, BftHeight64(1));
    assert_eq!(decoded[0].block.zcash_serialize_to_vec().unwrap(), block.zcash_serialize_to_vec().unwrap());
    assert_eq!(decoded[0].fat_pointer.to_bytes(), pointer.to_bytes());
    let request = bft_sync::bft_req_packet(1, 1);
    tf.push_instr_recv_stp_packet(&request, 7, 0);
    tf.push_instr_expect_stp_packet(&reply, 7, 0);
    tf.push_instr_expect_pos_chain_tip(4, tip, 0);
    tf.push_instr_expect_bft_step(4, 0, None, 0);

    tf.push_instr_restart(true);
    tf.push_instr_expect_pos_chain_tip(4, tip, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(4, 0, None, 0);
    tf.push_instr_recv_stp_packet(&request, 8, 0);
    tf.push_instr_expect_stp_packet(&reply, 8, 0);
    tf.push_instr_expect_pos_chain_tip(4, tip, 0);
    tf.push_instr_expect_bft_step(4, 0, None, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_node_alive(0);
    test_bytes(tf.write_to_bytes());
}

/// A tenderlink far behind the decisions the node stores takes them all on its next tick and
/// starts a round only at the height after the newest: 300 heights arrive from a peer while the
/// engine is at height 1, and one tick later it is at 301. A pull of at most 256 heights a tick
/// left it at 257, having started a round at the height it landed on.
#[test]
fn crosslink_bft_engine_jumps_to_the_decided_tip_in_one_tick() {
    set_test_name(function_name!());
    const DECIDED: u64 = 300;
    const PEER: u64 = 7;
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let mut scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(1, 0, None, 0);

    // Height h finalizes block 20 + h - 1, so PoW must carry the last snapshot and its sigma headers.
    let tip_needed = 20 + DECIDED as u32 - 1 + BFT_ROUNDS_PARAMETERS.bc_confirmation_depth_sigma as u32;
    let (miner, gen) = (scene.miner.clone(), &mut scene.gen);
    while gen.tip.coinbase_height().expect("generated blocks have a height").0 < tip_needed {
        let block = gen.next_block(&miner);
        tf.push_instr_load_pow(&block, 0);
        scene.pow.push(block);
    }
    let decided = bft_rounds_decisions(&scene, 20, DECIDED);
    use zebra_state::new_network::bft_sync;
    for batch in decided.chunks(usize::from(bft_sync::MAX_DECISIONS_PER_MESSAGE)) {
        let packet = bft_sync::bft_decisions_packet(batch.iter().map(|(height, block, fat_ptr)| (BftHeight64(*height), block, fat_ptr)));
        tf.push_instr_recv_stp_packet(&packet, PEER, 0);
    }
    tf.push_instr_expect_pos_chain_length(DECIDED as usize + 1, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(DECIDED + 1, 0, None, 0);

    test_bytes(tf.write_to_bytes());
}

/// A decision this node's tenderlink reaches for another block at a height the node already
/// stored is a conflicting quorum: finalizers precommitted both. The node reports it loudly and
/// keeps the stored decision, and BFT keeps running. Halting would let anyone holding finalizer
/// keys from the past stop BFT for free. (Before step 3 of the decided-tip plan the node stopped
/// BFT here.) The candidate is handed over directly: the race that makes tenderlink reach one in a
/// live run cannot be scheduled.
#[test]
fn crosslink_bft_own_candidate_conflicting_with_a_stored_decision_warns_and_keeps_bft_running() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let stored = bft_rounds_decisions(&scene, 20, 1);
    let other = bft_rounds_decisions(&scene, 30, 1);
    assert_ne!(stored[0].1.blake3_hash(), other[0].1.blake3_hash());
    push_scene_decision(&mut tf, &stored[0], 0);
    tf.push_instr_expect_pos_chain_length(2, 0);

    let (_, block, fat_ptr) = &other[0];
    let candidate = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block: block.clone(), fat_ptr: fat_ptr.clone() });
    tf.push_instr_bft_push_candidate(&candidate, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_pos_chain_length(2, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// Imports heights 1 to 3; with `fail_first_write`, height 1's row cannot be written the first
/// time. Then heights 1 and 2 are refused: 1 because nothing is applied unless its row is written,
/// 2 because it cannot follow a height not decided. Importing all three again takes them. After a
/// restart the node restores all three from disk, with no row missing below the tip.
fn decision_row_write_failure_scene(test_name: &'static str, fail_first_write: bool) {
    set_test_name(test_name);
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let decided = bft_rounds_decisions(&scene, 20, 3);

    if fail_first_write {
        tf.push_instr_bft_fail_decision_writes(1, 0);
        push_scene_decision(&mut tf, &decided[0], SHOULD_FAIL);
        tf.push_instr_expect_pos_chain_length(1, 0);
        push_scene_decision(&mut tf, &decided[1], SHOULD_FAIL);
        tf.push_instr_expect_pos_chain_length(1, 0);
    }
    for decision in &decided {
        push_scene_decision(&mut tf, decision, 0);
    }
    tf.push_instr_expect_pos_chain_length(4, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(4, 0, None, 0);

    tf.push_instr_restart(false);
    tf.push_instr_expect_pos_chain_length(4, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// A decision whose row cannot be written is not applied: it is refused, the chain in memory
/// stays at the height on disk, and the height is taken when it comes again. Applied anyway, it
/// would show peers, the RPC and the GUI a height missing from disk, and leave a gap in the stored
/// rows below the heights decided after it.
#[test]
fn crosslink_bft_decision_whose_row_fails_to_write_is_not_applied() {
    decision_row_write_failure_scene(function_name!(), true);
}

#[test]
fn crosslink_bft_decision_whose_row_fails_to_write_is_not_applied_control() {
    decision_row_write_failure_scene(function_name!(), false);
}

/// This node's tenderlink decides height 1, and no peer has it. With `failures`, its row cannot be
/// written that many times. The engine hands a decision over once, so the node must try again by
/// itself, once a second, until the row is written; then the decision is applied, BFT goes on to
/// height 2, and a restart restores it from disk.
fn own_decision_row_write_failure_scene(test_name: &'static str, failures: u64) {
    set_test_name(test_name);
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let decided = bft_rounds_decisions(&scene, 20, 1);
    let (_, block, fat_ptr) = &decided[0];
    let decision = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block: block.clone(), fat_ptr: fat_ptr.clone() });

    tf.push_instr_bft_fail_decision_writes(failures, 0);
    tf.push_instr_bft_push_candidate(&decision, 0);
    for _ in 0..failures {
        // However many ticks have passed, the clock has not moved. It moves while the decision is
        // still parked, so ADVANCE_TIME finds the engine waiting on the node.
        tf.push_instr_expect_pos_chain_length(1, 0);
        tf.push_instr_advance_time(1000, SHOULD_FAIL);
    }
    tf.push_instr_expect_pos_chain_length(2, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(2, 0, None, 0);

    tf.push_instr_restart(false);
    tf.push_instr_expect_pos_chain_length(2, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_bft_own_decision_whose_row_fails_to_write_is_tried_again() {
    own_decision_row_write_failure_scene(function_name!(), 2);
}

#[test]
fn crosslink_bft_own_decision_whose_row_fails_to_write_is_tried_again_control() {
    own_decision_row_write_failure_scene(function_name!(), 0);
}

/// A decision this node's tenderlink hands over that this node's block rules refuse is not stored,
/// and the node keeps running: tenderlink waits at that height until it is decided from peers.
/// (Before step 3 of the decided-tip plan the node panicked here.) The candidate's previous-block
/// pointer does not name the decided tip, a rule tenderlink's own validation would have caught, so
/// it is handed over directly.
#[test]
fn crosslink_bft_own_candidate_failing_the_block_rules_is_refused_without_a_crash() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);

    let block = bft_proposal(&BFT_ROUNDS_PARAMETERS, 1, FatPointerToTFC::null(), 0, &scene.tail_above(20));
    let fat_ptr = scene_certificate(&scene, &block, 1);
    let candidate = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block, fat_ptr });
    tf.push_instr_bft_push_candidate(&candidate, 0);
    tf.push_instr_expect_pos_chain_length(1, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// The decided chain's search for a snapshot the node holds only in its commit queue, without its
/// parent (#37). Tenderlink decides height 1 on a snapshot above the node's tip, which the node
/// has queued already: it was loaded before its parent. The parent is served only to a request
/// for it by hash, as a block of a branch no peer's status offers: the peer advertises it with a
/// parent nobody has. The search must go from the queued snapshot to its parent and ask for it;
/// a search left on the snapshot asks for it on every pass, and each copy that comes back is
/// dropped as queued. The parent and the snapshot commit, and the decision is stored. The control
/// queues nothing early: a peer serves the snapshot when the search asks for it, and the search,
/// on receipt, moves to its parent. The two cannot differ in timing alone: a peer's block reaches
/// the queue only when the node asks for it, and a local submission after the decision queues the
/// snapshot without moving the search either.
fn decided_search_through_the_queue_scene(name: &'static str, control: bool) {
    set_test_name(name);
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let mut scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let genesis = FatPointerToTFC::from_parts(scene.genesis().blake3_hash(), BftHeight64(0), 0, Certificate::EMPTY);
    let sigma = BFT_ROUNDS_PARAMETERS.bc_confirmation_depth_sigma;
    let miner = scene.miner.clone();
    // Above the node's tip: the snapshot's parent, the snapshot, and its sigma headers.
    let parent = scene.gen.next_block(&miner);
    let later: Vec<Arc<Block>> = (0..1 + sigma).map(|_| scene.gen.next_block(&miner)).collect();
    let block = bft_proposal(&BFT_ROUNDS_PARAMETERS, 1, genesis, 0, &later[1..]);
    let fat_ptr = scene_certificate(&scene, &block, 1);
    let candidate = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block, fat_ptr });

    if !control {
        tf.push_instr_load_pow(&later[0], SHOULD_DEFER);
    }
    tf.push_instr_bft_push_candidate(&candidate, 0);
    tf.push_instr_expect_pos_chain_length(1, 0);
    if control {
        tf.push_instr_recv_pow(&later[0], 0, SHOULD_DEFER);
    }
    let claim = StpClaim { parent: BlockHash([0x5a; 32]), ..StpClaim::of(&parent).expect("a generated block has a height") };
    let bytes = parent.zcash_serialize_with_signatures().expect("a block serializes");
    tf.push_instr_recv_pow_claimed(claim, &bytes, 0, 0);
    for block in &later[1..] {
        tf.push_instr_load_pow(block, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_pos_chain_length(2, 0);
    tf.push_instr_expect_pow_tip(&later.last().expect("sigma is not zero").hash(), 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_bft_decided_search_moves_past_a_snapshot_queued_without_its_parent() {
    decided_search_through_the_queue_scene(function_name!(), false);
}

#[test]
fn crosslink_bft_decided_search_moves_past_a_snapshot_queued_without_its_parent_control() {
    decided_search_through_the_queue_scene(function_name!(), true);
}

/// A failed signature check on tenderlink's own candidate must not store it or kill the node.
/// A valid decision from a peer at the same height can still advance BFT afterwards.
#[test]
fn crosslink_bft_own_candidate_with_a_bad_signature_is_refused_without_a_crash() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let mut scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let decisions = bft_rounds_decisions(&scene, 20, 1);

    let (_, block, fat_ptr) = &decisions[0];
    let keys = fixture_roster_keys(&scene.roster());
    assert!(fat_ptr.validate_signatures_with(&VoteNamespace::NIL, member_of(&keys)));
    let bad = with_signature_flipped(fat_ptr, 0);
    assert!(!bad.validate_signatures_with(&VoteNamespace::NIL, member_of(&keys)));
    let candidate = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block: block.clone(), fat_ptr: bad });
    tf.push_instr_bft_push_candidate(&candidate, 0);
    tf.push_instr_expect_pos_chain_length(1, 0);
    tf.push_instr_expect_bft_step(1, 0, None, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_node_alive(0);

    let pow = scene.gen.next_block(&scene.miner);
    tf.push_instr_load_pow(&pow, 0);
    tf.push_instr_expect_pow_tip(&pow.hash(), 0);
    tf.push_instr_expect_pos_chain_length(1, 0);

    let packet = zebra_state::new_network::bft_sync::bft_decisions_packet(
        decisions.iter().map(|(height, block, fat_ptr)| (BftHeight64(*height), block, fat_ptr)),
    );
    tf.push_instr_recv_stp_packet(&packet, 7, 0);
    tf.push_instr_expect_pos_chain_length(2, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(2, 0, None, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_node_alive(0);

    // A late candidate for another block at an already-decided height gets certificate
    // validation against that height's historical roster, and must not crash either.
    let other = bft_rounds_decisions(&scene, 30, 1);
    let (_, block, fat_ptr) = &other[0];
    let bad = with_signature_flipped(fat_ptr, 0);
    let candidate = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block: block.clone(), fat_ptr: bad });
    tf.push_instr_bft_push_candidate(&candidate, 0);
    tf.push_instr_expect_pos_chain_length(2, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// A finalizer that crashes after precommitting a value at 1.0 and restarts must not vote anything
/// else at 1.0: it replays the votes its signing image holds instead of voting afresh. Time then runs past
/// the round's timeouts, where a node that had forgotten its votes would prevote nil at 1.0. The
/// harness fails the test if the node sends two different votes for one height, round and step,
/// across the restart as well as within a life.
fn finalizer_restarting_mid_round_scene(test_name: &'static str, restart: bool) {
    set_test_name(test_name);
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    let proposer = u16::try_from(scene.proposer(1, 0)).expect("the node does not propose 1.0");
    let decided = bft_rounds_decisions(&scene, 20, 1);
    let value = bft_proposal_value(&decided[0].1);
    let id = bft_value_id(&value);

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_bft_recv_proposal(proposer, 1, 0, -1, 0, &value, 0);
    for k in scene.finalizers {
        tf.push_instr_bft_recv_vote(k, 0, 1, 0, &id, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(1, 0, Some(BftStep::Precommit), 0);

    if restart {
        tf.push_instr_restart(true);
        tf.push_instr_expect_bft_restores(1, Some(false), 0);
    }
    for _ in 0..40 {
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    }
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_bft_finalizer_restarting_mid_round_votes_nothing_else_at_that_round() {
    finalizer_restarting_mid_round_scene(function_name!(), true);
}

#[test]
fn crosslink_bft_finalizer_restarting_mid_round_votes_nothing_else_at_that_round_control() {
    finalizer_restarting_mid_round_scene(function_name!(), false);
}

/// A finalizer that restarts starts tenderlink at once when it holds a signing image: whatever it
/// signed at a height it passes while catching up is in it. One that has signed nothing is held
/// back while it catches up. Either way the node restores its decided chain once per start.
fn restarted_finalizer_scene(test_name: &'static str, signed_before_restart: bool) {
    set_test_name(test_name);
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    // The node proposes at 1.0 and prevotes it, which writes its signing image before it is sent.
    bft_rounds_scene(&mut tf, &[signed_before_restart]);
    if signed_before_restart {
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        tf.push_instr_expect_bft_proposer(TF_BFT_THE_NODE, 1, 0, 0);
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        tf.push_instr_expect_bft_sent(2, 1, 0, None, 0);
        tf.push_instr_restart(false);
    } else {
        // Tenderlink writes its image as it starts, a tick after the genesis decision, so whether the
        // node has one at a restart here would hang on when the restart lands. Deleting it makes
        // this the node the control means: a decided chain and no record of signing.
        tf.push_instr_restart_dropping_signing_image(false);
    }
    tf.push_instr_expect_bft_restores(1, Some(!signed_before_restart), 0);
    tf.push_instr_expect_pos_chain_length(1, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_bft_restarted_finalizer_with_a_signing_image_is_not_held_back() {
    restarted_finalizer_scene(function_name!(), true);
}

#[test]
fn crosslink_bft_restarted_finalizer_with_a_signing_image_is_not_held_back_control() {
    restarted_finalizer_scene(function_name!(), false);
}

/// A finalizer whose state is deleted and its seed kept, as an operator who resyncs leaves it,
/// still holds tenderlink's signing image, which lives in the seed's directory. It prevoted the proposal
/// for 1.0; its state goes, the chain comes back as it first came, and 1.0 runs again with no
/// proposal. It knows it prevoted, so it does not prevote again: a node that had lost the record
/// would prevote nil after the propose timeout, a second prevote at 1.0, which the harness reports
/// as an equivocation.
#[test]
fn crosslink_bft_finalizer_whose_state_is_deleted_keeps_its_signing_image() {
    deleted_state_scene(function_name!(), true);
}

/// As crosslink_bft_finalizer_whose_state_is_deleted_keeps_its_signing_image, but the node saw no
/// proposal before its state went, so it signed nothing: afterwards it prevotes nil at 1.0. Shows
/// the scene reaches the prevote the test above must not see.
#[test]
fn crosslink_bft_finalizer_whose_state_is_deleted_keeps_its_signing_image_control() {
    deleted_state_scene(function_name!(), false);
}

fn deleted_state_scene(test_name: &'static str, prevoted: bool) {
    set_test_name(test_name);
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene_from = tf.instrs.len();
    let scene = bft_rounds_scene(&mut tf, &[false]);
    let scene_to = tf.instrs.len();
    let proposer = u16::try_from(scene.proposer(1, 0)).expect("the node does not propose 1.0");
    let value = bft_proposal_value(&bft_rounds_decisions(&scene, 20, 1)[0].1);
    let id = bft_value_id(&value);

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    if prevoted {
        tf.push_instr_bft_recv_proposal(proposer, 1, 0, -1, 0, &value, 0);
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        tf.push_instr_expect_bft_sent(0, 1, 0, Some(&id), 0);
    }
    tf.push_instr_restart_wiping_state(false);
    // The chain comes back as it first came: the scene's own loads, run again.
    for i in scene_from..scene_to {
        let instr = tf.instrs[i];
        tf.instrs.push(instr);
    }
    // Past 1.0's propose timeout, after which a node that holds no prevote there prevotes nil.
    for _ in 0..40 {
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    }
    tf.push_instr_expect_bft_sent(0, 1, 0, None, if prevoted { SHOULD_FAIL } else { 0 });
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// The node decides heights 1 to 3, then restarts having lost the PoW blocks from height 3's
/// snapshot up, as a crash before the non-finalized backup caught up does. Restore stops below
/// height 3, whose next roster comes from that snapshot. Once the blocks are back, height 3 is
/// taken in from the node's own store: no peer serves it, and restore does not run again.
fn restart_losing_a_decided_snapshot_scene(test_name: &'static str, lose_snapshot: bool) {
    set_test_name(test_name);
    // Height 3 finalizes the block at 22.
    const SNAPSHOT_OF_3: u32 = 22;
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let decisions = bft_rounds_decisions(&scene, 20, 3);
    let kept = decisions[1].1.blake3_hash();
    let restored = decisions[2].1.blake3_hash();
    for decision in &decisions {
        push_scene_decision(&mut tf, decision, 0);
    }
    tf.push_instr_expect_pos_chain_tip(4, restored, 0);

    if lose_snapshot {
        tf.push_instr_restart_losing(true, SNAPSHOT_OF_3);
        tf.push_instr_expect_pos_chain_tip(3, kept, 0);
    } else {
        tf.push_instr_restart(true);
        tf.push_instr_expect_pos_chain_tip(4, restored, 0);
    }
    tf.push_instr_expect_bft_restores(1, None, 0);
    if lose_snapshot {
        let retained = scene.pow.iter()
            .find(|block| block.coinbase_height() == Some(BlockHeight(SNAPSHOT_OF_3 - 1)))
            .expect("the retained snapshot is in the fixture");
        tf.push_instr_expect_best_tip_staking(retained.hash());
    }
    for block in scene.pow.iter().filter(|block| block.coinbase_height().is_some_and(|height| height.0 >= SNAPSHOT_OF_3)) {
        if lose_snapshot && block.coinbase_height().is_some_and(|height| height.0 == SNAPSHOT_OF_3) {
            tf.push_instr_recv_pow(block, 0, 0);
            tf.push_instr_expect_best_tip_staking(block.hash());
        } else {
            tf.push_instr_load_pow(block, 0);
        }
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_pos_chain_tip(4, restored, 0);
    tf.push_instr_expect_bft_restores(1, None, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_bft_restart_losing_a_decided_snapshot_takes_the_stored_decision_in_once_it_is_back() {
    restart_losing_a_decided_snapshot_scene(function_name!(), true);
}

#[test]
fn crosslink_bft_restart_losing_a_decided_snapshot_takes_the_stored_decision_in_once_it_is_back_control() {
    restart_losing_a_decided_snapshot_scene(function_name!(), false);
}

/// What arrives for BFT height 2 once the node has decided it.
#[derive(Clone, Copy, PartialEq)]
enum AtDecidedHeight {
    /// Another block, with a valid certificate from that height's roster.
    Conflicting,
    /// Another block, signed by nobody.
    Unsigned,
    /// The block the node decided there.
    Same,
}

/// The node decides heights 1 to 3 from imports. Then height 2 arrives again, from a peer or as
/// an import. Another block with a valid certificate is a conflicting quorum: at least a third of
/// the stake signed two blocks at one height. It is reported, the stored decision stands and BFT
/// keeps running, since stopping would let anyone holding old finalizer keys stop it. Signed by
/// nobody it is refused and nothing is reported, and the decided block itself is nothing new.
fn decision_at_a_decided_height_scene(test_name: &'static str, sent: AtDecidedHeight, as_import: bool, restart: bool) {
    set_test_name(test_name);
    use zebra_state::new_network::bft_sync;
    const PEER: u64 = 7;
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let decided = bft_rounds_decisions(&scene, 20, 3);
    for decision in &decided {
        push_scene_decision(&mut tf, decision, 0);
    }
    tf.push_instr_expect_pos_chain_length(4, 0);

    // On the same parent as the decided height 2, finalizing a later snapshot.
    let other = bft_proposal(&BFT_ROUNDS_PARAMETERS, 2, decided[0].2.clone(), 0, &scene.tail_above(30));
    let (block, fat_ptr) = match sent {
        AtDecidedHeight::Conflicting => (other.clone(), scene_certificate(&scene, &other, 2)),
        AtDecidedHeight::Unsigned => (other.clone(), FatPointerToTFC::from_parts(other.blake3_hash(), BftHeight64(2), 0, Certificate::EMPTY)),
        AtDecidedHeight::Same => (decided[1].1.clone(), decided[1].2.clone()),
    };
    if as_import {
        // An import of a decided height is refused whatever it carries.
        push_scene_decision(&mut tf, &(2, block, fat_ptr), SHOULD_FAIL);
    } else {
        let packet = bft_sync::bft_decisions_packet(std::iter::once((BftHeight64(2), &block, &fat_ptr)));
        tf.push_instr_recv_stp_packet(&packet, PEER, 0);
    }
    tf.push_instr_expect_bft_conflicts(u64::from(sent == AtDecidedHeight::Conflicting), 0);
    if restart {
        // The other certificate is kept in the state, so the conflict is still known.
        tf.push_instr_restart(false);
        tf.push_instr_expect_bft_conflicts(u64::from(sent == AtDecidedHeight::Conflicting), 0);
    }
    tf.push_instr_expect_pos_chain_length(4, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_bft_peer_decision_at_a_decided_height_with_a_valid_certificate_is_reported_as_a_conflict() {
    decision_at_a_decided_height_scene(function_name!(), AtDecidedHeight::Conflicting, false, false);
}

#[test]
fn crosslink_bft_peer_decision_at_a_decided_height_with_a_valid_certificate_is_reported_as_a_conflict_control() {
    decision_at_a_decided_height_scene(function_name!(), AtDecidedHeight::Same, false, false);
}

#[test]
fn crosslink_bft_peer_decision_at_a_decided_height_signed_by_nobody_is_not_reported() {
    decision_at_a_decided_height_scene(function_name!(), AtDecidedHeight::Unsigned, false, false);
}

/// A conflicting quorum the node has seen is still known after it restarts: it keeps the other
/// block's certificate in its state, and reads it back at startup.
#[test]
fn crosslink_bft_conflicting_quorum_is_still_known_after_a_restart() {
    decision_at_a_decided_height_scene(function_name!(), AtDecidedHeight::Conflicting, false, true);
}

#[test]
fn crosslink_bft_conflicting_quorum_is_still_known_after_a_restart_control() {
    decision_at_a_decided_height_scene(function_name!(), AtDecidedHeight::Same, false, true);
}

#[test]
fn crosslink_bft_import_at_a_decided_height_with_a_valid_certificate_is_reported_as_a_conflict() {
    decision_at_a_decided_height_scene(function_name!(), AtDecidedHeight::Conflicting, true, false);
}

/// A peer answering the node's BFT request with a decision for the next height on a
/// snapshot nobody has, signed by nobody, must not keep the node from fetching that height from
/// others. The honest peer's decision finalizes a PoW block that is loaded only at the end, so the
/// node keeps it only if it asked that peer for it: an unasked decision that cannot be stored at
/// once is dropped. A made-up decision allowed to wait for its snapshot would hold the height in
/// the fetch window, the node would ask nobody else for it, and the honest decision would be
/// dropped.
fn fetched_decision_on_a_made_up_snapshot_scene(test_name: &'static str, bad_peer_answers: bool) {
    set_test_name(test_name);
    use zebra_state::new_network::bft_sync;
    const BAD: u64 = 7;
    const HONEST: u64 = 8;
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let mut scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let genesis = FatPointerToTFC::from_parts(scene.genesis().blake3_hash(), BftHeight64(0), 0, Certificate::EMPTY);
    let sigma = BFT_ROUNDS_PARAMETERS.bc_confirmation_depth_sigma;
    let miner = scene.miner.clone();
    let mut made_up_gen = scene.gen.clone();
    // Above the node's tip, loaded only at the end.
    let later: Vec<Arc<Block>> = (0..1 + sigma).map(|_| scene.gen.next_block(&miner)).collect();
    let honest = bft_proposal(&BFT_ROUNDS_PARAMETERS, 1, genesis.clone(), 0, &later[1..]);
    let honest_fat_ptr = scene_certificate(&scene, &honest, 1);
    let decision_packet = |block: &TFC, fat_ptr: &FatPointerToTFC| {
        bft_sync::bft_decisions_packet(std::iter::once((BftHeight64(1), block, fat_ptr)))
    };

    if bad_peer_answers {
        // On a branch no node has, and signed by nobody.
        let other = Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash([9u8; 20]));
        let made_up: Vec<Arc<Block>> = (0..1 + sigma).map(|_| made_up_gen.next_block(&other)).collect();
        let bogus = bft_proposal(&BFT_ROUNDS_PARAMETERS, 1, genesis, 0, &made_up[1..]);
        let bogus_fat_ptr = FatPointerToTFC::from_parts(bogus.blake3_hash(), BftHeight64(1), 0, Certificate::EMPTY);
        tf.push_instr_recv_stp_packet(&bft_sync::bft_status_packet(3), BAD, 0);
        tf.push_instr_recv_stp_packet(&decision_packet(&bogus, &bogus_fat_ptr), BAD, 0);
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    }
    tf.push_instr_recv_stp_packet(&bft_sync::bft_status_packet(3), HONEST, 0);
    tf.push_instr_recv_stp_packet(&decision_packet(&honest, &honest_fat_ptr), HONEST, 0);
    tf.push_instr_expect_pos_chain_length(1, 0);
    for block in &later {
        tf.push_instr_load_pow(block, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_pos_chain_length(2, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_bft_fetched_decision_on_a_made_up_snapshot_does_not_hold_its_height() {
    fetched_decision_on_a_made_up_snapshot_scene(function_name!(), true);
}

#[test]
fn crosslink_bft_fetched_decision_on_a_made_up_snapshot_does_not_hold_its_height_control() {
    fetched_decision_on_a_made_up_snapshot_scene(function_name!(), false);
}

/// An imported decision whose snapshot this node does not hold is refused at once, as it always
/// was, not parked: a parked import would hold the node's BFT intake until its snapshot showed up,
/// before its signatures were even checked. A valid import of the same height right after it is
/// taken.
#[test]
fn crosslink_load_pos_with_an_unknown_snapshot_is_refused_not_parked() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let mut scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    // A snapshot and its sigma headers above the node's tip, never loaded.
    let (miner, gen) = (scene.miner.clone(), &mut scene.gen);
    let unheld: Vec<Arc<Block>> = (0..1 + BFT_ROUNDS_PARAMETERS.bc_confirmation_depth_sigma).map(|_| gen.next_block(&miner)).collect();
    let genesis = FatPointerToTFC::from_parts(scene.genesis().blake3_hash(), BftHeight64(0), 0, Certificate::EMPTY);
    let block = bft_proposal(&BFT_ROUNDS_PARAMETERS, 1, genesis, 0, &unheld[1..]);
    let fat_ptr = scene_certificate(&scene, &block, 1);
    push_scene_decision(&mut tf, &(1, block, fat_ptr), SHOULD_FAIL);

    let decided = bft_rounds_decisions(&scene, 20, 1);
    push_scene_decision(&mut tf, &decided[0], 0);
    tf.push_instr_expect_pos_chain_length(2, 0);

    test_bytes(tf.write_to_bytes());
}

/// A tenderlink that holds a quorum of precommits for one value at its height, when the node stores
/// another as decided there, takes the stored one and moves on: finalizers precommitted both, which
/// the node reports loudly, but stopping BFT for it would let anyone holding finalizer keys from
/// the past stop BFT on every node catching up. A finalizes a block the node does not hold, so the
/// node cannot validate it and does not decide it, though the three synthetic finalizers precommit
/// it; then they certify B, which the node stores.
#[test]
fn crosslink_bft_engine_holding_a_conflicting_quorum_takes_the_stored_decision_and_keeps_running() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let mut scene = bft_rounds_scene(&mut tf, &[false]);
    let proposer = u16::try_from(scene.proposer(1, 0)).expect("the node does not propose 1.0");
    assert!(
        3 * (scene.total_stake - scene.node_stake) >= 2 * scene.total_stake,
        "the synthetic finalizers decide without the node",
    );

    // Four blocks above the node's tip, never loaded: A's snapshot and its sigma headers.
    let (miner, gen) = (scene.miner.clone(), &mut scene.gen);
    let unheld: Vec<Arc<Block>> = (0..1 + BFT_ROUNDS_PARAMETERS.bc_confirmation_depth_sigma).map(|_| gen.next_block(&miner)).collect();
    let genesis = FatPointerToTFC::from_parts(scene.genesis().blake3_hash(), BftHeight64(0), 0, Certificate::EMPTY);
    let value_a = bft_proposal_value(&bft_proposal(&BFT_ROUNDS_PARAMETERS, 1, genesis, 0, &unheld[1..]));
    let id_a = bft_value_id(&value_a);
    let decided_b = bft_rounds_decisions(&scene, 20, 1);

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_bft_recv_proposal(proposer, 1, 0, -1, 0, &value_a, 0);
    for k in scene.finalizers {
        tf.push_instr_bft_recv_vote(k, TF_BFT_PRECOMMIT, 1, 0, &id_a, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    // A has its quorum, but the node cannot tell whether A is valid, so height 1 is undecided.
    tf.push_instr_expect_bft_step(1, 0, None, 0);

    push_scene_decision(&mut tf, &decided_b[0], 0);
    tf.push_instr_expect_pos_chain_length(2, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(2, 0, None, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);

    test_bytes(tf.write_to_bytes());
}

/// As crosslink_bft_round_decides_the_nodes_proposal, but the synthetic finalizers sign their
/// prevotes under the wrong vote namespace. The node must not count them, so it never reaches the
/// precommit step; without this, a harness signing under the wrong namespace could make every
/// BFT scenario pass for the wrong reason.
#[test]
fn crosslink_bft_votes_under_the_wrong_namespace_do_not_count() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let finalizers = bft_rounds_scene(&mut tf, &[true]).finalizers;

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(2, 1, 0, None, 0);
    for k in finalizers {
        tf.push_instr_bft_recv_vote(k, TF_BFT_FOR_NODE_PROPOSAL | TF_BFT_WRONG_NAMESPACE, 1, 0, &[0; 32], 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(1, 0, Some(BftStep::Precommit), SHOULD_FAIL);
    tf.push_instr_expect_bft_sent(1, 1, 0, None, SHOULD_FAIL);

    test_bytes(tf.write_to_bytes());
}

/// The real-node form of tenderlink's line49 split: the round's proposer gives the node one value,
/// B, and every other finalizer precommits another, A. Those precommits are a quorum without the
/// node, so A is decided whatever the node holds; the node must give up B, take A when it
/// arrives, and decide it. Deciding B instead, or nothing, splits the node off the chain.
#[test]
fn crosslink_bft_node_given_another_value_decides_what_the_rest_precommitted() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let mut scene = bft_rounds_scene(&mut tf, &[false]);
    assert!(
        3 * (scene.total_stake - scene.node_stake) > 2 * scene.total_stake,
        "the synthetic finalizers are a quorum without the node"
    );
    let proposer = scene.proposer(1, 0);
    let proposer = u16::try_from(proposer).expect("the node does not propose");

    let value_a = bft_proposal_value(&scene.height_1_proposal(20));
    let value_b = bft_proposal_value(&scene.height_1_proposal(30));
    let (id_a, id_b) = (bft_value_id(&value_a), bft_value_id(&value_b));

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_proposer(proposer.into(), 1, 0, 0);
    tf.push_instr_bft_recv_proposal(proposer, 1, 0, -1, 0, &value_b, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    // B is a valid proposal, so the node holds it: without this, an invalid B would leave nothing
    // to give up.
    tf.push_instr_expect_bft_sent(0, 1, 0, Some(&id_b), 0);

    for k in scene.finalizers {
        tf.push_instr_bft_recv_vote(k, TF_BFT_PRECOMMIT, 1, 0, &id_a, 0);
    }
    tf.push_instr_bft_recv_proposal(proposer, 1, 0, -1, 0, &value_a, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(2, 0, None, 0);
    // Which value was decided shows in fin, which moves only once the best chain's tip cites the
    // decision. A tip citing A, under the precommits the synthetic finalizers sent, moves fin to
    // A's snapshot only if the node holds A as decided: a node that decided B has no TFC
    // with A's hash for that citation to name.
    let seeds: Vec<String> = scene.finalizers.iter().map(|&k| synthetic_finalizer_seed(k.into())).collect();
    let seeds: Vec<&[u8]> = seeds.iter().map(|seed| seed.as_bytes()).collect();
    let decided = signed_fat_pointer(&scene.height_1_proposal(20), 1, 0, &scene.roster(), &seeds, &VoteNamespace::NIL);
    let (miner, gen) = (scene.miner.clone(), &mut scene.gen);
    gen.next_block(&miner);
    tf.push_instr_load_pow(&point_tip_at_bft(gen, &decided), 0);
    tf.push_instr_expect_finalized_tip(Some(&scene.pow_at(20).hash()), 0);

    test_bytes(tf.write_to_bytes());
}

/// With no proposal, the first expired timer casts a nil prevote. A quorum
/// of prevotes for an unavailable body starts a fresh timer in each step.
fn bft_absent_proposal(early: bool) {
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let timeout = if early {
        let id = bft_value_id(&bft_proposal_value(&scene.height_1_proposal(20)));
        for k in scene.finalizers {
            tf.push_instr_bft_recv_vote(k, 0, 1, 0, &id, 0);
        }
        BFT_PREVOTE_TIMEOUT_MILLIS
    } else {
        BFT_PROPOSE_TIMEOUT_MILLIS
    };
    tf.push_instr_expect_bft_sent(0, 1, 0, None, SHOULD_FAIL);
    for _ in 0..=bft_timeout_millis(timeout, 0).div_ceil(BFT_TICK_MILLIS) {
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    }
    tf.push_instr_expect_bft_sent(0, 1, 0, None, 0);
    tf.push_instr_expect_bft_sent(1, 1, 0, None, SHOULD_FAIL);
    if early {
        for _ in 0..=bft_timeout_millis(BFT_PREVOTE_TIMEOUT_MILLIS, 0).div_ceil(BFT_TICK_MILLIS) {
            tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        }
        tf.push_instr_expect_bft_sent(1, 1, 0, None, 0);
    }
    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_bft_propose_timeout_without_a_proposal() {
    set_test_name(function_name!());
    bft_absent_proposal(false);
}

#[test]
fn crosslink_bft_prevote_timeout_in_both_steps() {
    set_test_name(function_name!());
    bft_absent_proposal(true);
}

#[test]
fn crosslink_bft_precommits_advance_without_a_local_prevote() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false, false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    for k in scene.finalizers {
        tf.push_instr_bft_recv_vote(k, TF_BFT_PRECOMMIT | TF_BFT_NIL, 1, 0, &[0; 32], 0);
    }
    for _ in 0..=bft_timeout_millis(BFT_PRECOMMIT_TIMEOUT_MILLIS, 0).div_ceil(BFT_TICK_MILLIS) {
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    }
    tf.push_instr_expect_bft_step(1, 1, None, 0);
    tf.push_instr_expect_bft_sent(0, 1, 0, None, SHOULD_FAIL);
    test_bytes(tf.write_to_bytes());
}

/// The proposer sends B to the node and A to the other voters. A prevote
/// quorum for A authorizes replacing B. The node cannot repeat its prevote.
#[test]
fn crosslink_bft_quorum_for_a_replacement_proposal() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    let proposer = u16::try_from(scene.proposer(1, 0)).expect("another member proposes");
    let a = bft_proposal_value(&scene.height_1_proposal(20));
    let b = bft_proposal_value(&scene.height_1_proposal(30));
    let (id_a, id_b) = (bft_value_id(&a), bft_value_id(&b));

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_bft_recv_proposal(proposer, 1, 0, -1, 0, &b, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(0, 1, 0, Some(&id_b), 0);
    for k in scene.finalizers {
        tf.push_instr_bft_recv_vote(k, 0, 1, 0, &id_a, 0);
    }
    tf.push_instr_bft_recv_proposal(proposer, 1, 0, -1, 0, &a, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(0, 1, 0, Some(&id_a), SHOULD_FAIL);
    tf.push_instr_expect_bft_sent(1, 1, 0, Some(&id_a), 0);
    tf.push_instr_expect_bft_sent(1, 1, 0, Some(&id_b), SHOULD_FAIL);
    test_bytes(tf.write_to_bytes());
}

/// The decide race: the node validates a proposal as Pass, then a depth commit drops the side
/// chain holding its snapshot, then the rest of the roster precommits it. Tenderlink decides on the
/// Pass it cached, and the node's re-validation now fails for the missing block. The decision is parked, not
/// asserted on, so the node stays up; fetching the snapshot then shows it conflicts with the
/// committed chain, and BFT is dropped with the record naming that block.
#[test]
fn crosslink_bft_decision_whose_snapshot_was_dropped_is_parked_not_aborted() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let mut scene = bft_rounds_scene(&mut tf, &[false]);
    assert!(
        3 * (scene.total_stake - scene.node_stake) > 2 * scene.total_stake,
        "the synthetic finalizers are a quorum without the node"
    );
    let proposer = u16::try_from(scene.proposer(1, 0)).expect("the node does not propose");

    // A side chain of four blocks off the scene's tip; its first block is the snapshot.
    let miner2 = zcash_keys::address::Address::Transparent(
        zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]),
    );
    let mut genb = scene.gen.clone();
    let side: Vec<Arc<Block>> = (0..4).map(|_| genb.next_block(&miner2)).collect();
    for block in &side {
        tf.push_instr_load_pow(block, 0);
    }
    let genesis = scene.genesis();
    let fin = BlockHash(genesis.snapshot_block_hash().0);
    let parent = FatPointerToTFC::from_parts(genesis.blake3_hash(), BftHeight64(0), 0, Certificate::EMPTY);
    let value = bft_proposal_value(&bft_proposal(&BFT_ROUNDS_PARAMETERS, 1, parent, 0, &side[1..4]));
    let id = bft_value_id(&value);

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_bft_recv_proposal(proposer, 1, 0, -1, 0, &value, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    // A prevote for it: the node validated it as Pass, and tenderlink has cached that.
    tf.push_instr_expect_bft_sent(0, 1, 0, Some(&id), 0);

    // The main chain runs on until committing its first block above activation drops the side
    // chain. One block more publishes the chains as they are after that commit.
    let miner = scene.miner.clone();
    for _ in 0..REORG_LIMIT + 2 {
        tf.push_instr_load_pow(&scene.gen.next_block(&miner), 0);
    }
    let before_conflict = scene.gen.tip.hash();
    tf.push_instr_expect_pow_chain_length((BFT_ROUNDS_ACTIVATION + REORG_LIMIT + 3) as usize, 0);
    tf.push_instr_expect_pow_tip(&before_conflict, 0);
    tf.push_instr_expect_finalized_tip(Some(&fin), 0);
    tf.push_instr_expect_pos_chain_length(1, 0);

    // The rest of the roster precommits it, which decides it as the precommit that makes the
    // quorum arrives. The node parks the decision, and its status says so, and the engine waits on
    // the node's answer, so from that precommit on it never settles. The reason pins that it is
    // the park, not a stopped engine.
    let synthetic_stake = (scene.total_stake - scene.node_stake) / 3;
    for (i, k) in (1u64..).zip(scene.finalizers) {
        let decides = 3 * i * synthetic_stake > 2 * scene.total_stake;
        tf.push_instr_bft_recv_vote(k, TF_BFT_PRECOMMIT, 1, 0, &id, if decides { SHOULD_FAIL } else { 0 });
    }
    tf.push_instr_expect_rejection_reason("holds back its decision at height 1", 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("holds back its decision at height 1", 0);
    tf.push_instr_expect_node_alive(0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_pow_tip(&before_conflict, 0);
    tf.push_instr_expect_finalized_tip(Some(&fin), 0);
    tf.push_instr_expect_pos_chain_length(1, 0);

    // The parked decision put its snapshot on the decided chain, so the node asks for it by hash.
    // It sits below the finalized tip on a chain the node did not commit.
    tf.push_instr_recv_pow(&side[0], 0, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("already finalized", 0);
    tf.push_instr_expect_bft_dropped(true, Some(&side[0].hash()), 0);
    tf.push_instr_expect_node_alive(0);
    tf.push_instr_expect_pow_tip(&before_conflict, 0);
    tf.push_instr_expect_finalized_tip(Some(&fin), 0);
    tf.push_instr_load_pow(&scene.gen.next_block(&miner), 0);
    tf.push_instr_expect_pow_chain_length((BFT_ROUNDS_ACTIVATION + REORG_LIMIT + 4) as usize, 0);
    tf.push_instr_expect_pow_tip(&scene.gen.tip.hash(), 0);
    tf.push_instr_expect_finalized_tip(Some(&fin), 0);
    tf.push_instr_expect_pos_chain_length(1, 0);

    test_bytes(tf.write_to_bytes());
}

/// Locks the node on B at height 1, round 0, and moves it to round 1 undecided: the node holds the
/// proposal B and sees every other finalizer prevote it, so it precommits B; the others then
/// precommit nil. Returns A, a different valid height-1 value, and B's id.
fn bft_lock_on_b_then_round_1(tf: &mut TF, scene: &BftRoundsScene) -> (Vec<u8>, [u8; 32]) {
    let proposer_0 = u16::try_from(scene.proposer(1, 0)).expect("the node does not propose round 0");
    let value_a = bft_proposal_value(&scene.height_1_proposal(20));
    let value_b = bft_proposal_value(&scene.height_1_proposal(30));
    let id_b = bft_value_id(&value_b);

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_bft_recv_proposal(proposer_0, 1, 0, -1, 0, &value_b, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(0, 1, 0, Some(&id_b), 0);

    for k in scene.finalizers {
        tf.push_instr_bft_recv_vote(k, 0, 1, 0, &id_b, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(1, 1, 0, Some(&id_b), 0);

    for k in scene.finalizers {
        tf.push_instr_bft_recv_vote(k, TF_BFT_PRECOMMIT | TF_BFT_NIL, 1, 0, &[0; 32], 0);
    }
    // A quorum of precommits for anything starts round 0's precommit timeout; when it runs out the
    // engine enters round 1.
    for _ in 0..bft_timeout_millis(BFT_PRECOMMIT_TIMEOUT_MILLIS, 0).div_ceil(BFT_TICK_MILLIS) {
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    }
    tf.push_instr_expect_bft_step(1, 1, None, 0);
    (value_a, id_b)
}

/// Tendermint's lock, through the real node: locked on B in round 0, the node must not prevote a
/// fresh value A in round 1, one whose proposal names no round where A gathered a quorum of
/// prevotes. It prevotes nil. A node that dropped its lock could precommit A in a later round
/// after B was decided elsewhere.
#[test]
fn crosslink_bft_node_locked_on_a_value_does_not_prevote_a_fresh_one() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false, false]);
    let (value_a, _) = bft_lock_on_b_then_round_1(&mut tf, &scene);
    let id_a = bft_value_id(&value_a);
    let proposer_1 = u16::try_from(scene.proposer(1, 1)).expect("the node does not propose round 1");

    tf.push_instr_bft_recv_proposal(proposer_1, 1, 1, -1, 0, &value_a, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(0, 1, 1, None, 0);
    tf.push_instr_expect_bft_sent(0, 1, 1, Some(&id_a), SHOULD_FAIL);

    test_bytes(tf.write_to_bytes());
}

/// As crosslink_bft_node_locked_on_a_value_does_not_prevote_a_fresh_one, with the node proposing
/// round 1: a locked node proposes the value it is locked on, B, not a new block of its own.
#[test]
fn crosslink_bft_node_locked_on_a_value_proposes_it_again() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false, true]);
    let (_, id_b) = bft_lock_on_b_then_round_1(&mut tf, &scene);

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(2, 1, 1, Some(&id_b), 0);

    test_bytes(tf.write_to_bytes());
}

/// A late quorum can change the next proposal after a nil precommit. The lock
/// stays on B in both schedules. The node proposes in round 2.
fn bft_after_nil_precommit(late_quorum: bool) {
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false, false, true]);
    // The four stakes differ only by the scene's rank stakes, so any three members are a quorum and
    // no two are.
    let stakes: Vec<u64> = scene.member_pub_keys.iter().map(|&(_, stake)| stake).collect();
    assert!(stakes.iter().all(|&left_out| 3 * (scene.total_stake - left_out) > 2 * scene.total_stake));
    assert!((0..4).all(|i| (i + 1..4).all(|j| 3 * (stakes[i] + stakes[j]) <= 2 * scene.total_stake)));
    let (value_a, id_b) = bft_lock_on_b_then_round_1(&mut tf, &scene);
    let id_a = bft_value_id(&value_a);
    let proposer = u16::try_from(scene.proposer(1, 1)).expect("another member proposes");
    tf.push_instr_bft_recv_proposal(proposer, 1, 1, -1, 0, &value_a, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(0, 1, 1, None, 0);

    // Together with the node's nil prevote, two other votes start the timer.
    // Two nil votes also complete a nil quorum, which acts immediately.
    let [first, second, last] = scene.finalizers;
    for k in [first, second] {
        tf.push_instr_bft_recv_vote(k, if late_quorum { 0 } else { TF_BFT_NIL }, 1, 1, &id_a, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    if late_quorum {
        tf.push_instr_expect_bft_sent(1, 1, 1, None, SHOULD_FAIL);
        for _ in 0..bft_timeout_millis(BFT_PREVOTE_TIMEOUT_MILLIS, 1).div_ceil(BFT_TICK_MILLIS) {
            tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        }
    }
    tf.push_instr_expect_bft_sent(1, 1, 1, None, 0);
    if late_quorum {
        tf.push_instr_bft_recv_vote(last, 0, 1, 1, &id_a, 0);
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        tf.push_instr_expect_bft_sent(1, 1, 1, Some(&id_a), SHOULD_FAIL);
    }
    for k in scene.finalizers {
        tf.push_instr_bft_recv_vote(k, TF_BFT_PRECOMMIT | TF_BFT_NIL, 1, 1, &[0; 32], 0);
    }
    for _ in 0..=bft_timeout_millis(BFT_PRECOMMIT_TIMEOUT_MILLIS, 1).div_ceil(BFT_TICK_MILLIS) {
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    }
    let expected = if late_quorum { &id_a } else { &id_b };
    tf.push_instr_expect_bft_sent(2, 1, 2, Some(expected), 0);
    tf.push_instr_expect_bft_sent(0, 1, 2, Some(expected), 0);
    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_bft_late_quorum_changes_the_next_proposal_without_a_second_precommit() {
    set_test_name(function_name!());
    bft_after_nil_precommit(true);
}

#[test]
fn crosslink_bft_nil_quorum_preserves_the_previous_proposal() {
    set_test_name(function_name!());
    bft_after_nil_precommit(false);
}

#[path = "crosslink/fuzz.rs"]
mod fuzz;

#[path = "crosslink/stale_race.rs"]
mod stale_race;

#[path = "crosslink/feedback.rs"]
mod feedback;

/// The height at which BFT starts under TWELVE_SEATS_PARAMETERS.
const TWELVE_SEATS_ACTIVATION: u32 = 20 + REORG_LIMIT + 1;

/// The chain's length, genesis included, once BFT has started under TWELVE_SEATS_PARAMETERS.
const TWELVE_SEATS_LENGTH: usize = TWELVE_SEATS_ACTIVATION as usize + 1;

/// Crosslink parameters for twelve seats: a dozen funded bonds land by
/// the roster height, 20, and BFT starts at the first height more than
/// the reorganization limit above it.
const TWELVE_SEATS_PARAMETERS: zcash_primitives::bft::ZcashCrosslinkParameters = zcash_primitives::bft::ZcashCrosslinkParameters {
    bootstrap: zcash_primitives::bft::BftBootstrap::FromChain { activation_height: 0, roster_offset: 20, finality_offset: TWELVE_SEATS_ACTIVATION },
    active_roster_max_n: 12,
    ..HARNESS_PARAMETERS
};

/// Each seat's stake. Rewards start at the finality height, so every snapshot below it holds
/// exactly this much per seat.
const SEAT_STAKE: u64 = 100_000_000;

/// What `twelve_seats_scene` built.
struct TwelveSeats {
    /// The eleven synthetic finalizers, in roster order.
    finalizers: Vec<u16>,
    /// The node first, then the synthetic finalizers, as `bft_proposer` takes them.
    member_pub_keys: Vec<([u8; 32], u64)>,
    /// The roster cap the scene's network runs.
    active_roster_max_n: usize,
    /// The blocks loaded after the bonds, which include every height above the roster height.
    pow: Vec<Arc<Block>>,
    /// At the last block loaded, for scenarios that extend the chain.
    gen: BlockGen,
    miner: Address,
}

/// Bonds the node and eleven synthetic finalizers at equal stake on `network` and loads blocks up
/// to BFT activation, so the node runs BFT from height 1 with twelve equal seats, of which a quorum
/// is nine: eight are exactly two thirds. The synthetic finalizers are picked so that the node
/// proposes at each `(height, round)` in `node_proposes` exactly when its flag says so.
fn twelve_seats_scene(tf: &mut TF, network: Network, node_proposes: &[((u64, u32), bool)]) -> TwelveSeats {
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let active_roster_max_n = network.crosslink_parameters().active_roster_max_n;
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);

    let node = node_finalizer().identity(&test_chain_id());
    let members_with = |finalizers: &[u16]| -> Vec<([u8; 32], u64)> {
        std::iter::once((node.0, SEAT_STAKE))
            .chain(finalizers.iter().map(|&k| (synthetic_finalizer_identity(k.into()), SEAT_STAKE)))
            .collect()
    };
    // A fixed sequence of candidate sets, so the scene is the same on every run.
    let mut lcg: u64 = 1;
    let finalizers: Vec<u16> = (0..10_000)
        .find_map(|_| {
            let mut picked: Vec<u16> = Vec::new();
            while picked.len() < 11 {
                lcg = lcg.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let k = u16::try_from((lcg >> 33) % u64::from(SYNTHETIC_FINALIZERS_MAX_N)).expect("below the synthetic finalizer count");
                if !picked.contains(&k) {
                    picked.push(k);
                }
            }
            let members = members_with(&picked);
            node_proposes
                .iter()
                .all(|&((height, round), is_node)| (bft_proposer(&members, active_roster_max_n, height, round) == Some(node.0)) == is_node)
                .then_some(picked)
        })
        .expect("some eleven synthetic finalizers put the proposer where asked");
    // Roster order, which is the order a certificate's signatures are in.
    let roster_order = bft_roster(&members_with(&finalizers), active_roster_max_n);
    let mut finalizers = finalizers;
    finalizers.sort_by_key(|&k| roster_order.iter().position(|pub_key| pub_key.0 == synthetic_finalizer_identity(k.into())));

    let addresses = std::iter::once(node_finalizer())
        .chain(finalizers.iter().map(|&k| fixture_finalizer(synthetic_finalizer_seed(k.into()).as_bytes())));
    let bonds: Vec<Arc<Transaction>> = bond_coins(tf, &mut gen, 12)
        .iter()
        .zip(addresses)
        .enumerate()
        .map(|(i, (coin, finalizer))| {
            staking_tx_create_bond_funded(&gen, format!("twelve-seats-bond-{i}").as_bytes(), finalizer, SEAT_STAKE, coin)
        })
        .collect();
    let height = |gen: &BlockGen| gen.tip.coinbase_height().expect("generated blocks have a height").0;
    assert!(height(&gen) < 20, "the bonds land by the roster height");
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &bonds), 0);
    let mut pow = Vec::new();
    while height(&gen) < TWELVE_SEATS_ACTIVATION {
        let block = gen.next_block(&miner);
        tf.push_instr_load_pow(&block, 0);
        pow.push(block);
    }
    let member_pub_keys = members_with(&finalizers);
    TwelveSeats { finalizers, member_pub_keys, active_roster_max_n, pow, gen, miner }
}

impl TwelveSeats {
    /// The active roster, in roster order: whom a certificate's bits name.
    fn roster(&self) -> Vec<PubKeyID> {
        bft_roster(&self.member_pub_keys, self.active_roster_max_n)
    }

    /// The synthetic finalizer that proposes at `height` and `round`, or TF_BFT_THE_NODE.
    fn proposer(&self, height: u64, round: u32) -> u64 {
        let proposer = bft_proposer(&self.member_pub_keys, self.active_roster_max_n, height, round).expect("a roster has a proposer");
        match self.member_pub_keys.iter().position(|(pub_key, _)| *pub_key == proposer) {
            Some(0) => TF_BFT_THE_NODE,
            Some(i) => self.finalizers[i - 1].into(),
            None => unreachable!("the proposer is a member"),
        }
    }

    fn pow_at(&self, height: u32) -> &Arc<Block> {
        self.pow
            .iter()
            .find(|b| b.coinbase_height().map(|h| h.0) == Some(height))
            .expect("the scene loaded that height")
    }

    /// The sigma blocks above `snapshot`: the headers of a TFC finalizing it.
    fn tail_above(&self, snapshot: u32) -> Vec<Arc<Block>> {
        let sigma = TWELVE_SEATS_PARAMETERS.bc_confirmation_depth_sigma as u32;
        (snapshot + 1..=snapshot + sigma).map(|h| self.pow_at(h).clone()).collect()
    }

    /// The BFT genesis the node decides at activation, finalizing the roster height.
    fn genesis(&self) -> TFC {
        bft_proposal(&TWELVE_SEATS_PARAMETERS, 0, FatPointerToTFC::null(), 0, &self.tail_above(20))
    }

    /// A valid height-1 proposal, on the genesis, finalizing `snapshot`.
    fn height_1_proposal(&self, snapshot: u32) -> TFC {
        let parent = FatPointerToTFC::from_parts(self.genesis().blake3_hash(), BftHeight64(0), 0, Certificate::EMPTY);
        bft_proposal(&TWELVE_SEATS_PARAMETERS, 1, parent, 0, &self.tail_above(snapshot))
    }

    /// The seeds of the first `n` synthetic finalizers in roster order.
    fn seeds(&self, n: usize) -> Vec<String> {
        self.finalizers[..n].iter().map(|&k| synthetic_finalizer_seed(k.into())).collect()
    }
}

/// The live Tenderlink engine decides on more than two thirds of the stake. Eight of twelve seats
/// of `SEAT_STAKE` are exactly two thirds and decide nothing; the ninth decides.
#[test]
fn crosslink_live_bft_quorum_is_strict() {
    set_test_name(function_name!());
    let mut tf = TF::new(&TWELVE_SEATS_PARAMETERS);
    let scene = twelve_seats_scene(&mut tf, regtest_network(&TWELVE_SEATS_PARAMETERS), &[((1, 0), false), ((2, 0), false)]);
    let proposer_1 = u16::try_from(scene.proposer(1, 0)).expect("the node does not propose height 1");
    let proposer_2 = u16::try_from(scene.proposer(2, 0)).expect("the node does not propose height 2");

    // Height 1's block finalizes 60.
    let block_1 = scene.height_1_proposal(60);
    let value_1 = bft_proposal_value(&block_1);
    let id_1 = bft_value_id(&value_1);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_bft_recv_proposal(proposer_1, 1, 0, -1, 0, &value_1, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(0, 1, 0, Some(&id_1), 0);
    for &k in &scene.finalizers[..9] {
        tf.push_instr_bft_recv_vote(k, TF_BFT_PRECOMMIT, 1, 0, &id_1, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(2, 0, None, 0);

    // Height 2's roster is the stake at 60. Its proposal cites height 1 with the nine precommits
    // that decided it.
    let seeds = scene.seeds(9);
    let seeds: Vec<&[u8]> = seeds.iter().map(|seed| seed.as_bytes()).collect();
    let decided_1 = signed_fat_pointer(&block_1, 1, 0, &scene.roster(), &seeds, &VoteNamespace::NIL);
    let block_2 = bft_proposal(&TWELVE_SEATS_PARAMETERS, 2, decided_1, 0, &scene.tail_above(80));
    let value_2 = bft_proposal_value(&block_2);
    let id_2 = bft_value_id(&value_2);
    tf.push_instr_bft_recv_proposal(proposer_2, 2, 0, -1, 0, &value_2, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(0, 2, 0, Some(&id_2), 0);
    for &k in &scene.finalizers[..8] {
        tf.push_instr_bft_recv_vote(k, TF_BFT_PRECOMMIT, 2, 0, &id_2, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(3, 0, None, SHOULD_FAIL);
    for &k in &scene.finalizers[8..9] {
        tf.push_instr_bft_recv_vote(k, TF_BFT_PRECOMMIT, 2, 0, &id_2, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(3, 0, None, 0);

    test_bytes(tf.write_to_bytes());
}

/// A PoW block's fat pointer must be a certificate for the TFC it names, and a BFT proposal's
/// previous-block pointer one for its parent. The node decides BFT height 1 through its own engine
/// on nine of twelve precommits; then one PoW block per malformed certificate for that block is
/// offered at the same height, each refused, and one with an honest certificate, accepted. A
/// height-2 proposal is refused when its previous-block pointer carries forged signatures and
/// accepted when it carries the certificate.
#[test]
fn crosslink_fat_pointer_certificates_are_checked() {
    fat_pointer_certificates_scene(function_name!(), CertificateBlocks::Loaded);
}

/// `getblocktemplate`'s proposal mode refuses a block with each of the malformed certificates, as the
/// node refuses the block itself, and says why. The control proposes only the honest one, which it
/// answers as valid.
#[test]
fn crosslink_block_proposal_with_a_malformed_certificate_is_refused() {
    fat_pointer_certificates_scene(function_name!(), CertificateBlocks::Proposed { malformed: true });
}

#[test]
fn crosslink_block_proposal_with_a_malformed_certificate_is_refused_control() {
    fat_pointer_certificates_scene(function_name!(), CertificateBlocks::Proposed { malformed: false });
}

/// What `fat_pointer_certificates_scene` does with its PoW blocks before it loads the honest one.
enum CertificateBlocks {
    /// Loads the malformed ones.
    Loaded,
    /// Asks the node about the honest one as a block proposal, and first about the `malformed` ones.
    Proposed { malformed: bool },
}

/// Asks `getblocktemplate` whether the node would accept `block`.
fn push_block_proposal(tf: &mut TF, block: &Block, flags: u32) {
    let data = hex::encode(block.zcash_serialize_with_signatures().expect("a block serializes"));
    tf.push_instr_call_rpc("getblocktemplate", &format!(r#"[{{"mode":"proposal","data":"{data}"}}]"#), flags);
}

fn fat_pointer_certificates_scene(test_name: &'static str, blocks: CertificateBlocks) {
    set_test_name(test_name);
    let mut tf = TF::new(&TWELVE_SEATS_PARAMETERS);
    let mut scene = twelve_seats_scene(&mut tf, regtest_network(&TWELVE_SEATS_PARAMETERS), &[((1, 0), false)]);
    let proposer = u16::try_from(scene.proposer(1, 0)).expect("the node does not propose");

    let block_1 = scene.height_1_proposal(40);
    let value = bft_proposal_value(&block_1);
    let id = bft_value_id(&value);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_bft_recv_proposal(proposer, 1, 0, -1, 0, &value, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(0, 1, 0, Some(&id), 0);
    for &k in &scene.finalizers[..9] {
        tf.push_instr_bft_recv_vote(k, TF_BFT_PRECOMMIT, 1, 0, &id, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(2, 0, None, 0);

    let namespace = zebra_state::new_network::bft::namespace_for_bft_height(&[], BftHeight64(1));
    let seeds = scene.seeds(11);
    let seeds: Vec<&[u8]> = seeds.iter().map(|seed| seed.as_bytes()).collect();
    let template = |height: u64, round_bits: u32| -> [u8; 44] {
        let mut template = [0u8; 44];
        template[..32].copy_from_slice(&block_1.blake3_hash().0);
        template[32..40].copy_from_slice(&height.to_le_bytes());
        template[40..44].copy_from_slice(&round_bits.to_le_bytes());
        template
    };
    let decided = template(1, 0x8000_0000);
    let roster = scene.roster();
    let honest = certificate_over(decided, &roster, &seeds[..9], &namespace);

    // A bitmap names each seat once, in roster order, so a duplicate or a disorder cannot be
    // written; the nearest is each signature under another signer's bit. A bit past the roster's
    // end is refused by the roster cap at every height (`crosslink_certificate_naming_a_seat_past_the_roster_is_refused`).
    let mut swapped = honest.clone();
    let mut signatures = honest.certificate.signatures().to_vec();
    signatures.reverse();
    swapped.certificate = Certificate::from_parts(*honest.certificate.signer_bitmap(), signatures).expect("the same bitmap and count");
    let mut other_round = honest.clone();
    other_round.vote_for_block_without_finalizer_public_key[40] = 1;
    let bad_signature = with_signature_flipped(&honest, 4);
    let forged = (0..honest.certificate.len()).fold(honest.clone(), |pointer, i| with_signature_flipped(&pointer, i));

    let malformed: [(&str, FatPointerToTFC); 8] = [
        ("no signatures", certificate_over(decided, &roster, &[], &namespace)),
        ("signatures under each other's bits", swapped),
        ("eight of twelve, exactly two thirds", certificate_over(decided, &roster, &seeds[..8], &namespace)),
        ("the wrong height", certificate_over(template(2, 0x8000_0000), &roster, &seeds[..9], &namespace)),
        ("a round other than the one signed", other_round),
        ("the commit bit clear", certificate_over(template(1, 0), &roster, &seeds[..9], &namespace)),
        ("a bad signature", bad_signature),
        ("another vote namespace", certificate_over(decided, &roster, &seeds[..9], &VoteNamespace([1; 32]))),
    ];
    let miner = scene.miner.clone();
    for (defect, certificate) in &malformed {
        // Why a proposal with it is refused. The certificate history already refuses the first ones;
        // the rest are refused for the certificate, not because it cannot be checked yet.
        let reason = match *defect {
            "no signatures" | "the wrong height" | "the commit bit clear" => "invalidpointerhistory",
            _ => "or-does-not-carry-a-valid-certificate",
        };
        let mut sibling = scene.gen.clone();
        sibling.next_block(&miner);
        let block = point_tip_at_bft(&mut sibling, certificate);
        match blocks {
            CertificateBlocks::Loaded => tf.push_instr_load_pow(&block, SHOULD_FAIL),
            CertificateBlocks::Proposed { malformed: true } => {
                push_block_proposal(&mut tf, &block, SHOULD_FAIL);
                tf.push_instr_expect_rejection_reason(reason, 0);
            }
            CertificateBlocks::Proposed { malformed: false } => {}
        }
    }
    scene.gen.next_block(&miner);
    let honest_block = point_tip_at_bft(&mut scene.gen, &honest);
    if matches!(blocks, CertificateBlocks::Proposed { .. }) {
        push_block_proposal(&mut tf, &honest_block, 0);
        tf.push_instr_expect_pow_chain_length(TWELVE_SEATS_LENGTH, 0);
    }
    tf.push_instr_load_pow(&honest_block, 0);
    tf.push_instr_expect_pow_chain_length(TWELVE_SEATS_LENGTH + 1, 0);
    tf.push_instr_expect_pow_tip(&honest_block.hash(), 0);

    // A height-2 proposal citing height 1 by hash, with forged signatures or with a certificate.
    let height_2 = |previous: FatPointerToTFC| {
        let block = bft_proposal(&TWELVE_SEATS_PARAMETERS, 2, previous, 0, &scene.tail_above(60));
        TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(block, BftHeight64(2), 0, Certificate::EMPTY))
    };
    tf.push_instr_check_pos(&height_2(forged), SHOULD_FAIL);
    tf.push_instr_check_pos(&height_2(honest), 0);

    test_bytes(tf.write_to_bytes());
}

/// A fork can preserve fin and still exceed Zebra's rollback limit (#79).
/// No BFT decision here depends on either arm, so neither case triggers B4.
#[test]
fn crosslink_pow_reorg_limit_is_independent_of_bft_conflict() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (mut best, miner, pow) = bonded_pow_chain_for(&mut tf, 148 - BONDED_SHIFT);
    let mut pointer = FatPointerToTFC::null();
    let snapshot = 100 - (1 + BONDED_SHIFT);
    let mut height = 0;
    let genesis = next_signed_pos(&mut height, &mut pointer, &pow[snapshot + 1..=snapshot + 3]);
    push_decided_pos(&mut tf, &genesis, 0);
    let extend = |branch: &mut BlockGen, address: &Address| {
        branch.next_block(address);
        point_tip_at_bft(branch, &pointer)
    };
    tf.push_instr_load_pow(&extend(&mut best, &miner), 0); // 149, common to all branches
    let mut early = best.clone();
    let mut late = best.clone();
    tf.push_instr_load_pow(&extend(&mut best, &miner), 0); // 150, common to the two eligible branches
    let mut eligible = best.clone();
    tf.push_instr_load_pow(&extend(&mut best, &miner), 0);
    let other = diagram_fork_miner();
    tf.push_instr_load_pow(&extend(&mut early, &other), 0); // accepted while within the limit
    for _ in 152..=150 + REORG_LIMIT {
        tf.push_instr_load_pow(&extend(&mut best, &miner), 0);
    }
    // Now a switch at 149 would require replacing one block more than the limit. Try a
    // previously known fork and a branch discovered only at this point.
    tf.push_instr_load_pow(&extend(&mut early, &other), SHOULD_DEFER); // missing parent
    let third = Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash([3; 20]));
    tf.push_instr_load_pow(&extend(&mut late, &third), SHOULD_FAIL); // already committed this height
    tf.push_instr_expect_rejection_reason("OrphanedBlock", 0);
    tf.push_instr_expect_pow_tip(&best.tip.hash(), 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[snapshot].hash()), 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    for _ in 151..=151 + REORG_LIMIT {
        tf.push_instr_load_pow(&extend(&mut eligible, &other), 0);
    }
    tf.push_instr_expect_pow_tip(&eligible.tip.hash(), 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[snapshot].hash()), 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_node_alive(0);
    test_bytes(tf.write_to_bytes());
}

/// Siblings point at the same TFC through two valid, different quorums.
/// B wins by work and is finalized. TFC 2 carries A's certificate for TFC 1.
/// Each chain must keep its own exact certificate across restart.
#[test]
fn crosslink_pointer_histories_across_reorg_and_restart() {
    set_test_name(function_name!());
    // This scenario moves over a thousand PoW blocks from the non-finalized to
    // the finalized database at once. Give that debug-build write its own bound.
    zebrad::crosslink::TEST_READ_OPTIONS.lock().unwrap().verdict_wait = Duration::from_secs(15 * 60);
    let params = &TWELVE_SEATS_PARAMETERS;
    let network = regtest_network(params);
    let mut tf = TF::new(params);
    let mut scene = twelve_seats_scene(&mut tf, network, &[((1, 0), false)]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let keys = scene.seeds(10);
    let keys: Vec<_> = keys.iter().map(|k| k.as_bytes()).collect();
    let namespace = |h| zebra_state::new_network::bft::namespace_for_bft_height(&[], BftHeight64(h));
    let first = scene.height_1_proposal(40);
    let genesis = first.previous_block_fat_ptr.clone();
    let a = signed_fat_pointer(&first, 1, 0, &scene.roster(), &keys[..9], &namespace(1));
    let b = signed_fat_pointer(&first, 1, 0, &scene.roster(), &keys[1..], &namespace(1));
    assert_ne!(a.certificate, b.certificate);
    push_decided_pos(&mut tf, &TFCAndFatPointerToItWrap(TFCAndFatPointerToIt {
        block: first, fat_ptr: a.clone(),
    }), 0);

    let miner = scene.miner.clone();
    scene.gen.next_block(&miner);
    let leaf = |pointer| Leaf::from_pointer(pointer).unwrap();
    let mut pow = History::new(Layer::Pow);
    let mut sibling = pow.clone();
    sibling.extend(Some(leaf(&a))).unwrap();
    pow.extend(Some(leaf(&b))).unwrap();
    assert_ne!(pow.root(), sibling.root());
    let left = point_tip_with_history(&mut scene.gen.clone(), &a, sibling.root());
    let right = point_tip_with_history(&mut scene.gen, &b, pow.root());
    assert_eq!(left.header.previous_block_hash, right.header.previous_block_hash);
    assert_ne!(left.hash(), right.hash());
    // Keep the hash, swap only the certificate. Both quorums are valid.
    let swapped = Arc::new(Block { fat_pointer_to_tfc: b.clone(), ..left.as_ref().clone() });
    tf.push_instr_load_pow(&swapped, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("InvalidChainHistoryBlockTxAuthCommitment", 0);
    tf.push_instr_load_pow(&left, 0);
    tf.push_instr_expect_pow_tip(&left.hash(), 0);
    tf.push_instr_load_pow(&right, 0);

    let mut tail = Vec::new();
    for _ in 0..params.bc_confirmation_depth_sigma {
        scene.gen.next_block(&miner);
        if tail.is_empty() {
            // This would be a perfectly valid root on A, but the parent is B.
            let switched = point_tip_with_history(&mut scene.gen.clone(), &a, sibling.root());
            tf.push_instr_load_pow(&switched, SHOULD_FAIL);
        }
        let child = point_tip_with_history(&mut scene.gen, &b, pow.root());
        tf.push_instr_load_pow(&child, 0);
        tail.push(child);
    }
    let second = bft_proposal(params, 2, a.clone(), 0, &tail);
    let bft_root = |certificate| {
        let mut bft = History::new(Layer::Bft);
        bft.extend(Some(leaf(&genesis))).unwrap();
        bft.extend(Some(leaf(certificate))).unwrap();
        bft.root()
    };
    assert_eq!(second.fat_pointer_history_root, bft_root(&a));
    // Correctly signed but with no history, or that of the wrong branch or layer.
    for root in [[0; 32], bft_root(&b), sibling.root()] {
        let block = TFC { fat_pointer_history_root: root, ..second.clone() };
        let fat_ptr = signed_fat_pointer(&block, 2, 0, &scene.roster(), &keys[..9], &namespace(2));
        push_decided_pos(&mut tf, &TFCAndFatPointerToItWrap(TFCAndFatPointerToIt {
            block, fat_ptr,
        }), SHOULD_FAIL);
        tf.push_instr_expect_pos_chain_length(2, 0);
    }
    let cert = signed_fat_pointer(&second, 2, 0, &scene.roster(), &keys[..9], &namespace(2));
    // The hash binds the parent's certificate, so B's in A's place makes a TFC that nobody signed.
    let swapped = TFC { previous_block_fat_ptr: b.clone(), ..second.clone() };
    assert_ne!(swapped.blake3_hash(), second.blake3_hash());
    push_decided_pos(&mut tf, &TFCAndFatPointerToItWrap(TFCAndFatPointerToIt {
        block: swapped, fat_ptr: cert.clone(),
    }), SHOULD_FAIL);
    tf.push_instr_expect_pos_chain_length(2, 0);
    push_decided_pos(&mut tf, &TFCAndFatPointerToItWrap(TFCAndFatPointerToIt {
        block: second, fat_ptr: cert.clone(),
    }), 0);
    scene.gen.next_block(&miner);
    pow.extend(Some(leaf(&cert))).unwrap();
    let tip = point_tip_with_history(&mut scene.gen, &cert, pow.root());
    tf.push_instr_load_pow(&tip, 0);
    tf.push_instr_expect_finalized_tip(Some(&right.hash()), 0);
    tf.push_instr_restart(false);
    tf.push_instr_expect_pow_tip(&tip.hash(), 0);
    tf.push_instr_expect_finalized_tip(Some(&right.hash()), 0);
    tf.push_instr_expect_pos_chain_length(3, 0);
    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    test_bytes(tf.write_to_bytes());
}

/// BFT records every predecessor, the genesis included. PoW cites 0 then 2.
#[test]
fn crosslink_pointer_histories_genesis_proposal_and_skip() {
    set_test_name(function_name!());
    // Finality writes retained PoW blocks; allow the debug database write to finish.
    zebrad::crosslink::TEST_READ_OPTIONS.lock().unwrap().verdict_wait = Duration::from_secs(15 * 60);
    let params = &TWELVE_SEATS_PARAMETERS;
    let mut tf = TF::new(params);
    let mut scene = twelve_seats_scene(&mut tf, regtest_network(params), &[((1, 0), false)]);
    let leaf = |pointer| Leaf::from_pointer(pointer).unwrap();
    let seeds = scene.seeds(9);
    let keys: Vec<_> = seeds.iter().map(|key| key.as_bytes()).collect();
    let namespace = |h| zebra_state::new_network::bft::namespace_for_bft_height(&[], BftHeight64(h));

    let first = scene.height_1_proposal(60);
    let genesis = first.previous_block_fat_ptr.clone();
    let mut bft = History::new(Layer::Bft);
    bft.extend(Some(leaf(&genesis))).unwrap();
    assert_eq!(first.fat_pointer_history_root, bft.root());
    let id = bft_value_id(&bft_proposal_value(&first));
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_bft_recv_proposal(u16::try_from(scene.proposer(1, 0)).unwrap(), 1, 0, -1, 0, &bft_proposal_value(&first), 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(0, 1, 0, Some(&id), 0);
    for &k in &scene.finalizers[..9] {
        tf.push_instr_bft_recv_vote(k, TF_BFT_PRECOMMIT, 1, 0, &id, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_pos_chain_length(2, 0);

    let a = signed_fat_pointer(&first, 1, 0, &scene.roster(), &keys, &namespace(1));
    bft.extend(Some(leaf(&a))).unwrap();
    let second = bft_proposal(params, 2, a.clone(), 0, &scene.tail_above(80));
    assert_eq!(second.fat_pointer_history_root, bft.root());
    let b = signed_fat_pointer(&second, 2, 2, &scene.roster(), &keys, &namespace(2));
    push_decided_pos(&mut tf, &TFCAndFatPointerToItWrap(TFCAndFatPointerToIt {
        block: second, fat_ptr: b.clone(),
    }), 0);
    tf.push_instr_expect_pos_chain_length(3, 0);

    let mut pow = History::new(Layer::Pow);
    pow.extend(Some(leaf(&genesis))).unwrap();
    scene.gen.next_block(&scene.miner);
    tf.push_instr_load_pow(&point_tip_with_history(&mut scene.gen, &genesis, pow.root()), 0);
    scene.gen.next_block(&scene.miner);
    let mut backfilled = pow.clone();
    backfilled.extend(Some(leaf(&a))).unwrap();
    backfilled.extend(Some(leaf(&b))).unwrap();
    let wrong = point_tip_with_history(&mut scene.gen.clone(), &b, backfilled.root());
    tf.push_instr_load_pow(&wrong, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("InvalidChainHistoryBlockTxAuthCommitment", 0);
    pow.extend(Some(leaf(&b))).unwrap();
    let tip = point_tip_with_history(&mut scene.gen, &b, pow.root());
    tf.push_instr_load_pow(&tip, 0);
    tf.push_instr_expect_pow_tip(&tip.hash(), 0);
    let fin = scene.pow_at(80).hash();
    tf.push_instr_expect_finalized_tip(Some(&fin), 0);
    tf.push_instr_restart(false);
    tf.push_instr_expect_pow_tip(&tip.hash(), 0);
    tf.push_instr_expect_finalized_tip(Some(&fin), 0);
    tf.push_instr_expect_pos_chain_length(3, 0);
    test_bytes(tf.write_to_bytes());
}

/// A block naming its parent's TFC must repeat its parent's signer set, and the repeat adds
/// nothing to the history.
#[test]
fn crosslink_pointer_histories_repeat_the_parents_certificate() {
    set_test_name(function_name!());
    // Finality writes retained PoW blocks; allow the debug database write to finish.
    zebrad::crosslink::TEST_READ_OPTIONS.lock().unwrap().verdict_wait = Duration::from_secs(15 * 60);
    let params = &TWELVE_SEATS_PARAMETERS;
    let mut tf = TF::new(params);
    let mut scene = twelve_seats_scene(&mut tf, regtest_network(params), &[((1, 0), false)]);
    let first = scene.height_1_proposal(40);
    let seeds = scene.seeds(10);
    let keys: Vec<_> = seeds.iter().map(|key| key.as_bytes()).collect();
    let namespace = zebra_state::new_network::bft::namespace_for_bft_height(&[], BftHeight64(1));
    let a = signed_fat_pointer(&first, 1, 0, &scene.roster(), &keys[..9], &namespace);
    let b = signed_fat_pointer(&first, 1, 0, &scene.roster(), &keys[1..], &namespace);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    push_decided_pos(&mut tf, &TFCAndFatPointerToItWrap(TFCAndFatPointerToIt {
        block: first, fat_ptr: a.clone(),
    }), 0);
    let root = |pointer| {
        let mut pow = History::new(Layer::Pow);
        pow.extend(Some(Leaf::from_pointer(pointer).unwrap())).unwrap();
        pow.root()
    };
    scene.gen.next_block(&scene.miner);
    tf.push_instr_load_pow(&point_tip_at_bft(&mut scene.gen, &a), 0);
    scene.gen.next_block(&scene.miner);
    let switched = point_tip_with_history(&mut scene.gen.clone(), &b, root(&b));
    tf.push_instr_load_pow(&switched, SHOULD_FAIL);
    let missing = point_tip_with_history(&mut scene.gen.clone(), &a, History::new(Layer::Pow).root());
    tf.push_instr_load_pow(&missing, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("InvalidChainHistoryBlockTxAuthCommitment", 0);
    let repeat = point_tip_with_history(&mut scene.gen, &a, root(&a));
    tf.push_instr_load_pow(&repeat, 0);
    tf.push_instr_expect_pow_tip(&repeat.hash(), 0);
    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    test_bytes(tf.write_to_bytes());
}

/// The block commitment binds the certificate's signers.
/// Nine of twelve seats is a quorum, so several signer sets can certify
/// the same TFC. Swapping a pointer leaves the block hash unchanged (#417).
/// Validation must still detect a different certificate under the old commitment.
/// The node decides BFT height 1 through its own engine on nine precommits. The PoW block
/// carries the nine-signer certificate, and two copies keep its header, hence its commitment, but
/// carry a certificate over the same vote from another valid signer set: the nine after the first
/// signer, and all ten. Each copy is a quorum in roster order under the right namespace, so
/// it passes the certificate check (`admit_fat_pointer`) and every other rule, and only the
/// commitment check can refuse it: that is what makes these copies isolate the binding. Each copy is
/// refused with the commitment error and the honest block accepted.
#[test]
fn crosslink_fat_pointer_binding_covers_the_signers() {
    set_test_name(function_name!());
    let mut tf = TF::new(&TWELVE_SEATS_PARAMETERS);
    let CertifiedTip { honest, other_signers, honest_block, copies } =
        twelve_seats_certified_tip(&mut tf, regtest_network(&TWELVE_SEATS_PARAMETERS));
    for (certificate, copy) in other_signers.iter().zip(&copies) {
        assert_eq!(certificate.vote_for_block_without_finalizer_public_key, honest.vote_for_block_without_finalizer_public_key);
        assert_ne!(certificate.certificate, honest.certificate);
        assert_eq!(copy.header.commitment_bytes, honest_block.header.commitment_bytes);
        assert_eq!(copy.hash(), honest_block.hash());
        tf.push_instr_load_pow(copy, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason("InvalidChainHistoryBlockTxAuthCommitment", 0);
        tf.push_instr_expect_pow_chain_length(TWELVE_SEATS_LENGTH, 0);
    }
    tf.push_instr_load_pow(&honest_block, 0);
    tf.push_instr_expect_pow_chain_length(TWELVE_SEATS_LENGTH + 1, 0);
    tf.push_instr_expect_pow_tip(&honest_block.hash(), 0);
    for copy in &copies {
        tf.push_instr_load_pow(copy, ANY_OUTCOME);
        tf.push_instr_expect_pow_chain_length(TWELVE_SEATS_LENGTH + 1, 0);
        tf.push_instr_expect_pow_tip(&honest_block.hash(), 0);
    }
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// What `twelve_seats_certified_tip` built.
struct CertifiedTip {
    /// The nine-signer certificate of BFT height 1 the node decided on.
    honest: FatPointerToTFC,
    /// Two other certificates of the same vote: the nine after the first signer, and all ten.
    other_signers: [FatPointerToTFC; 2],
    /// The PoW block just above activation citing `honest`, its commitment over that certificate.
    honest_block: Arc<Block>,
    /// `honest_block` with each of `other_signers` in place of its certificate, and so the same
    /// header bytes and hash.
    copies: Vec<Arc<Block>>,
}

/// On `twelve_seats_scene`, the node decides BFT height 1 through its own engine on nine
/// precommits, and the next PoW block cites the decision with the nine-signer certificate.
fn twelve_seats_certified_tip(tf: &mut TF, network: Network) -> CertifiedTip {
    let mut scene = twelve_seats_scene(tf, network, &[((1, 0), false)]);
    let proposer = u16::try_from(scene.proposer(1, 0)).expect("the node does not propose");

    let block_1 = scene.height_1_proposal(40);
    let value = bft_proposal_value(&block_1);
    let id = bft_value_id(&value);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_bft_recv_proposal(proposer, 1, 0, -1, 0, &value, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(0, 1, 0, Some(&id), 0);
    for &k in &scene.finalizers[..9] {
        tf.push_instr_bft_recv_vote(k, TF_BFT_PRECOMMIT, 1, 0, &id, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(2, 0, None, 0);

    let namespace = zebra_state::new_network::bft::namespace_for_bft_height(&[], BftHeight64(1));
    let seeds = scene.seeds(10);
    let seeds: Vec<&[u8]> = seeds.iter().map(|seed| seed.as_bytes()).collect();
    let roster = scene.roster();
    let honest = signed_fat_pointer(&block_1, 1, 0, &roster, &seeds[..9], &namespace);
    let other_signers = [
        signed_fat_pointer(&block_1, 1, 0, &roster, &seeds[1..10], &namespace),
        signed_fat_pointer(&block_1, 1, 0, &roster, &seeds[..10], &namespace),
    ];

    let miner = scene.miner.clone();
    scene.gen.next_block(&miner);
    let honest_block = point_tip_at_bft(&mut scene.gen, &honest);
    // A copy has the honest block's hash, which leaves out the pointer (#417), so a scene loads
    // the copies first: once the node holds the honest block, a copy is a block it already has.
    let copies = other_signers.iter().map(|certificate| block_with_certificate(&honest_block, certificate.clone())).collect();
    CertifiedTip { honest, other_signers, honest_block, copies }
}

/// `block` with `pointer` in place of its fat pointer, every other byte the same.
fn block_with_certificate(block: &Arc<Block>, pointer: FatPointerToTFC) -> Arc<Block> {
    Arc::new(Block {
        fat_pointer_to_tfc: pointer,
        ..block.as_ref().clone()
    })
}

/// The twelve-seat scene up to the certified tip.
fn body_certificate_scene() -> (TF, CertifiedTip) {
    let mut tf = TF::new(&TWELVE_SEATS_PARAMETERS);
    let tip = twelve_seats_certified_tip(&mut tf, regtest_network(&TWELVE_SEATS_PARAMETERS));
    (tf, tip)
}

/// A block's certificate is a section of its body, after the header, and the header commits to
/// it through the root of the certificate history in `hashBlockCommitments`. A copy of the honest
/// block whose body carries
/// another valid certificate for the same decision keeps the header, hence the commitment and
/// the hash, and is refused for the commitment alone. The control loads a copy whose body
/// carries the committed certificate, rebuilt the same way.
fn body_certificate_against_its_commitment(name: &'static str, matches: bool) {
    set_test_name(name);
    let (mut tf, tip) = body_certificate_scene();
    let body = if matches { tip.honest.clone() } else { tip.other_signers[1].clone() };
    let copy = block_with_certificate(&tip.honest_block, body);
    assert_eq!(copy.header.commitment_bytes, tip.honest_block.header.commitment_bytes);
    assert_eq!(copy.header.zcash_serialize_to_vec().unwrap(), tip.honest_block.header.zcash_serialize_to_vec().unwrap());
    assert_eq!(copy.hash(), tip.honest_block.hash());

    if matches {
        tf.push_instr_load_pow(&copy, 0);
        tf.push_instr_expect_pow_chain_length(TWELVE_SEATS_LENGTH + 1, 0);
        tf.push_instr_expect_pow_tip(&tip.honest_block.hash(), 0);
    } else {
        tf.push_instr_load_pow(&copy, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason("InvalidChainHistoryBlockTxAuthCommitment", 0);
        tf.push_instr_expect_pow_chain_length(TWELVE_SEATS_LENGTH, 0);
    }
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_block_whose_body_certificate_is_not_the_committed_one_is_refused() {
    body_certificate_against_its_commitment(function_name!(), false);
}

#[test]
fn crosslink_block_whose_body_certificate_is_not_the_committed_one_is_refused_control() {
    body_certificate_against_its_commitment(function_name!(), true);
}

/// The body check (`block_check_body`) first holds the block's certificate section to the active
/// roster's seats: a copy of the honest block whose bitmap also names position 12, the first bit
/// past the twelve seats, is refused there, before any certificate or commitment check.
/// The control's copy carries ten, all real, and fails only the commitment.
fn header_check_counts_the_body_certificate(name: &'static str, over_the_cap: bool) {
    set_test_name(name);
    let (mut tf, tip) = body_certificate_scene();
    let mut body = tip.other_signers[1].clone();
    if over_the_cap {
        let seats = TWELVE_SEATS_PARAMETERS.active_roster_max_n;
        let mut signed: Vec<_> = body.certificate.iter().map(|(i, signature)| (i, signature.clone())).collect();
        signed.push((seats, body.certificate.signatures()[0].clone()));
        body.certificate = Certificate::from_signers(signed).expect("position 12 is in the bitmap's 128 seats");
        assert!(!body.certificate.fits_active_roster(&TWELVE_SEATS_PARAMETERS));
    }
    let copy = block_with_certificate(&tip.honest_block, body);

    tf.push_instr_load_pow(&copy, SHOULD_FAIL);
    if over_the_cap {
        tf.push_instr_expect_rejection_reason("past the 12 seats of the active roster", 0);
    } else {
        tf.push_instr_expect_rejection_reason("InvalidChainHistoryBlockTxAuthCommitment", 0);
    }
    tf.push_instr_expect_pow_chain_length(TWELVE_SEATS_LENGTH, 0);
    tf.push_instr_load_pow(&tip.honest_block, 0);
    tf.push_instr_expect_pow_chain_length(TWELVE_SEATS_LENGTH + 1, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// A block has the 16-byte signer bitmap of its certificate, and one signature per set bit follows
/// the block: a peer's copy of the honest block with one bit more set than it has signatures lacks
/// one at the end, and one with a bit fewer has one left over. Neither parses, so each is refused
/// and its peer dropped; the honest block then commits from another peer. The control serves the
/// honest block's own bytes under the same claim, and it commits.
fn certificate_bits_against_its_signatures(name: &'static str, bits: Option<CertificateBits>) {
    set_test_name(name);
    let (mut tf, tip) = body_certificate_scene();
    let mut bytes = tip.honest_block.zcash_serialize_with_signatures().expect("a block serializes");
    let section = tip.honest_block.header.zcash_serialize_to_vec().expect("a header serializes").len()
        + zcash_primitives::bft::BFT_INFO_SIZE;
    let bitmap = tip.honest.certificate.signer_bitmap();
    assert_eq!(bytes[section..section + bitmap.len()], bitmap[..], "the bitmap follows the vote, with no length before it");
    let positions: Vec<usize> = tip.honest.certificate.positions().collect();
    let flip = match bits {
        None => None,
        Some(CertificateBits::OneMore) => (0..TWELVE_SEATS_PARAMETERS.active_roster_max_n).find(|i| !positions.contains(i)),
        Some(CertificateBits::OneFewer) => positions.last().copied(),
    };
    if let Some(position) = flip {
        bytes[section + position / 8] ^= 1 << (position % 8);
        assert!(Block::zcash_deserialize_with_signatures(&bytes[..]).is_err(), "the bits no longer count the signatures, so they do not parse");
    }

    let claim = StpClaim::of(&tip.honest_block).expect("a generated block has a height");
    tf.push_instr_recv_pow_claimed(claim, &bytes, 0, if bits.is_some() { SHOULD_FAIL } else { 0 });
    if bits.is_some() {
        tf.push_instr_expect_rejection_reason("Failed to deserialize block", 0);
        tf.push_instr_expect_pow_chain_length(TWELVE_SEATS_LENGTH, 0);
        tf.push_instr_recv_pow(&tip.honest_block, 1, 0);
    }
    tf.push_instr_expect_pow_chain_length(TWELVE_SEATS_LENGTH + 1, 0);
    tf.push_instr_expect_pow_tip(&tip.honest_block.hash(), 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// How `certificate_bits_against_its_signatures` miscounts the signatures.
#[derive(Clone, Copy)]
enum CertificateBits {
    /// A clear bit within the seats set.
    OneMore,
    /// The last signer's bit cleared.
    OneFewer,
}

#[test]
fn crosslink_certificate_with_a_bit_more_than_its_signatures_is_refused() {
    certificate_bits_against_its_signatures(function_name!(), Some(CertificateBits::OneMore));
}

#[test]
fn crosslink_certificate_with_a_bit_fewer_than_its_signatures_is_refused() {
    certificate_bits_against_its_signatures(function_name!(), Some(CertificateBits::OneFewer));
}

#[test]
fn crosslink_certificate_with_a_bit_more_than_its_signatures_is_refused_control() {
    certificate_bits_against_its_signatures(function_name!(), None);
}

/// A certificate names its signers by bit, and a bit is a seat of the height's roster: the bitmap
/// has 128 seats, so it has bits past a roster with fewer members than the network's seats. The node imports BFT height 1 of the four-member scene with a certificate
/// whose bitmap also names position 4, past the roster's end but within the seats, so only the
/// roster's length refuses it. The control imports the three synthetic finalizers' certificate
/// alone, which is accepted: their bits are their roster positions, around the node's.
fn decision_naming_a_seat_past_the_roster(name: &'static str, past_the_roster: bool) {
    set_test_name(name);
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let (height, block, mut fat_ptr) = bft_rounds_decisions(&scene, 20, 1).remove(0);
    let roster = scene.roster();
    assert!(roster.len() < BFT_ROUNDS_PARAMETERS.active_roster_max_n, "a seat past the roster is inside the bitmap");
    let signers: Vec<usize> = scene.finalizers.iter()
        .map(|&k| roster.iter().position(|member| member.0 == synthetic_finalizer_identity(k.into())).expect("a member"))
        .collect();
    let mut positions: Vec<usize> = fat_ptr.certificate.positions().collect();
    assert_eq!(positions, { let mut sorted = signers.clone(); sorted.sort(); sorted }, "each signer's bit is its roster position");
    if past_the_roster {
        let mut signed: Vec<_> = fat_ptr.certificate.iter().map(|(i, signature)| (i, signature.clone())).collect();
        signed.push((roster.len(), fat_ptr.certificate.signatures()[0].clone()));
        fat_ptr.certificate = Certificate::from_signers(signed).expect("position 4 is in the bitmap's 128 seats");
        assert!(fat_ptr.certificate.fits_active_roster(&BFT_ROUNDS_PARAMETERS), "within the seats, so the roster cap does not refuse it");
        positions.push(roster.len());
        assert_eq!(fat_ptr.certificate.positions().collect::<Vec<_>>(), positions);
    }
    push_scene_decision(&mut tf, &(height, block, fat_ptr), if past_the_roster { SHOULD_FAIL } else { 0 });
    tf.push_instr_expect_pos_chain_length(if past_the_roster { 1 } else { 2 }, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_certificate_naming_a_seat_past_the_roster_is_refused() {
    decision_naming_a_seat_past_the_roster(function_name!(), true);
}

#[test]
fn crosslink_certificate_naming_a_seat_past_the_roster_is_refused_control() {
    decision_naming_a_seat_past_the_roster(function_name!(), false);
}

#[test]
fn crosslink_header_check_counts_the_body_certificate_signatures() {
    header_check_counts_the_body_certificate(function_name!(), true);
}

#[test]
fn crosslink_header_check_counts_the_body_certificate_signatures_control() {
    header_check_counts_the_body_certificate(function_name!(), false);
}

/// The lock gives way to a later quorum: locked on B in round 0, the node holds a fresh A in round
/// 1 and prevotes nil, but every other finalizer prevotes A, which is a quorum without the node.
/// The node must then precommit A, locking on it in round 1. A node that held its round-0 lock
/// against a later quorum could never join a decision the rest had reached.
#[test]
fn crosslink_bft_node_locked_on_a_value_precommits_a_later_quorum() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false, false]);
    assert!(
        3 * (scene.total_stake - scene.node_stake) > 2 * scene.total_stake,
        "the synthetic finalizers are a quorum without the node"
    );
    let (value_a, id_b) = bft_lock_on_b_then_round_1(&mut tf, &scene);
    let id_a = bft_value_id(&value_a);
    let proposer_1 = u16::try_from(scene.proposer(1, 1)).expect("the node does not propose round 1");

    tf.push_instr_bft_recv_proposal(proposer_1, 1, 1, -1, 0, &value_a, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(0, 1, 1, None, 0);

    for k in scene.finalizers {
        tf.push_instr_bft_recv_vote(k, 0, 1, 1, &id_a, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(1, 1, 1, Some(&id_a), 0);
    tf.push_instr_expect_bft_sent(1, 1, 1, Some(&id_b), SHOULD_FAIL);

    test_bytes(tf.write_to_bytes());
}

/// An imported certificate carrying a signature that does not verify is refused without
/// changing the decided chain.
#[test]
fn crosslink_load_pos_refuses_a_certificate_with_a_bad_signature() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);

    let block = scene.height_1_proposal(20);
    let seeds: Vec<String> = scene.finalizers.iter().map(|&k| synthetic_finalizer_seed(k.into())).collect();
    let seeds: Vec<&[u8]> = seeds.iter().map(|seed| seed.as_bytes()).collect();
    let fat_ptr = with_signature_flipped(&signed_fat_pointer(&block, 1, 0, &scene.roster(), &seeds, &VoteNamespace::NIL), 0);

    let data = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block, fat_ptr });
    tf.push_instr_load_pos(&data, SHOULD_FAIL);
    // Every import is held to the quorum, whose check verifies each signature it counts, so a
    // bad signature is refused there, before the separate signature check.
    tf.push_instr_expect_rejection_reason("the fat pointer is not a valid certificate for BFT height 1", 0);
    tf.push_instr_expect_pos_chain_length(1, 0);
    test_bytes(tf.write_to_bytes());
}

/// A decision already decided at its height is refused as exactly that, not by a check against
/// the next height's roster, and changes nothing.
#[test]
fn crosslink_load_pos_of_an_already_decided_height_is_refused_as_decided() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[false]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);

    let block = scene.height_1_proposal(20);
    let seeds: Vec<String> = scene.finalizers.iter().map(|&k| synthetic_finalizer_seed(k.into())).collect();
    let seeds: Vec<&[u8]> = seeds.iter().map(|seed| seed.as_bytes()).collect();
    let fat_ptr = signed_fat_pointer(&block, 1, 0, &scene.roster(), &seeds, &VoteNamespace::NIL);
    let data = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block, fat_ptr });

    tf.push_instr_load_pos(&data, 0);
    tf.push_instr_expect_pos_chain_length(2, 0);
    tf.push_instr_load_pos(&data, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("decided already with this block", 0);
    tf.push_instr_expect_pos_chain_length(2, 0);
    test_bytes(tf.write_to_bytes());
}

/// On a network that bootstraps BFT from the chain, genesis is the block every node derives:
/// one finalizing any other height is refused, however well its headers chain. Its nil roster
/// lets any empty certificate pass, so nothing else would tell it apart.
#[test]
fn crosslink_load_pos_refuses_a_genesis_that_is_not_the_chains() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let network = regtest_network(&BFT_ROUNDS_PARAMETERS);
    let miner = TestKey::new(b"crosslink test miner").address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    // Short of the finality height, so the node has not derived genesis itself yet.
    let mut pow = Vec::new();
    while gen.tip.coinbase_height().expect("generated blocks have a height").0 < 40 {
        let block = gen.next_block(&miner);
        tf.push_instr_load_pow(&block, 0);
        pow.push(block);
    }
    // Well-formed sigma headers, but above height 30 rather than the roster height.
    let sigma = BFT_ROUNDS_PARAMETERS.bc_confirmation_depth_sigma as u32;
    let tail: Vec<Arc<Block>> = (31..=30 + sigma)
        .map(|h| pow.iter().find(|b| b.coinbase_height().map(|bh| bh.0) == Some(h)).expect("loaded").clone())
        .collect();
    let fake = bft_proposal(&BFT_ROUNDS_PARAMETERS, 0, FatPointerToTFC::null(), 0, &tail);
    let fat_ptr = FatPointerToTFC::from_parts(fake.blake3_hash(), BftHeight64(0), 0, Certificate::EMPTY);
    let data = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block: fake, fat_ptr });

    tf.push_instr_load_pos(&data, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("PoS validation = Fail", 0);
    tf.push_instr_expect_pos_chain_length(0, 0);
    test_bytes(tf.write_to_bytes());
}

// # Supplied BFT with a roster
//
// A scene that supplies its TFCs (HARNESS_PARAMETERS) still has a roster from the BFT
// genesis on, as a real network does. A scene not testing BFT behaviour bonds one finalizer,
// SUPPLIED_FINALIZER, before the genesis's snapshot. As the whole roster it signs every certificate
// alone and proposes every round, whatever rewards do to its stake, so the writer signs everything
// when the file is written. Scenes about quorums, signer lists or proposer choice keep rosters of
// their own (BFT_ROUNDS_PARAMETERS, `crosslink_fat_pointer_binding_covers_the_signature_list`).
//
// The signatures are made under the namespace `[0; 32]`, which is the node's for a height with no
// slashfork scheduled at or below it (`namespace_for_bft_height`). The node refuses a decision
// signed otherwise.

/// The synthetic finalizer a supplied-BFT scene bonds, and its bond.
const SUPPLIED_FINALIZER: u64 = 0;
const SUPPLIED_STAKE: u64 = 100_000_000;

/// How much higher a scene's `pow[0]` is after `bonded_start` than at the block after the PoW
/// genesis, where scenes started before they had a roster: `pow[i]` is at height
/// `i + 1 + BONDED_SHIFT`.
const BONDED_SHIFT: usize = 3;

/// The start of a supplied-BFT scene: loads a block mined to the test miner, one whose reward
/// funds a bond, a block bonding SUPPLIED_FINALIZER, and one more. Returns the generator at that last
/// block, which the scene treats as its first, so even a BFT genesis whose headers start at it
/// finalizes the bond: its snapshot is the bond block.
fn bonded_start(tf: &mut TF, network: Network) -> BlockGen {
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let coin = bond_coins(tf, &mut gen, 1)[0];
    let finalizer = fixture_finalizer(synthetic_finalizer_seed(SUPPLIED_FINALIZER).as_bytes());
    let bond = staking_tx_create_bond_funded(&gen, b"supplied-bond", finalizer, SUPPLIED_STAKE, &coin);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[bond]), 0);
    tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    let height = gen.tip.coinbase_height().expect("generated blocks have a height").0 as usize;
    assert_eq!(height, 1 + BONDED_SHIFT, "BONDED_SHIFT names where the bond block lands");
    gen
}

/// As `next_pos_at_round`, with the certificate SUPPLIED_FINALIZER signs. The genesis's is empty:
/// its roster is the stake it finalizes, which no one voted with before it.
fn next_signed_pos_at_round(
    cur_bft_height: &mut u32,
    cur_fat_ptr: &mut FatPointerToTFC,
    pow_blocks: &[Arc<Block>],
    round: u32,
) -> TFCAndFatPointerToItWrap {
    let unsigned = create_pos_and_ptr_to_finalize_pow_at_round(*cur_bft_height, cur_fat_ptr.clone(), pow_blocks, round);
    let bft = if *cur_bft_height == 0 {
        unsigned
    } else {
        let seed = synthetic_finalizer_seed(SUPPLIED_FINALIZER);
        let fat_ptr = signed_fat_pointer(&unsigned.0.block, u64::from(*cur_bft_height), round, &roster_of(&[seed.as_bytes()]), &[seed.as_bytes()], &VoteNamespace::NIL);
        TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block: unsigned.0.block, fat_ptr })
    };
    *cur_bft_height += 1;
    *cur_fat_ptr = bft.0.fat_ptr.clone();
    bft
}

/// `next_signed_pos_at_round` at round 1, as `next_pos` is.
fn next_signed_pos(cur_bft_height: &mut u32, cur_fat_ptr: &mut FatPointerToTFC, pow_blocks: &[Arc<Block>]) -> TFCAndFatPointerToItWrap {
    next_signed_pos_at_round(cur_bft_height, cur_fat_ptr, pow_blocks, 1)
}

/// Loads `bft`, a decided TFC and its certificate.
fn push_decided_pos(tf: &mut TF, bft: &TFCAndFatPointerToItWrap, flags: u32) {
    tf.push_instr_load_pos(bft, flags);
}

/// The finalizers scenes bond to, by the keys they derive: synthetic finalizers and other
/// fixtures by seed, and the node by its secret. A generated block that first bonds to one
/// publishes its version-0 hot key too (`with_fixture_certificates`), as a finalizer must before
/// its stake holds a seat (D7).
static FIXTURE_FINALIZERS: std::sync::Mutex<Vec<zebra_state::new_network::bft::NodeFinalizerKeys>> = std::sync::Mutex::new(Vec::new());

fn register_fixture_finalizer(keys: zebra_state::new_network::bft::NodeFinalizerKeys) -> zcash_primitives::bft::FinalizerAddress {
    let identity = keys.identity();
    let address = zcash_primitives::bft::FinalizerAddress::of(&keys.cold_identity);
    let mut fixtures = FIXTURE_FINALIZERS.lock().unwrap();
    if !fixtures.iter().any(|held| held.identity() == identity) {
        fixtures.push(keys);
    }
    address
}

/// The version-0 hot key of the fixture finalizer whose identity is `identity`, if it is one.
fn fixture_hot_key(identity: PubKeyID) -> Option<zcash_primitives::bft::scheme::PublicKey> {
    FIXTURE_FINALIZERS.lock().unwrap().iter().find(|keys| keys.identity() == identity).and_then(|keys| keys.hot_keys.public_key(0))
}

/// Each member of `roster` with its fixture hot key, in roster order.
fn fixture_roster_keys(roster: &[PubKeyID]) -> Vec<(PubKeyID, zcash_primitives::bft::scheme::PublicKey)> {
    roster.iter().map(|&identity| (identity, fixture_hot_key(identity).expect("a roster's members are fixtures"))).collect()
}

/// The identity and hot key at each position of `keys`, as a certificate's verifier takes them.
fn member_of<'a>(keys: &'a [(PubKeyID, zcash_primitives::bft::scheme::PublicKey)]) -> impl Fn(usize) -> Option<(PubKeyID, &'a zcash_primitives::bft::scheme::PublicKey)> + 'a {
    |position| keys.get(position).map(|(identity, key)| (*identity, key))
}

/// The address of the fixture finalizer named `seed`, whose hot key a generated block certifies
/// when it first bonds to it.
fn fixture_finalizer(seed: &[u8]) -> zcash_primitives::bft::FinalizerAddress {
    register_fixture_finalizer(zebrad::crosslink::test_format::test_finalizer_keys(seed))
}

/// The node's own finalizer keys, from the secret the harness configures it with.
fn node_finalizer_keys() -> zebra_state::new_network::bft::NodeFinalizerKeys {
    zebrad::crosslink::test_format::test_node_finalizer_keys(&zebrad::crosslink::test_finalizer_secret(TEST_NODE_FINALIZER_SEED.as_bytes()))
}

/// The node's address, as `fixture_finalizer`'s: a block bonding to it certifies its hot key.
fn node_finalizer() -> zcash_primitives::bft::FinalizerAddress {
    register_fixture_finalizer(node_finalizer_keys())
}

/// `txs`, each bond to a fixture finalizer not in `certified` followed by a transaction publishing
/// that finalizer's version-0 hot key, for a block at `height` on `network`.
fn with_fixture_certificates(
    network: &Network,
    height: BlockHeight,
    certified: &mut Vec<PubKeyID>,
    txs: &[Arc<Transaction>],
) -> Vec<Arc<Transaction>> {
    // Sign the certificates this block needs at once.
    let fixtures: Vec<_> = {
        let held = FIXTURE_FINALIZERS.lock().unwrap();
        txs.iter()
            .filter_map(|tx| tx.staking_action().and_then(|action| action.target_finalizer_address()))
            .filter(|target| !certified.contains(&target.identity(&test_chain_id())))
            .filter_map(|target| held.iter().find(|keys| keys.identity() == target.identity(&test_chain_id())).cloned())
            .collect()
    };
    std::thread::scope(|scope| {
        for keys in &fixtures {
            scope.spawn(move || zebrad::crosslink::test_format::test_certify(keys, 0));
        }
    });
    let mut out = Vec::with_capacity(txs.len());
    for tx in txs {
        out.push(tx.clone());
        let Some(target) = tx.staking_action().and_then(|action| action.target_finalizer_address()) else { continue };
        if certified.contains(&target.identity(&test_chain_id())) {
            continue;
        }
        let fixture = FIXTURE_FINALIZERS.lock().unwrap().iter().find(|keys| keys.identity() == target.identity(&test_chain_id())).cloned();
        if let Some(keys) = fixture {
            assert_eq!(keys.chain_id, network.genesis_hash().0, "fixtures are on the scenes' chain");
            let certificate = zebrad::crosslink::test_format::test_certify(&keys, 0);
            out.push(hot_key_tx(NetworkUpgrade::current(network, height), certificate));
            certified.push(target.identity(&test_chain_id()));
        }
    }
    out
}

/// Loads a block whose reward funds a bond, then a block mined to `key` that makes the bond,
/// to the fixture finalizer named `seed`: an identity publishes a hot key only while it has stake.
/// The finalizer is not a registered fixture, so no certificate follows the bond.
/// Returns the PoW chain's length after that block.
fn bond_to_fixture(tf: &mut TF, gen: &mut BlockGen, key: &TestKey, seed: &[u8]) -> usize {
    let coin = bond_coins(tf, gen, 1)[0];
    let target = zebrad::crosslink::test_format::test_finalizer_address(seed);
    let bond = staking_tx_create_bond_funded(gen, &[b"bond to ", seed].concat(), target, 100_000_000, &coin);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&key.address(), &[bond]), 0);
    gen.tip.coinbase_height().expect("generated blocks have a height").0 as usize + 1
}

/// A transaction carrying `certificate` alone: a hot-key certificate authorizes itself, so it needs
/// no input, output or bond signature, and moves no value.
fn hot_key_tx(upgrade: NetworkUpgrade, certificate: zcash_primitives::bft::hot_key::HotKeyCertificate) -> Arc<Transaction> {
    Arc::new(Transaction::test_v7_with_staking(
        upgrade,
        Vec::new(),
        Vec::new(),
        LockTime::unlocked(),
        BlockHeight(0),
        Some(zcash_primitives::transaction::StakingAction::PublishHotKey(Arc::new(certificate))),
    ))
}

/// The certificate the cold key of the fixture finalizer named `seed` signs for its hot
/// key of `key_version` on the chain `chain_id`.
fn fixture_hot_key_certificate(seed: &[u8], chain_id: [u8; 32], key_version: u64) -> zcash_primitives::bft::hot_key::HotKeyCertificate {
    zebrad::crosslink::test_format::test_certify(&zebrad::crosslink::test_format::test_finalizer_keys_on(seed, chain_id), key_version)
}

/// What a scene's second hot-key certificate gets wrong.
#[derive(Clone, Copy, PartialEq)]
enum HotKeyDefect {
    /// Its version is below the one in force (D5: a certificate must raise it).
    StaleVersion,
    /// A byte of its cold signature is flipped.
    BadColdSignature,
    /// A byte of its intent commitment (`BLAKE3(r)`) is flipped after the cold key signed it.
    WrongIntentCommitment,
    /// It names another chain's genesis block.
    WrongChain,
    /// It is a sound certificate for an identity with no stake: no bond targets it and its bank
    /// is empty.
    NoStake,
}

/// A bond targets an identity, then a PoW block publishes a certificate for its hot key of version
/// 2, its first (a first certificate may be of any version). A second block publishes another
/// certificate for the identity, with `defect`, and is refused for it; the control's second
/// certificate is a sound version 3, and is accepted. For `NoStake` the identity earns commission
/// into its bank and its bond is then redelegated away, so it has stake by its bank alone and the
/// control's certificate is taken for that; the refused certificate is for another identity, which
/// has neither bond nor bank.
fn hot_key_certificate_scene(name: &'static str, defect: HotKeyDefect, control: bool) {
    set_test_name(name);
    const SEED: &[u8] = b"hot-key finalizer";
    const UNSTAKED_SEED: &[u8] = b"unstaked hot-key finalizer";
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let network = regtest_network(&HARNESS_PARAMETERS);
    let chain_id = network.genesis_hash().0;
    let key = TestKey::new(b"crosslink test miner");
    let miner_addr = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    tf.push_instr_load_pow(&gen.tip, 0);
    let bonded = bond_to_fixture(&mut tf, &mut gen, &key, SEED);
    let bond = gen.tip.transactions[1].clone();

    let first = fixture_hot_key_certificate(SEED, chain_id, 2);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner_addr, &[hot_key_tx(gen.next_upgrade(), first)]), 0);
    let mut length = bonded + 1;
    tf.push_instr_expect_pow_chain_length(length, 0);

    if defect == HotKeyDefect::NoStake {
        // The identity, keyed and bonded, earns commission into its bank for a few blocks; then
        // its only bond moves to another finalizer, which leaves the bank as its stake.
        const EARNING_BLOCKS: usize = 3;
        for _ in 0..EARNING_BLOCKS {
            tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
        }
        let redelegate = staking_tx_redelegate(
            gen.next_upgrade(),
            &[b"bond to ", SEED].concat(),
            zebrad::crosslink::test_format::test_finalizer_address(SEED),
            zebrad::crosslink::test_format::test_finalizer_address(b"redelegated hot-key finalizer"),
            &bond,
        );
        tf.push_instr_load_pow(&gen.next_block_with_txs(&miner_addr, &[redelegate]), 0);
        length += EARNING_BLOCKS + 1;
        tf.push_instr_expect_pow_chain_length(length, 0);
    }

    let second = if control {
        fixture_hot_key_certificate(SEED, chain_id, 3)
    } else {
        match defect {
            HotKeyDefect::StaleVersion => fixture_hot_key_certificate(SEED, chain_id, 1),
            HotKeyDefect::BadColdSignature => {
                let mut certificate = fixture_hot_key_certificate(SEED, chain_id, 3);
                certificate.cold_signature.body_mut()[7] ^= 1;
                certificate
            }
            HotKeyDefect::WrongIntentCommitment => {
                let mut certificate = fixture_hot_key_certificate(SEED, chain_id, 3);
                certificate.intent_commitment[0] ^= 1;
                certificate
            }
            HotKeyDefect::WrongChain => fixture_hot_key_certificate(SEED, [0xee; 32], 3),
            HotKeyDefect::NoStake => fixture_hot_key_certificate(UNSTAKED_SEED, chain_id, 3),
        }
    };
    let block = gen.next_block_with_txs(&miner_addr, &[hot_key_tx(gen.next_upgrade(), second)]);
    if control {
        tf.push_instr_load_pow(&block, 0);
        tf.push_instr_expect_pow_chain_length(length + 1, 0);
    } else {
        tf.push_instr_load_pow(&block, SHOULD_FAIL);
        let unstaked = format!("UnstakedHotKeyCertificate {{ identity: {:?} }}", zebrad::crosslink::test_format::test_finalizer_identity(UNSTAKED_SEED));
        let stale = format!("StaleHotKeyCertificate {{ identity: {:?}, key_version: 1, in_force: 2 }}", zebrad::crosslink::test_format::test_finalizer_identity(SEED));
        tf.push_instr_expect_rejection_reason(
            match defect {
                HotKeyDefect::StaleVersion => &stale,
                HotKeyDefect::BadColdSignature | HotKeyDefect::WrongIntentCommitment => "its cold signature does not verify",
                HotKeyDefect::WrongChain => "it names another chain",
                HotKeyDefect::NoStake => &unstaked,
            },
            0,
        );
        tf.push_instr_expect_pow_chain_length(length, 0);
    }
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// The kept fixture intent counters (`test_format::FIXTURE_INTENT_COUNTERS`): each fixture's cold
/// seed and key on regtest's chain, ground afresh, as Rust lines to paste into that table.
/// `cargo nextest run --cargo-profile release-iter -p zebrad --test crosslink --run-ignored only
/// --no-capture crosslink_print_fixture_intent_counters`.
#[test]
#[ignore]
fn crosslink_print_fixture_intent_counters() {
    use zcash_primitives::bft::{cold_sign::ColdSigner, hot_key::node_cold_seed, identity::ColdIdentity};
    let chain_id = zebrad::crosslink::test_format::test_chain_id();
    let secrets = zebrad::crosslink::test_format::kept_fixture_secrets();
    let lines: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = secrets
            .iter()
            .map(|secret| {
                scope.spawn(move || {
                    let cold_seed = node_cold_seed(secret);
                    let cold_key = zebrad::crosslink::test_format::test_node_finalizer_keys(secret).cold_signer.cold_key();
                    let counter = ColdIdentity::derive(&cold_seed, &chain_id, &cold_key).intent_counter;
                    format!("    ({:?}, {counter}),", <[u8; 8]>::try_from(&secret[..8]).unwrap())
                })
            })
            .collect();
        handles.into_iter().map(|handle| handle.join().unwrap()).collect()
    });
    for line in lines {
        println!("{line}");
    }
}

/// Every kept fixture counter still passes the stamp for its fixture's key, so the table is
/// current; otherwise fixtures grind (slowly, but to the same identities) and this names the
/// table to print again.
#[test]
fn crosslink_fixture_intent_counters_pass_the_stamp() {
    use zcash_primitives::bft::{cold_sign::ColdSigner, hot_key::node_cold_seed, identity::ColdIdentity};
    let chain_id = zebrad::crosslink::test_format::test_chain_id();
    let secrets = zebrad::crosslink::test_format::kept_fixture_secrets();
    std::thread::scope(|scope| {
        for secret in &secrets {
            scope.spawn(move || {
                let cold_seed = node_cold_seed(secret);
                let cold_key = zebrad::crosslink::test_format::test_node_finalizer_keys(secret).cold_signer.cold_key();
                let kept = zebrad::crosslink::test_format::fixture_intent_counter(secret, chain_id)
                    .and_then(|counter| ColdIdentity::from_intent_counter(&cold_seed, &chain_id, &cold_key, counter));
                assert!(
                    kept.is_some(),
                    "no kept counter passes for the fixture secret {}: print FIXTURE_INTENT_COUNTERS again \
                     (crosslink_print_fixture_intent_counters)",
                    hex::encode(&secret[..8]),
                );
            });
        }
    });
}

#[test]
fn crosslink_hot_key_certificate_of_a_stale_version_is_refused() {
    hot_key_certificate_scene(function_name!(), HotKeyDefect::StaleVersion, false);
}

#[test]
fn crosslink_hot_key_certificate_of_a_stale_version_is_refused_control() {
    hot_key_certificate_scene(function_name!(), HotKeyDefect::StaleVersion, true);
}

#[test]
fn crosslink_hot_key_certificate_with_a_bad_cold_signature_is_refused() {
    hot_key_certificate_scene(function_name!(), HotKeyDefect::BadColdSignature, false);
}

#[test]
fn crosslink_hot_key_certificate_with_a_bad_cold_signature_is_refused_control() {
    hot_key_certificate_scene(function_name!(), HotKeyDefect::BadColdSignature, true);
}

#[test]
fn crosslink_hot_key_certificate_with_a_wrong_intent_commitment_is_refused() {
    hot_key_certificate_scene(function_name!(), HotKeyDefect::WrongIntentCommitment, false);
}

#[test]
fn crosslink_hot_key_certificate_with_a_wrong_intent_commitment_is_refused_control() {
    hot_key_certificate_scene(function_name!(), HotKeyDefect::WrongIntentCommitment, true);
}

#[test]
fn crosslink_hot_key_certificate_for_another_chain_is_refused() {
    hot_key_certificate_scene(function_name!(), HotKeyDefect::WrongChain, false);
}

#[test]
fn crosslink_hot_key_certificate_for_another_chain_is_refused_control() {
    hot_key_certificate_scene(function_name!(), HotKeyDefect::WrongChain, true);
}

#[test]
fn crosslink_hot_key_certificate_for_an_identity_without_stake_is_refused() {
    hot_key_certificate_scene(function_name!(), HotKeyDefect::NoStake, false);
}

#[test]
fn crosslink_hot_key_certificate_for_an_identity_without_stake_is_refused_control() {
    hot_key_certificate_scene(function_name!(), HotKeyDefect::NoStake, true);
}

/// A finalizer, which a bond targets, has its node prepare the request for its hot key of version 2
/// (`NodeFinalizerKeys::prepare_hot_key_certificate`); a custody holding only the cold seed signs
/// it, as the offline signer does; the node completes it (`submit_cold_signed`), and a PoW block
/// publishes the certificate, which is accepted: the control. In the other scene the custody
/// signs the request for version 3 instead: the node refuses that response for this request, as
/// answering another request, and the certificate version 2's parts and that signature would make
/// is refused by consensus.
fn cold_sign_request_scene(name: &'static str, control: bool) {
    use zcash_primitives::bft::cold_sign::{ColdSignKind, ColdSigner, SeedColdSigner};
    set_test_name(name);
    const SEED: &[u8] = b"cold-sign finalizer";
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let network = regtest_network(&HARNESS_PARAMETERS);
    let chain_id = network.genesis_hash().0;
    let key = TestKey::new(b"crosslink test miner");
    let miner_addr = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    tf.push_instr_load_pow(&gen.tip, 0);
    let bonded = bond_to_fixture(&mut tf, &mut gen, &key, SEED);

    let keys = test_finalizer_keys_on(SEED, chain_id);
    let custody = SeedColdSigner::new(zcash_primitives::bft::hot_key::node_cold_seed(&test_finalizer_secret(SEED)));
    assert!(custody.knows_identity(chain_id, keys.cold_identity), "the custody holds the fixture's cold seed");
    let request = keys.prepare_hot_key_certificate(2).unwrap();
    let certificate = if control {
        let response = custody.sign_request(&request).unwrap();
        keys.submit_cold_signed(&request, &response).unwrap()
    } else {
        let other = custody.sign_request(&keys.prepare_hot_key_certificate(3).unwrap()).unwrap();
        let refused = keys.submit_cold_signed(&request, &other).unwrap_err();
        assert!(refused.contains("answers another request"), "the node takes a response only for its own request: {refused}");
        let ColdSignKind::HotKeyCertificate(unsigned) = request.kind.clone();
        unsigned.assemble(other.sig)
    };

    let block = gen.next_block_with_txs(&miner_addr, &[hot_key_tx(gen.next_upgrade(), certificate)]);
    if control {
        tf.push_instr_load_pow(&block, 0);
        tf.push_instr_expect_pow_chain_length(bonded + 1, 0);
    } else {
        tf.push_instr_load_pow(&block, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason("its cold signature does not verify", 0);
        tf.push_instr_expect_pow_chain_length(bonded, 0);
    }
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_hot_key_certificate_signed_for_another_cold_sign_request_is_refused() {
    cold_sign_request_scene(function_name!(), false);
}

#[test]
fn crosslink_hot_key_certificate_signed_for_another_cold_sign_request_is_refused_control() {
    cold_sign_request_scene(function_name!(), true);
}

/// The fixture finalizer named `seed`'s hot key of `key_version`, which signs as its
/// `test_finalizer_keys` hot keys do.
fn fixture_hot_secret(seed: &[u8], key_version: u32) -> zcash_primitives::bft::scheme::SecretKey {
    let hot_seed = zcash_primitives::bft::hot_key::node_hot_key_seed(&zebrad::crosslink::test_format::test_finalizer_secret(seed));
    zcash_primitives::bft::scheme::SecretKey::derive(zcash_primitives::bft::hot_key::NODE_HOT_KEY_SCHEME, &hot_seed, key_version)
        .expect("a hot key derives from any seed")
}

/// A reward conversion is authorized by the hot key its finalizer last published. A fixture
/// finalizer is bonded, which publishes its version-0 hot key, and earns commission into its
/// bank; a later block publishes its version-1 key. A conversion of its bank signed with version
/// 0, the key the certificate replaced, is refused, and so is one signed with another
/// finalizer's hot key, by the mempool at the tip and in a block. The control's conversion, signed
/// with version 1, is taken into the mempool and, mined, makes a bond targeting the finalizer.
fn reward_conversion_scene(name: &'static str, control: bool) {
    use zcash_primitives::transaction::StakingAction;
    set_test_name(name);
    const SEED: &[u8] = b"conversion-finalizer";
    const AMOUNT: u64 = 1;
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let network = regtest_network(&HARNESS_PARAMETERS);
    let chain_id = network.genesis_hash().0;
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    // The second pays the conversion's fee, so the mempool judges it on its authorization alone.
    let [coin, fee_coin] = <[_; 2]>::try_from(bond_coins(&mut tf, &mut gen, 2)).expect("two coins");

    let finalizer = fixture_finalizer(SEED);
    let bond = staking_tx_create_bond_funded(&gen, b"conversion-bond", finalizer, 100_000_000, &coin);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[bond]), 0);
    tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    let rotation = hot_key_tx(gen.next_upgrade(), fixture_hot_key_certificate(SEED, chain_id, 1));
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[rotation]), 0);

    let convert = |gen: &BlockGen, signer: &zcash_primitives::bft::scheme::SecretKey| {
        const NEW_BOND: &[u8] = b"conversion-new-bond";
        let unique_pubkey = bond_key_of(NEW_BOND);
        let action = StakingAction::ConvertFinalizerReward {
            unique_pubkey,
            signature: None,
            bond_salt: zcash_primitives::bft::BondSalt([0; 32]), tag: zcash_primitives::bft::BondTag([0; 32]),
            this_finalizer: finalizer.identity(&test_chain_id()),
            amount_zats: AMOUNT,
            last_conversion: TxId::NULL,
            finalizer_signature: zcash_primitives::bft::sign_finalizer_reward_conversion(
                signer,
                &chain_id,
                finalizer.identity(&test_chain_id()),
                &unique_pubkey,
                AMOUNT,
                TxId::NULL,
            )
            .expect("a hot key signs"),
        };
        funded_staking_tx(gen, Some(NEW_BOND), action, &fee_coin)
    };
    if control {
        let conversion = convert(&gen, &fixture_hot_secret(SEED, 1));
        let new_bond = conversion.staking_action().expect("a staking transaction").bond_key().expect("a bond action");
        tf.push_instr_submit_tx(&conversion, 0);
        tf.push_instr_expect_mempool_contains(&conversion, 0);
        tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[conversion]), 0);
        tf.push_instr_expect_bond(new_bond, TF_BOND_ACTIVE, TEST_STAKE_IGNORED, 0);
    } else {
        for signer in [fixture_hot_secret(SEED, 0), fixture_hot_secret(b"another finalizer", 0)] {
            let conversion = convert(&gen, &signer);
            tf.push_instr_submit_tx(&conversion, SHOULD_FAIL);
            tf.push_instr_expect_mempool_rejected(&conversion, 0);
            let block = gen.clone().next_block_with_txs(&miner, &[conversion]);
            tf.push_instr_load_pow_rejected(&block, "UnauthorizedRewardConversion");
        }
    }
    tf.push_instr_expect_staking_replay_matches(0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_reward_conversion_by_a_replaced_or_other_hot_key_is_refused() {
    reward_conversion_scene(function_name!(), false);
}

#[test]
fn crosslink_reward_conversion_by_a_replaced_or_other_hot_key_is_refused_control() {
    reward_conversion_scene(function_name!(), true);
}

/// The PoW height whose block publishes the rotating finalizer's certificate.
const HOT_KEY_ROTATION_HEIGHT: u32 = 50;

/// A fat pointer for `block` at `height`, round 0, signed by the scene's three synthetic finalizers
/// at their roster positions, `rotated` signing with its version-1 hot key and the others
/// with their version-0 hot keys.
fn scene_certificate_with_hot_key(scene: &BftRoundsScene, block: &TFC, height: u64, rotated: u16, hot: &zcash_primitives::bft::scheme::SecretKey) -> FatPointerToTFC {
    let roster = scene.roster();
    // The others' version-0 keys; the rotated finalizer's is `hot`.
    let keys: Vec<(usize, [u8; 32], Option<&zcash_primitives::bft::scheme::SecretKey>)> = scene
        .finalizers
        .iter()
        .map(|&k| {
            let identity = synthetic_finalizer_identity(k.into());
            let position = roster.iter().position(|member| member.0 == identity).expect("a scene's finalizers are members");
            let key = (k != rotated).then(|| zebrad::crosslink::test_format::test_finalizer_hot_key(synthetic_finalizer_seed(k.into()).as_bytes()));
            (position, identity, key)
        })
        .collect();
    let signers: Vec<(usize, [u8; 32], &zcash_primitives::bft::scheme::SecretKey)> =
        keys.iter().map(|(position, identity, key)| (*position, *identity, key.unwrap_or(hot))).collect();
    certificate_signed_by(block, height, &signers)
}

/// Validity per (identity, height): the PoW block at `HOT_KEY_ROTATION_HEIGHT` publishes a
/// synthetic finalizer's certificate for a hot key of version 1. Height h decides the block
/// at 20 + h, so the roster for height 30 comes from block 49, before the certificate, and names
/// the finalizer's version-0 hot key; the roster for height 31 comes from block 50 and names the new
/// key. Height 30's certificate is refused with the new key and taken with the old; height 31's is
/// refused with the old key. The control takes height 31 with the new key.
fn hot_key_rotation_scene(name: &'static str, control: bool) {
    set_test_name(name);
    let audit = std::env::var_os("CROSSLINK_TEST_HOT_KEY_EVIDENCE").is_some();
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let chain_id = regtest_network(&BFT_ROUNDS_PARAMETERS).genesis_hash().0;
    let hot = zcash_primitives::bft::scheme::SecretKey::derive(
        zcash_primitives::bft::hot_key::NODE_HOT_KEY_SCHEME,
        &[0x52; 32],
        1,
    )
    .expect("a hot key derives from any seed");
    let hot_public = hot.public_key();
    let certificate_tx = |height: u32, upgrade: NetworkUpgrade, finalizers: &[u16; 3]| {
        if height != HOT_KEY_ROTATION_HEIGHT {
            return Vec::new();
        }
        let keys = zebrad::crosslink::test_format::test_finalizer_keys(synthetic_finalizer_seed(finalizers[0].into()).as_bytes());
        assert_eq!(keys.chain_id, chain_id, "fixtures are on the scenes' chain");
        let certificate = zcash_primitives::bft::hot_key::HotKeyCertificate::sign(
            chain_id,
            1,
            hot_public.clone(),
            keys.cold_signer.key(),
            keys.cold_identity.intent_commitment,
        )
        .expect("the cold key signs");
        vec![hot_key_tx(upgrade, certificate)]
    };
    let scene = bft_rounds_scene_with_txs(&mut tf, &[false], BFT_ROUNDS_ACTIVATION, &certificate_tx);
    assert!(
        3 * (scene.total_stake - scene.node_stake) >= 2 * scene.total_stake,
        "the synthetic finalizers decide without the node",
    );
    let rotated = scene.finalizers[0];
    if audit {
        let identity = synthetic_finalizer_identity(rotated.into());
        println!("BFT_HOT_KEY_HARNESS_TARGET {}", blake3::hash(&identity));
    }
    let decided = bft_rounds_decisions(&scene, 21, 31);
    assert_eq!(decided[29].1.snapshot_block_hash().0, scene.pow_at(HOT_KEY_ROTATION_HEIGHT).hash().0, "height 30 decides the rotation's block");

    // The node decides the BFT genesis at activation, on a pass of its sync loop.
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_pos_chain_length(1, 0);
    for decision in &decided[..29] {
        push_scene_decision(&mut tf, decision, 0);
    }
    tf.push_instr_expect_pos_chain_length(30, 0);
    if audit {
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        tf.push_instr_expect_bft_step(30, 0, None, 0);
    }

    let (height_30, block_30, old_30) = &decided[29];
    if !control {
        let new_30 = scene_certificate_with_hot_key(&scene, block_30, *height_30, rotated, &hot);
        push_scene_decision(&mut tf, &(*height_30, block_30.clone(), new_30), SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason("the fat pointer is not a valid certificate for BFT height 30", 0);
        tf.push_instr_expect_pos_chain_length(30, 0);
    }
    push_scene_decision(&mut tf, &(*height_30, block_30.clone(), old_30.clone()), 0);
    tf.push_instr_expect_pos_chain_length(31, 0);
    if audit {
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        tf.push_instr_expect_bft_step(31, 0, None, 0);
    }

    let (height_31, block_31, old_31) = &decided[30];
    if control {
        let new_31 = scene_certificate_with_hot_key(&scene, block_31, *height_31, rotated, &hot);
        push_scene_decision(&mut tf, &(*height_31, block_31.clone(), new_31), 0);
        tf.push_instr_expect_pos_chain_length(32, 0);
    } else {
        push_scene_decision(&mut tf, &(*height_31, block_31.clone(), old_31.clone()), SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason("the fat pointer is not a valid certificate for BFT height 31", 0);
        tf.push_instr_expect_pos_chain_length(31, 0);
    }
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_hot_key_takes_effect_at_the_next_roster_snapshot() {
    hot_key_rotation_scene(function_name!(), false);
}

#[test]
fn crosslink_hot_key_takes_effect_at_the_next_roster_snapshot_control() {
    hot_key_rotation_scene(function_name!(), true);
}

/// A reorg reverts a certificate: below the fork a bond targets the identity; the main chain's next
/// block publishes version 2, then a longer fork that carries none becomes the best chain, so no
/// version is in force again and a version-1 certificate on the fork is taken. The control
/// publishes the same version-1 certificate on the main chain, over version 2, and it is refused.
fn hot_key_reorg_scene(name: &'static str, reorg: bool) {
    set_test_name(name);
    const SEED: &[u8] = b"hot-key finalizer";
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let network = regtest_network(&HARNESS_PARAMETERS);
    let chain_id = network.genesis_hash().0;
    let key = TestKey::new(b"crosslink test miner");
    let miner_addr = key.address();
    let other_miner = zcash_keys::address::Address::Transparent(
        zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]),
    );
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    tf.push_instr_load_pow(&gen.tip, 0);
    let bonded = bond_to_fixture(&mut tf, &mut gen, &key, SEED);
    let mut fork = gen.clone();

    let published = fixture_hot_key_certificate(SEED, chain_id, 2);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner_addr, &[hot_key_tx(gen.next_upgrade(), published)]), 0);
    tf.push_instr_expect_pow_chain_length(bonded + 1, 0);

    let lower = fixture_hot_key_certificate(SEED, chain_id, 1);
    if reorg {
        for _ in 0..2 {
            tf.push_instr_load_pow(&fork.next_block(&other_miner), 0);
        }
        tf.push_instr_expect_pow_chain_length(bonded + 2, 0);
        tf.push_instr_expect_pow_tip(&fork.tip.hash(), 0);
        tf.push_instr_load_pow(&fork.next_block_with_txs(&other_miner, &[hot_key_tx(fork.next_upgrade(), lower)]), 0);
        tf.push_instr_expect_pow_chain_length(bonded + 3, 0);
    } else {
        tf.push_instr_load_pow(&gen.next_block_with_txs(&miner_addr, &[hot_key_tx(gen.next_upgrade(), lower)]), SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason("StaleHotKeyCertificate", 0);
        tf.push_instr_expect_pow_chain_length(bonded + 1, 0);
    }
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_hot_key_certificate_reverted_by_a_reorg_is_no_longer_in_force() {
    hot_key_reorg_scene(function_name!(), true);
}

#[test]
fn crosslink_hot_key_certificate_reverted_by_a_reorg_is_no_longer_in_force_control() {
    hot_key_reorg_scene(function_name!(), false);
}

/// `certificate` in a transaction funded by `coin`, as the mempool takes it.
fn hot_key_tx_funded(
    gen: &BlockGen,
    certificate: zcash_primitives::bft::hot_key::HotKeyCertificate,
    coin: &IronwoodCoin,
) -> Arc<Transaction> {
    let publish = zcash_primitives::transaction::StakingAction::PublishHotKey(Arc::new(certificate));
    funded_staking_tx(gen, None, publish, coin)
}

/// A bond targets an identity, and its version-2 certificate is mined. Anyone may wrap that
/// certificate in a transaction of their own and send it to the mempool, which refuses it, as its
/// block would be: version 2 is in force. The identity's version-4 certificate is then taken, and mined from the
/// template. In the control the first certificate is a fresh version 3, which the mempool takes
/// and the version-4 one replaces. Either way the stale or older certificate cannot keep the
/// identity's newest out (before, both stayed in until they expired, refusing the newer one).
fn hot_key_mempool_scene(name: &'static str, control: bool) {
    set_test_name(name);
    const SEED: &[u8] = b"hot-key finalizer";
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let network = regtest_network(&HARNESS_PARAMETERS);
    let chain_id = network.genesis_hash().0;
    let key = TestKey::new(b"crosslink hot-key mempool payer");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    bond_to_fixture(&mut tf, &mut gen, &key, SEED);
    let coins = bond_coins(&mut tf, &mut gen, 2);

    let mined = fixture_hot_key_certificate(SEED, chain_id, 2);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[hot_key_tx(gen.next_upgrade(), mined.clone())]), 0);

    let first = hot_key_tx_funded(
        &gen,
        if control { fixture_hot_key_certificate(SEED, chain_id, 3) } else { mined },
        &coins[0],
    );
    if control {
        tf.push_instr_submit_tx(&first, 0);
        tf.push_instr_expect_mempool_contains(&first, 0);
    } else {
        tf.push_instr_submit_tx(&first, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason("has version 2, not above version 2 in force", 0);
        tf.push_instr_expect_mempool_absent(&first, 0);
    }

    let newest = hot_key_tx_funded(&gen, fixture_hot_key_certificate(SEED, chain_id, 4), &coins[1]);
    tf.push_instr_submit_tx(&newest, 0);
    tf.push_instr_expect_mempool_contains(&newest, 0);
    tf.push_instr_expect_mempool_absent(&first, 0);

    tf.push_instr_mine_from_template(0);
    tf.push_instr_expect_mempool_absent(&newest, 0);
    // Version 4 is in force now, so the first certificate is stale in both.
    tf.push_instr_submit_tx(&first, SHOULD_FAIL);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_hot_key_certificate_stale_in_the_mempool_does_not_block_a_newer_one() {
    hot_key_mempool_scene(function_name!(), false);
}

#[test]
fn crosslink_hot_key_certificate_stale_in_the_mempool_does_not_block_a_newer_one_control() {
    hot_key_mempool_scene(function_name!(), true);
}

/// The node's own certificate for its hot key of `key_version`, as its control call signs it.
fn node_hot_key_certificate(chain_id: [u8; 32], key_version: u64) -> zcash_primitives::bft::hot_key::HotKeyCertificate {
    let keys = node_finalizer_keys();
    assert_eq!(keys.chain_id, chain_id, "the node is on the scenes' chain");
    zebrad::crosslink::test_format::test_certify(&keys, key_version)
}

/// The PoW height whose header the BFT genesis of `bft_rounds_scene` carries last: the top of the
/// σ confirmations above the roster height. A certificate mined there is carried by a decided
/// block from BFT height 1 on; one mined above it is not, until a later decision's headers reach it.
const BFT_ROUNDS_GENESIS_TOP: u32 = 13;

/// `bft_rounds_scene` with `certificate` mined in the block at PoW height `at`.
fn bft_rounds_scene_with_certificate(tf: &mut TF, at: u32, certificate: zcash_primitives::bft::hot_key::HotKeyCertificate) -> BftRoundsScene {
    let txs_at = move |height: u32, upgrade: NetworkUpgrade, _: &[u16; 3]| {
        if height == at { vec![hot_key_tx(upgrade, certificate.clone())] } else { Vec::new() }
    };
    bft_rounds_scene_with_txs(tf, &[true], BFT_ROUNDS_ACTIVATION, &txs_at)
}

/// The node co-signs with a new hot key only once a decided BFT block carries the block that
/// mined its certificate, so every node at the height holds the key before a co-signature by it
/// arrives (Q16). Its version-1 certificate is mined at PoW height 14, above the headers the BFT
/// genesis carries: the node's height-1 proposal, under a roster that names version 0, carries no
/// co-signature. In the control the certificate is mined at height 13, the genesis carries it,
/// and the proposal is co-signed with version 1. In both the certificate is on the best chain and
/// not finalized (the finalized tip is height 12).
fn hot_key_cosigning_scene(name: &'static str, carried: bool) {
    set_test_name(name);
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let chain_id = regtest_network(&BFT_ROUNDS_PARAMETERS).genesis_hash().0;
    let at = if carried { BFT_ROUNDS_GENESIS_TOP } else { BFT_ROUNDS_GENESIS_TOP + 1 };
    bft_rounds_scene_with_certificate(&mut tf, at, node_hot_key_certificate(chain_id, 1));

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_proposer(TF_BFT_THE_NODE, 1, 0, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(2, 1, 0, None, 0);
    tf.push_instr_expect_bft_cosigned(2, 1, 0, 1, if carried { 0 } else { SHOULD_FAIL });
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_hot_key_mined_but_in_no_decided_block_is_not_co_signed_with() {
    hot_key_cosigning_scene(function_name!(), false);
}

#[test]
fn crosslink_hot_key_mined_but_in_no_decided_block_is_not_co_signed_with_control() {
    hot_key_cosigning_scene(function_name!(), true);
}

/// How the rotating finalizer's prevote arrives in `optimistic_refusal_scene`.
#[derive(Clone, Copy, PartialEq)]
enum RotatingPrevote {
    /// Signed with the roster's key alone.
    Bare,
    /// Signed with the roster's key and co-signed by the next version.
    CoSigned,
    /// Not sent.
    Absent,
}

/// Optimistic refusal. Synthetic finalizer A's version-1 certificate is mined at PoW height
/// `at`; the roster of BFT height 1 names A's version-0 key either way. The node proposes height 1,
/// round 0, and prevotes from A and from B alone make a polka with the node's own: without A's,
/// the node stays in the prevote step (`counted` tells which is expected). Where A's prevote is
/// counted and co-signed, A and B also precommit (A co-signed again), and the node decides the
/// height: the certificate it assembles, with A's version-0 signature and no co-signature, is a
/// quorum the chain takes.
fn optimistic_refusal_scene(name: &'static str, at: u32, prevote: RotatingPrevote, counted: bool) {
    set_test_name(name);
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let chain_id = regtest_network(&BFT_ROUNDS_PARAMETERS).genesis_hash().0;
    // The scene picks its finalizers by stake and proposer; the first one it picks rotates. Which
    // that is depends on keys alone, so a probe run of the scene names it.
    let rotating = bft_rounds_scene(&mut TF::new(&BFT_ROUNDS_PARAMETERS), &[true]).finalizers[0];
    let certificate = fixture_hot_key_certificate(synthetic_finalizer_seed(rotating.into()).as_bytes(), chain_id, 1);
    let scene = bft_rounds_scene_with_certificate(&mut tf, at, certificate);
    let [a, b, _] = scene.finalizers;
    assert_eq!(a, rotating, "the certificate's block leaves the scene's choice of finalizers alone");
    let stake = |i: usize| scene.member_pub_keys[i].1;
    assert!(3 * (stake(0) + stake(1) + stake(2)) > 2 * scene.total_stake, "the node, A and B make a quorum");
    assert!(3 * (stake(0) + stake(2)) <= 2 * scene.total_stake, "the node and B alone do not");

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_proposer(TF_BFT_THE_NODE, 1, 0, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(2, 1, 0, None, 0);
    let cosign = if prevote == RotatingPrevote::CoSigned { TF_BFT_COSIGN_NEXT } else { 0 };
    if prevote != RotatingPrevote::Absent {
        tf.push_instr_bft_recv_vote(a, TF_BFT_FOR_NODE_PROPOSAL | cosign, 1, 0, &[0; 32], 0);
    }
    tf.push_instr_bft_recv_vote(b, TF_BFT_FOR_NODE_PROPOSAL, 1, 0, &[0; 32], 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(1, 0, Some(BftStep::Precommit), if counted { 0 } else { SHOULD_FAIL });
    if counted && prevote == RotatingPrevote::CoSigned {
        tf.push_instr_bft_recv_vote(a, TF_BFT_FOR_NODE_PROPOSAL | TF_BFT_PRECOMMIT | cosign, 1, 0, &[0; 32], 0);
        tf.push_instr_bft_recv_vote(b, TF_BFT_FOR_NODE_PROPOSAL | TF_BFT_PRECOMMIT, 1, 0, &[0; 32], 0);
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        tf.push_instr_expect_bft_step(2, 0, None, 0);
    }
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_bft_old_key_vote_without_co_signature_is_refused_once_a_decided_block_carries_the_rotation() {
    optimistic_refusal_scene(function_name!(), BFT_ROUNDS_GENESIS_TOP, RotatingPrevote::Bare, false);
}

/// The rotation is mined but no decided block carries it yet: the node counts the bare vote, as
/// nodes unaware of a rotation do.
#[test]
fn crosslink_bft_old_key_vote_without_co_signature_is_refused_once_a_decided_block_carries_the_rotation_control() {
    optimistic_refusal_scene(function_name!(), BFT_ROUNDS_GENESIS_TOP + 1, RotatingPrevote::Bare, true);
}

#[test]
fn crosslink_bft_old_key_vote_co_signed_by_the_new_key_is_counted_and_decides() {
    optimistic_refusal_scene(function_name!(), BFT_ROUNDS_GENESIS_TOP, RotatingPrevote::CoSigned, true);
}

/// Without A's prevote there is no polka: what makes the quorum above is A's co-signed vote.
#[test]
fn crosslink_bft_old_key_vote_co_signed_by_the_new_key_is_counted_and_decides_control() {
    optimistic_refusal_scene(function_name!(), BFT_ROUNDS_GENESIS_TOP, RotatingPrevote::Absent, false);
}

/// How the proposer of height 1, round 0 signs its proposal in `old_key_proposal_scene`.
#[derive(Clone, Copy, PartialEq)]
enum RotatingProposal {
    /// Signed with the roster's key alone.
    Bare,
    /// Signed with the roster's key and co-signed by the next version.
    CoSigned,
}

/// Optimistic refusal of a proposal (Q23). The synthetic finalizer that proposes height 1,
/// round 0 has its version-1 certificate mined at PoW height `at`; the roster of BFT height 1
/// names its version-0 key either way. Where a decided block carries the certificate, the node
/// leaves the proposal out unless it is co-signed by version 1, so it does not prevote it (`taken`
/// tells which is expected); where none does yet, it takes the bare one, as nodes unaware of a
/// rotation do.
fn old_key_proposal_scene(name: &'static str, at: u32, proposal: RotatingProposal, taken: bool) {
    set_test_name(name);
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let chain_id = regtest_network(&BFT_ROUNDS_PARAMETERS).genesis_hash().0;
    // Which synthetic finalizer proposes 1.0 depends on stakes and keys alone, so a probe run of the scene
    // names it.
    let probe = bft_rounds_scene(&mut TF::new(&BFT_ROUNDS_PARAMETERS), &[false]);
    let rotating = u16::try_from(probe.proposer(1, 0)).expect("the node does not propose 1.0");
    let certificate = fixture_hot_key_certificate(synthetic_finalizer_seed(rotating.into()).as_bytes(), chain_id, 1);
    let txs_at = move |height: u32, upgrade: NetworkUpgrade, _: &[u16; 3]| {
        if height == at { vec![hot_key_tx(upgrade, certificate.clone())] } else { Vec::new() }
    };
    let scene = bft_rounds_scene_with_txs(&mut tf, &[false], BFT_ROUNDS_ACTIVATION, &txs_at);
    assert_eq!(scene.proposer(1, 0), u64::from(rotating), "the certificate's block leaves the proposer alone");
    let decided = bft_rounds_decisions(&scene, 20, 1);
    let value = bft_proposal_value(&decided[0].1);
    let id = bft_value_id(&value);

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let cosign = if proposal == RotatingProposal::CoSigned { TF_BFT_PROPOSAL_COSIGN_NEXT } else { 0 };
    tf.push_instr_bft_recv_proposal(rotating, 1, 0, -1, 0, &value, cosign);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(0, 1, 0, Some(&id), if taken { 0 } else { SHOULD_FAIL });
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_bft_old_key_proposal_without_co_signature_is_refused_once_a_decided_block_carries_the_rotation() {
    old_key_proposal_scene(function_name!(), BFT_ROUNDS_GENESIS_TOP, RotatingProposal::Bare, false);
}

/// The same bare proposal co-signed by the new key is taken and prevoted.
#[test]
fn crosslink_bft_old_key_proposal_without_co_signature_is_refused_once_a_decided_block_carries_the_rotation_control() {
    old_key_proposal_scene(function_name!(), BFT_ROUNDS_GENESIS_TOP, RotatingProposal::CoSigned, true);
}

/// The rotation is mined but no decided block carries it yet: the node takes the bare proposal,
/// as nodes unaware of a rotation do.
#[test]
fn crosslink_bft_old_key_proposal_is_taken_before_a_decided_block_carries_the_rotation() {
    old_key_proposal_scene(function_name!(), BFT_ROUNDS_GENESIS_TOP + 1, RotatingProposal::Bare, true);
}

/// Local evidence: a synthetic finalizer prevotes the node's proposal and then another value at
/// the same height and round, and the node keeps one evidence bundle, which `export_bft_evidence`
/// writes out. In the control the finalizer sends the same prevote twice, and no bundle is kept.
/// The bundle is in the node's evidence log as soon as it is recorded; with `restart`, the node
/// restarts and the log still holds it, once.
fn equivocation_evidence_scene(name: &'static str, equivocate: bool, restart: bool) {
    set_test_name(name);
    let mut tf = TF::new(&BFT_ROUNDS_PARAMETERS);
    let scene = bft_rounds_scene(&mut tf, &[true]);
    let k = scene.finalizers[0];

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_sent(2, 1, 0, None, 0);
    tf.push_instr_bft_recv_vote(k, TF_BFT_FOR_NODE_PROPOSAL, 1, 0, &[0; 32], 0);
    if equivocate {
        tf.push_instr_bft_recv_vote(k, 0, 1, 0, &[7; 32], 0);
    } else {
        tf.push_instr_bft_recv_vote(k, TF_BFT_FOR_NODE_PROPOSAL, 1, 0, &[0; 32], 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let bundles = if equivocate { 1 } else { 0 };
    tf.push_instr_expect_bft_evidence(bundles, 0);
    tf.push_instr_expect_bft_evidence_logged(bundles, 0);
    tf.push_instr_call_rpc("export_bft_evidence", "[]", 0);
    if restart {
        tf.push_instr_restart(false);
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        tf.push_instr_expect_bft_evidence_logged(bundles, 0);
    }
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_bft_equivocation_is_kept_as_local_evidence() {
    equivocation_evidence_scene(function_name!(), true, false);
}

#[test]
fn crosslink_bft_equivocation_is_kept_as_local_evidence_control() {
    equivocation_evidence_scene(function_name!(), false, false);
}

/// Q24: the evidence log outlives a restart.
#[test]
fn crosslink_bft_equivocation_evidence_survives_a_restart() {
    equivocation_evidence_scene(function_name!(), true, true);
}

#[test]
fn crosslink_bft_equivocation_evidence_survives_a_restart_control() {
    equivocation_evidence_scene(function_name!(), false, true);
}

/// A fat pointer for `block` at `height`, round 0, signed by each identity with the key given, at
/// the roster position given.
fn certificate_signed_by(block: &TFC, height: u64, signers: &[(usize, [u8; 32], &zcash_primitives::bft::scheme::SecretKey)]) -> FatPointerToTFC {
    let unsigned = FatPointerToTFC::from_parts(block.blake3_hash(), BftHeight64(height), 0, Certificate::EMPTY);
    let template = unsigned.vote_for_block_without_finalizer_public_key;
    let mut signed: Vec<_> = signers
        .iter()
        .map(|(position, identity, key)| {
            let mut signed = identity.to_vec();
            signed.extend_from_slice(&template);
            signed.extend_from_slice(&VoteNamespace::NIL.0);
            let signature = key.sign(zcash_primitives::bft::VOTE_SIGNATURE_CONTEXT, &signed).expect("the key signs");
            (*position, zcash_primitives::bft::scheme::TaggedSignature::from(&signature))
        })
        .collect();
    signed.sort_by_key(|(position, _)| *position);
    let certificate = Certificate::from_signers(signed).expect("distinct signers within the bitmap's seats");
    FatPointerToTFC { vote_for_block_without_finalizer_public_key: template, certificate }
}

/// Four identities, each derived from its own BLINCS cold key, are
/// bonded through their unsigned addresses (S8), the fourth with ten times the stake of each of
/// the others. The three publish a hot key before the roster height and the fourth none, so it
/// has no seat (D7), and the three alone certify BFT height 1, which a peer serves. The control's
/// fourth identity publishes a hot key too: it is seated, and the same certificate falls short of
/// a quorum, so the node does not take the height.
fn strict_identity_scene(name: &'static str, fourth_certifies: bool) {
    use zcash_primitives::bft::{
        hot_key::NODE_HOT_KEY_SCHEME,
        identity::ColdIdentity,
        scheme::{ColdSecretKey, SecretKey},
    };
    set_test_name(name);
    const STAKE: u64 = 10_000_000;
    let params = BFT_ROUNDS_PARAMETERS;
    let mut tf = TF::new(&params);
    let network = regtest_network(&params);
    let chain_id = network.genesis_hash().0;
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);

    let colds: Vec<ColdSecretKey> = (0..4u8).map(|i| ColdSecretKey::from_cold_seed(&[0x80 + i; 32])).collect();
    let hots: Vec<SecretKey> = (0..4u8).map(|i| SecretKey::derive(NODE_HOT_KEY_SCHEME, &[0x90 + i; 32], 0).unwrap()).collect();
    let cold_identities: Vec<ColdIdentity> =
        colds.iter().zip(0..4u8).map(|(cold, i)| ColdIdentity::derive(&[0x80 + i; 32], &chain_id, &cold.public_key())).collect();
    let identities: Vec<[u8; 32]> = cold_identities.iter().map(|identity| identity.identity).collect();
    let stakes = [STAKE, STAKE, STAKE, 10 * STAKE];

    let bonds: Vec<Arc<Transaction>> = bond_coins(&mut tf, &mut gen, 4)
        .iter()
        .zip(cold_identities.iter().zip(stakes))
        .enumerate()
        .map(|(i, (coin, (cold_identity, stake)))| {
            let address = zcash_primitives::bft::FinalizerAddress::of(cold_identity);
            staking_tx_create_bond_funded(&gen, format!("strict-bond-{i}").as_bytes(), address, stake, coin)
        })
        .collect();
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &bonds), 0);
    let certified = if fourth_certifies { 4 } else { 3 };
    let certificates: Vec<Arc<Transaction>> = (0..certified)
        .map(|i| {
            let certificate = zcash_primitives::bft::hot_key::HotKeyCertificate::sign(
                chain_id,
                0,
                hots[i].public_key(),
                &colds[i],
                cold_identities[i].intent_commitment,
            )
            .expect("the cold key signs");
            hot_key_tx(gen.next_upgrade(), certificate)
        })
        .collect();
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &certificates), 0);
    let height = |gen: &BlockGen| gen.tip.coinbase_height().expect("generated blocks have a height").0;
    assert!(height(&gen) <= 10, "the bonds and certificates land by the roster height");
    let mut pow = Vec::new();
    while height(&gen) < BFT_ROUNDS_ACTIVATION {
        let block = gen.next_block(&miner);
        tf.push_instr_load_pow(&block, 0);
        pow.push(block);
    }
    let sigma = params.bc_confirmation_depth_sigma as u32;
    let pow_at = |h: u32| pow.iter().find(|b| b.coinbase_height().map(|x| x.0) == Some(h)).expect("loaded").clone();
    let tail_above = |snapshot: u32| (snapshot + 1..=snapshot + sigma).map(pow_at).collect::<Vec<_>>();
    let genesis = bft_proposal(&params, 0, FatPointerToTFC::null(), 0, &tail_above(10));
    let parent = FatPointerToTFC::from_parts(genesis.blake3_hash(), BftHeight64(0), 0, Certificate::EMPTY);
    let block_1 = bft_proposal(&params, 1, parent, 0, &tail_above(20));

    // The three of equal stake at their seats: the roster is those with a hot key, by stake and
    // then identity, largest first, so the control's seated fourth is ahead of them.
    let seated: Vec<([u8; 32], u64)> = (0..certified).map(|i| (identities[i], stakes[i])).collect();
    let roster = bft_roster(&seated, params.active_roster_max_n);
    let signers: Vec<(usize, [u8; 32], &SecretKey)> = (0..3)
        .map(|i| (roster.iter().position(|member| member.0 == identities[i]).expect("seated"), identities[i], &hots[i]))
        .collect();
    let certificate = certificate_signed_by(&block_1, 1, &signers);

    // A peer serves the decision: a fetched decision stands on its certificate, quorum included
    // (an import is taken on its signatures).
    use zebra_state::new_network::bft_sync;
    const PEER: u64 = 7;
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_pos_chain_length(1, 0);
    tf.push_instr_recv_stp_packet(&bft_sync::bft_status_packet(2), PEER, 0);
    tf.push_instr_recv_stp_packet(&bft_sync::bft_decisions_packet([(BftHeight64(1), &block_1, &certificate)].into_iter()), PEER, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_pos_chain_length(if fourth_certifies { 1 } else { 2 }, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_strict_identity_without_a_hot_key_has_no_seat() {
    strict_identity_scene(function_name!(), false);
}

#[test]
fn crosslink_strict_identity_without_a_hot_key_has_no_seat_control() {
    strict_identity_scene(function_name!(), true);
}
