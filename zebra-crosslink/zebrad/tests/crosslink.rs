//! Test-format-based tests

#![cfg(test)]

use chrono::{DateTime, Utc};
use std::{path::PathBuf, sync::Arc, time::Duration};

use zcash_keys::address::Address;
use zcash_primitives::bft::{BftHeight, BftHeight64, BlockHeight64, VoteNamespace};
use zcash_primitives::transaction::TxId;
use zebra_chain::{
    block::{
        merkle, Block, TFC, TFCAndFatPointerToIt,
        FatPointerSignature, FatPointerToTFC, PROTOTYPE_PARAMETERS, PubKeyID,
        Hash as BlockHash, Header as BlockHeader, Height as BlockHeight,
    },
    fmt::HexDebug,
    history_tree::HistoryTree,
    orchard,
    parameters::{Network, NetworkUpgrade},
    sapling,
    serialization::*,
    transaction::{LockTime, Transaction},
    work::{self, difficulty::CompactDifficulty},
};
use zebrad::crosslink::test_format::*;
use zebra_state::crosslink::*;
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
        let bytes = {
            let path = zebrad::crosslink::TEST_INSTR_PATH.lock().unwrap().clone();
            match path {
                Some(path) => std::fs::read(path).unwrap_or_default(),
                None => zebrad::crosslink::TEST_INSTR_BYTES.lock().unwrap().clone(),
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
                base.state.explicit_bft_key_secret = file.state.explicit_bft_key_secret;
                base.state.bft_payload_mode = file.state.bft_payload_mode;
            }
            // Runs a scenario with the node sending its proposals in another D28 payload mode, as
            // `state.bft_payload_mode` takes it, e.g. "outlined" or "merkle:102400". Synthetic peers
            // still send their proposals inline (`tenderlink::d28::runtime::proposal_packet`), so
            // no scenario has the node receive an outlined or Merkle proposal.
            if let Ok(mode) = std::env::var("CROSSLINK_TEST_PAYLOAD_MODE") {
                base.state.bft_payload_mode = mode;
            }
            base.state.slashforks.extend(rule);
            // As ZebradConfig::load does, which this config skips.
            base.resolve_slashforks();
            // A finalizer identity the test knows, so a scenario can bond to the node and the BFT
            // instructions can find it on the roster.
            if base.state.explicit_bft_key_secret.is_none() {
                let secret = zebrad::crosslink::test_finalizer_secret(zebrad::crosslink::TEST_NODE_FINALIZER_SEED.as_bytes());
                base.state.explicit_bft_key_secret = Some(hex::encode(secret).into());
            }
            base.state.ephemeral = true;
            // lightwallet_server's ports default to the P2P port + 10001 and + 10000, the same in
            // every test, so tests running side by side (the fuzzer runs 16) answered each other's
            // readiness probes, and one that exited partway through an answer cut another's short.
            // Each test takes two free ports instead, held together so they differ.
            let free = (std::net::TcpListener::bind("[::1]:0"), std::net::TcpListener::bind("[::1]:0"));
            if let (Ok(grpc), Ok(ready)) = free {
                if let (Ok(grpc), Ok(ready)) = (grpc.local_addr(), ready.local_addr()) {
                    base.lightwalletd.listen_addr = Some(grpc);
                    base.lightwalletd.ready_port = Some(ready.port());
                }
            }
            // The STP endpoint's default port (P2P + 10002) is shared the same way; STP cannot bind
            // a taken UDP port. Off Linux the endpoint listens on every interface at that port, so
            // the port is taken from there: one free on 127.0.0.1 alone was sometimes held on
            // another interface by another process, and the node then failed to start.
            if let Ok(Ok(free)) = std::net::UdpSocket::bind("[::]:0").map(|socket| socket.local_addr()) {
                base.stp.listen_addr = Some(std::net::SocketAddr::from(([127, 0, 0, 1], free.port())));
            }
            // Never read or create the operator's real wallet seed from a test node.
            let seed_root = zebrad::crosslink::test_life_dir().unwrap_or_else(|| {
                tempfile::Builder::new().prefix("crosslink-test-identity-").tempdir().unwrap().keep()
            });
            base.state.seed_file = Some(seed_root.join("identity/secret.seed"));
            base.state.cache_dir = seed_root.join("state");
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
                use zebra_state::new_network::d28_image::{image_path_for_seed, JOURNAL_FILE_NAME};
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
                .and_then(|bytes| Block::zcash_deserialize(bytes.get(9..)?).ok())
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
        hashes[i] = Block::zcash_deserialize(REGTEST_BLOCK_BYTES[i])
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
/// share of the coinbase, for one, starts at the bootstrap activation height, or at genesis when
/// BFT is supplied.
fn regtest_network(params: &zcash_primitives::bft::ZcashCrosslinkParameters) -> Network {
    test_network(params, "")
}

/// The network a test file's node runs: regtest with the file's Crosslink parameters, and the
/// file's `[network]` parameters (activation heights, funding streams, lockbox payouts,
/// checkpoints, unshielded coinbase spends) when its node config sets any. test_start and
/// scenarios building blocks for that node both call this, so the two cannot drift.
fn test_network(params: &zcash_primitives::bft::ZcashCrosslinkParameters, node_config: &str) -> Network {
    use zebra_chain::parameters::testnet::RegtestParameters;

    let default = || Network::new_regtest(RegtestParameters { crosslink: Some(*params), ..Default::default() });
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
    let defaulted = node_config_with_activation_heights(ConfiguredActivationHeights::default());
    assert_eq!(test_network(&HARNESS_PARAMETERS, &defaulted), plain);

    let heights = ConfiguredActivationHeights { nu6_1: Some(10), ..Default::default() };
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

/// A test file moves a network upgrade, and the node runs with the moved height.
/// FeaturenetUpgrade1 activates far beyond any scenario by default; here the file's node config
/// puts it at height 4. The node shows it took effect at exactly that height: a block there built
/// for the default schedule, whose coinbase is still the older upgrade's, is refused, and one
/// built for the moved schedule is accepted, as is the node's own next block.
#[test]
fn crosslink_upgrade_height_set_by_the_test_file() {
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;

    set_test_name(function_name!());
    let params = HARNESS_PARAMETERS;
    let activation = 4;
    let node_config = node_config_with_activation_heights(ConfiguredActivationHeights {
        featurenet_upgrade_1: Some(activation),
        ..Default::default()
    });
    let mut tf = TF::new_with_node_config(&params, &node_config);

    let network = test_network(&params, &node_config);
    let default_schedule = regtest_network(&params);
    assert_ne!(NetworkUpgrade::current(&network, BlockHeight(activation - 1)), NetworkUpgrade::FeaturenetUpgrade1);
    assert_eq!(NetworkUpgrade::current(&network, BlockHeight(activation)), NetworkUpgrade::FeaturenetUpgrade1);
    assert_ne!(NetworkUpgrade::current(&default_schedule, BlockHeight(activation)), NetworkUpgrade::FeaturenetUpgrade1);

    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    for _ in 2..activation {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }

    // the same chain, continued by a generator that thinks the upgrade is still far off
    let mut default_gen = gen.clone();
    default_gen.network = default_schedule;
    tf.push_instr_load_pow(&default_gen.next_block(&miner), SHOULD_FAIL);

    let first_after = gen.next_block(&miner);
    tf.push_instr_load_pow(&first_after, 0);
    tf.push_instr_expect_pow_tip(&first_after.hash(), 0);
    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_pow_chain_length(activation as usize + 2, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// FeaturenetUpgrade2 activates far beyond any scenario by default; a test file's node config
/// moves it to height 4, and the node switches to it at exactly that height, as for
/// FeaturenetUpgrade1 above: a block there built for the default schedule, whose coinbase is still
/// the older upgrade's, is refused, and one built for the moved schedule is accepted, as is the
/// node's own next block.
#[test]
fn crosslink_featurenet_upgrade_2_height_set_by_the_test_file() {
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;

    set_test_name(function_name!());
    let params = HARNESS_PARAMETERS;
    let activation = 4;
    let node_config = node_config_with_activation_heights(ConfiguredActivationHeights {
        featurenet_upgrade_2: Some(activation),
        ..Default::default()
    });
    let mut tf = TF::new_with_node_config(&params, &node_config);

    let network = test_network(&params, &node_config);
    let default_schedule = regtest_network(&params);
    assert_ne!(NetworkUpgrade::current(&network, BlockHeight(activation - 1)), NetworkUpgrade::FeaturenetUpgrade2);
    assert_eq!(NetworkUpgrade::current(&network, BlockHeight(activation)), NetworkUpgrade::FeaturenetUpgrade2);
    assert_featurenet_upgrade_2_beyond_scenarios(&default_schedule);

    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    for _ in 2..activation {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }

    // the same chain, continued by a generator that does not know the upgrade
    let mut default_gen = gen.clone();
    default_gen.network = default_schedule;
    tf.push_instr_load_pow(&default_gen.next_block(&miner), SHOULD_FAIL);

    let first_after = gen.next_block(&miner);
    tf.push_instr_load_pow(&first_after, 0);
    tf.push_instr_expect_pow_tip(&first_after.hash(), 0);
    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_pow_chain_length(activation as usize + 2, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// FeaturenetUpgrade3 is far above the test's heights by default; a test file's node config
/// schedules it at height 4, and the node switches to it at exactly that height, as for
/// FeaturenetUpgrade2 above: a block
/// there built for the default schedule, whose coinbase is still the older upgrade's, is refused,
/// and one built for the moved schedule is accepted, as is the node's own next block.
#[test]
fn crosslink_featurenet_upgrade_3_height_set_by_the_test_file() {
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;

    set_test_name(function_name!());
    let params = HARNESS_PARAMETERS;
    let activation = 4;
    let node_config = node_config_with_activation_heights(ConfiguredActivationHeights {
        featurenet_upgrade_3: Some(activation),
        ..Default::default()
    });
    let mut tf = TF::new_with_node_config(&params, &node_config);

    let network = test_network(&params, &node_config);
    let default_schedule = regtest_network(&params);
    assert_ne!(NetworkUpgrade::current(&network, BlockHeight(activation - 1)), NetworkUpgrade::FeaturenetUpgrade3);
    assert_eq!(NetworkUpgrade::current(&network, BlockHeight(activation)), NetworkUpgrade::FeaturenetUpgrade3);
    let default_height = NetworkUpgrade::FeaturenetUpgrade3.activation_height(&default_schedule);
    assert!(default_height.map_or(true, |height| height.0 > 1_000), "FeaturenetUpgrade3 at {default_height:?}");
    assert_ne!(NetworkUpgrade::current(&default_schedule, BlockHeight(activation + 2)), NetworkUpgrade::FeaturenetUpgrade3);

    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    for _ in 2..activation {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }

    // the same chain, continued by a generator that does not know the upgrade
    let mut default_gen = gen.clone();
    default_gen.network = default_schedule;
    tf.push_instr_load_pow(&default_gen.next_block(&miner), SHOULD_FAIL);

    let first_after = gen.next_block(&miner);
    tf.push_instr_load_pow(&first_after, 0);
    tf.push_instr_expect_pow_tip(&first_after.hash(), 0);
    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_pow_chain_length(activation as usize + 2, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// FeaturenetUpgrade2's default height is above every scenario, so a scenario on the default
/// schedule runs entirely before it.
fn assert_featurenet_upgrade_2_beyond_scenarios(network: &Network) {
    let height = NetworkUpgrade::FeaturenetUpgrade2.activation_height(network);
    assert!(height.map_or(true, |height| height.0 > 1_000), "FeaturenetUpgrade2 at {height:?}");
}

/// FeaturenetUpgrade4 is far above the test's heights by default; a test file's node config
/// schedules it at height 4, and the node switches to it at exactly that height, as for
/// FeaturenetUpgrade3 above: a block there built for the default schedule, whose coinbase is still
/// the older upgrade's, is refused, and one built for the moved schedule is accepted, as is the
/// node's own next block.
#[test]
fn crosslink_featurenet_upgrade_4_height_set_by_the_test_file() {
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;

    set_test_name(function_name!());
    let params = HARNESS_PARAMETERS;
    let activation = 4;
    let node_config = node_config_with_activation_heights(ConfiguredActivationHeights {
        featurenet_upgrade_4: Some(activation),
        ..Default::default()
    });
    let mut tf = TF::new_with_node_config(&params, &node_config);

    let network = test_network(&params, &node_config);
    let default_schedule = regtest_network(&params);
    assert_ne!(NetworkUpgrade::current(&network, BlockHeight(activation - 1)), NetworkUpgrade::FeaturenetUpgrade4);
    assert_eq!(NetworkUpgrade::current(&network, BlockHeight(activation)), NetworkUpgrade::FeaturenetUpgrade4);
    let default_height = NetworkUpgrade::FeaturenetUpgrade4.activation_height(&default_schedule);
    assert!(default_height.map_or(true, |height| height.0 > 1_000), "FeaturenetUpgrade4 at {default_height:?}");
    assert_ne!(NetworkUpgrade::current(&default_schedule, BlockHeight(activation + 2)), NetworkUpgrade::FeaturenetUpgrade4);

    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    for _ in 2..activation {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }

    // the same chain, continued by a generator that does not know the upgrade
    let mut default_gen = gen.clone();
    default_gen.network = default_schedule;
    tf.push_instr_load_pow(&default_gen.next_block(&miner), SHOULD_FAIL);

    let first_after = gen.next_block(&miner);
    tf.push_instr_load_pow(&first_after, 0);
    tf.push_instr_expect_pow_tip(&first_after.hash(), 0);
    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_pow_chain_length(activation as usize + 2, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// The node and the network for a fat pointer binding scenario: FeaturenetUpgrade2 at
/// `activation`, or at its default height beyond the scenario.
fn fat_pointer_binding_node(activation: Option<u32>) -> (TF, Network) {
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;

    let params = HARNESS_PARAMETERS;
    let Some(activation) = activation else {
        let network = regtest_network(&params);
        assert_featurenet_upgrade_2_beyond_scenarios(&network);
        return (TF::new(&params), network);
    };
    let node_config = node_config_with_activation_heights(ConfiguredActivationHeights {
        featurenet_upgrade_2: Some(activation),
        ..Default::default()
    });
    let network = test_network(&params, &node_config);
    assert_eq!(
        NetworkUpgrade::FeaturenetUpgrade2.activation_height(&network),
        Some(zebra_chain::block::Height(activation)),
        "the test network schedules the upgrade where the scenario puts it",
    );
    (TF::new_with_node_config(&params, &node_config), network)
}

/// Where these scenes schedule FeaturenetUpgrade2: four blocks into the scene, below the honest
/// block and above the snapshots the TFCs' rosters come from, so the decisions keep the
/// pre-upgrade quorum and namespace while the blocks citing them are under the binding.
const FAT_POINTER_BINDING_UPGRADE: u32 = 4 + BONDED_SHIFT as u32;

/// On the bonded roster, loads six blocks and two TFCs over them, bft0 finalizing pow[0] and
/// bft1 finalizing pow[1], and builds pow[6] citing bft1: the honest block. Then one copy of it
/// with the pointer changed and the commitment left as it was: bft0 cited in place of bft1. The
/// copy is a valid block apart from the commitment, which is what the two sides of the upgrade
/// disagree on.
///
/// bft0 is the BFT genesis, which the bootstrap decides with an empty certificate; bft1 carries a
/// certificate SUPPLIED_FINALIZER signs. Both are certificates the node admits, so the copy
/// passes the certificate check and fails only the commitment. A pointer with a changed height
/// byte or signature list is not a variant this scene offers: the certificate check would refuse
/// it as well, so its refusal would prove nothing about the binding. Changed signature lists
/// are covered by `fat_pointer_binding_on_a_roster_across_featurenet_upgrade_2`.
fn fat_pointer_binding_scene(tf: &mut TF, network: Network) -> (Arc<Block>, Vec<Arc<Block>>) {
    let miner = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen = bonded_start(tf, network);
    let mut pow = vec![gen.tip.clone()];
    for _ in 1..6 {
        pow.push(gen.next_block(&miner));
        tf.push_instr_load_pow(pow.last().unwrap(), 0);
    }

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

/// From FeaturenetUpgrade2 the block commitment binds the fat pointer, so a block whose pointer
/// was changed after its commitment was computed is refused. Here the pointer names another
/// admissible TFC, bft0 in place of bft1, so the copy passes the certificate check and every
/// other rule and fails only the commitment. The copy has the honest block's hash, which leaves
/// out the pointer (#417). The honest block then commits, and once the node holds it the chain
/// neither grows nor moves for the copy.
#[test]
fn crosslink_fat_pointer_changed_after_the_commitment_is_refused_from_featurenet_upgrade_2() {
    set_test_name(function_name!());
    let (mut tf, network) = fat_pointer_binding_node(Some(FAT_POINTER_BINDING_UPGRADE));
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
    let (mut tf, network) = fat_pointer_binding_node(Some(FAT_POINTER_BINDING_UPGRADE));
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

/// The other side of the upgrade boundary: below FeaturenetUpgrade2 the commitment binds no
/// pointer, and the block hash leaves it out, so the changed copy is the honest block by hash and
/// the chain does not grow for it.
#[test]
fn crosslink_fat_pointer_changed_after_the_commitment_is_accepted_without_featurenet_upgrade_2() {
    set_test_name(function_name!());
    let (mut tf, network) = fat_pointer_binding_node(None);
    let (honest, tampered) = fat_pointer_binding_scene(&mut tf, network);

    tf.push_instr_load_pow(&honest, 0);
    tf.push_instr_expect_pow_chain_length(8 + BONDED_SHIFT, 0);
    for block in &tampered {
        assert_eq!(block.hash(), honest.hash());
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
    let (mut tf, network) = fat_pointer_binding_node(Some(FAT_POINTER_BINDING_UPGRADE));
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

/// Pins the block hashes below FeaturenetUpgrade2: the regtest genesis, and the ten blocks of
/// finality diagram scene 1, the last four of which cite TFCs. A block's hash leaves out its fat
/// pointer. Needs no node.
///
/// NOTE: this builds scene 1 UNBONDED (`diagram_scene_1(false)`); every other user of the scene
/// builds it bonded.
#[test]
fn crosslink_block_hashes_without_featurenet_upgrade_2_are_unchanged() {
    assert_featurenet_upgrade_2_beyond_scenarios(&regtest_network(&HARNESS_PARAMETERS));
    assert_eq!(zebra_chain::block::genesis::regtest_genesis_block().hash(), BlockGen::REGTEST_GENESIS_HASH);
    assert_eq!(
        BlockGen::REGTEST_GENESIS_HASH.to_string(),
        "029f11d80ef9765602235e1bc9727e3eb6ba20839319f761fee920d63401e327"
    );

    let (_, pow) = diagram_scene_1(false);
    let recorded = [
        "48d58c77a820cda25be60dc388224697e69502d7902c76f8663c0696dfcf0801",
        "38f8fb27ec0cb7153de5175dd7af2eefb22b6cb0a30dc0fc4d499aa8f7a15a10",
        "478ed228e999c07993e03e26f218378457ef59c799fd33b75b93f128f3e1632b",
        "2cb6af6f08495d166e03a2513b01a3f38acf1f7a78db3845a044e225969b55e2",
        "d5229709f70425a7b489f2911115f014bf9664e692ac6f7067138554ac1f3760",
        "fd8c53453ef0379e1ab2d12f1c50507c6b61612e127253913f156000a6a8e2a1",
        "2ed44c24fc02ee8b9d010dfc4ddc18fc45f5ce710d2d2eb8c5f4b8043ab330f2",
        "680bc70962a95724b47ad4a4d0a366b6cf674e66326678d55b727141ce229d8c",
        "92571d7320da17637f6f36b6e74fa9100d75140345158899fcef6684abd9beb7",
        "0cc64ef3866c0f766dec059d29d3f9d52a2095174a0d8bb98bbe2dd9c652fd21",
    ];
    assert_eq!(pow.iter().map(|b| b.hash().to_string()).collect::<Vec<_>>(), recorded);
    assert!(pow[6..].iter().all(|b| b.fat_pointer_to_tfc != FatPointerToTFC::null()));
}

/// KAT K12: the bytes of a signed, staked scene under FeaturenetUpgrade2, pinned end to end so
/// that any change to them fails. `crosslink_block_hashes_without_featurenet_upgrade_2_are_unchanged`
/// pins an unbonded scene before the upgrade, which carries no signatures, no namespace and no
/// stake; this scene carries all of them:
/// - a funded bond to SUPPLIED_FINALIZER, mined (`bonded_start`), so the roster has stake;
/// - FeaturenetUpgrade2 from height `ACTIVATION`, at or below every roster snapshot, so BFT heights
///   1 and 2 decide by the strict quorum and sign under a namespace holding its branch id, and the
///   PoW blocks commit to their pointer's digest in `hashBlockCommitments`;
/// - a slashfork configured at BFT height 2 (terminating a finalizer no one bonds, so the roster
///   is unchanged), so height 2's namespace folds in a rule as well as the branch id;
/// - v2 TFCs: the genesis, height 1 signed by SUPPLIED_FINALIZER under the upgrade's
///   namespace, and height 2 carrying the slashfork, signed under the namespace that adds it;
/// - a PoW block citing height 1's certificate, so its hash covers the certificate's digest.
///
/// Every input is fixed: BlockGen's timestamps and regtest solutions, the test keys' seeds, and
/// deterministic signatures (RFC 6979 ECDSA for the transparent input, ed25519 for the bond and
/// the votes). The values were recorded on dev at 368949a5 with the 256-bit test identities. The node
/// then loads the scene, so the pinned bytes are also bytes the node accepts.
#[test]
fn crosslink_kat_signed_featurenet_upgrade_2_scene() {
    use zebra_chain::parameters::{testnet::ConfiguredActivationHeights, SlashForkConfig};
    use zebra_state::new_network::bft::namespace_for_bft_height;

    const ACTIVATION: u32 = 1;

    set_test_name(function_name!());
    let params = HARNESS_PARAMETERS;
    let rule = SlashForkConfig {
        // Config parsing wants the activation to start a staking day.
        pow_activation_height: BlockHeight64(2 * u64::from(zcash_primitives::transaction::STAKING_PERIOD)),
        bft_certificate_height: BftHeight64(2),
        terminated_finalizers: vec![PubKeyID([0x5a; 32])],
    };
    let node_config = format!(
        "{}\n[[state.slashforks]]\npow_activation_height = {}\nbft_certificate_height = {}\nterminated_finalizers = [\"{}\"]\n",
        node_config_with_activation_heights(ConfiguredActivationHeights {
            featurenet_upgrade_2: Some(ACTIVATION),
            ..Default::default()
        }),
        rule.pow_activation_height,
        rule.bft_certificate_height,
        "5a".repeat(32),
    );
    let network = test_network(&params, &node_config);
    assert_eq!(NetworkUpgrade::FeaturenetUpgrade2.activation_height(&network), Some(BlockHeight(ACTIVATION)));
    let mut tf = TF::new_with_node_config(&params, &node_config);

    let miner = TestKey::new(b"crosslink test miner").address();
    let mut gen = bonded_start(&mut tf, network.clone());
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
        let fat_ptr = signed_fat_pointer(&block, height, 0, &[seed.as_bytes()], namespace);
        TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block, fat_ptr })
    };

    // The genesis is decided by construction: an empty certificate at round 0, no proposal.
    let bft0 = {
        let block = bft_proposal(&params, 0, FatPointerToTFC::null(), 0, &pow[1..4]);
        TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(block, BftHeight64(0), 0, &[]))
    };
    let namespace_1 = namespace_for_bft_height(std::slice::from_ref(&rule), BftHeight64(1), true);
    let bft1 = decide(bft_proposal(&params, 1, bft0.0.fat_ptr.clone(), 0, &pow[2..5]), &namespace_1);
    let namespace_2 = namespace_for_bft_height(std::slice::from_ref(&rule), BftHeight64(2), true);
    let bft2 = {
        let mut block = bft_proposal(&params, 2, bft1.0.fat_ptr.clone(), 0, &pow[3..6]);
        block.do_not_include_until_bc_height = rule.pow_activation_height;
        block.slashforks = vec![rule.clone()];
        decide(block, &namespace_2)
    };
    assert_ne!(namespace_1, VoteNamespace::NIL);
    assert_ne!(namespace_2, namespace_1);

    gen.next_block(&miner);
    let honest = point_tip_at_bft(&mut gen, &bft1.0.fat_ptr);
    pow.push(honest.clone());

    let hex = |bytes: &[u8]| hex::encode(bytes);
    // The block mining the bond, at height 3; every block below it is pinned through its hash.
    assert_eq!(bond_block_hash.to_string(), "4a7e9dc284f5c9f6ba1c50c5c72b8b8f3f2636d58d46e5940a912c168bac5af5");
    // Heights 4 to 10; the last is the block citing BFT height 1.
    let recorded_pow = [
        "dbe3cbf8614280a86c79cca2dcd0f4dec5cd22583fcb58d5fa8361bdcf5795b0",
        "5ca7e39df4da206facd0cead8f179cd252f57139949948a29a78f154ad70df89",
        "38652051eb2526caa62d9e602ce617a9046cbb897885a5b2f9791663220b36ee",
        "5b2ef9e90866c574f2433ee44a1a6a9a3af2030b78ba09b90d4d115737502705",
        "738a3161b716b79d9ff2cce62d8c710c11ff2757d188171b16b80dd4a711f2eb",
        "da366dcb45fbfea1536717b4b682875f80de75f8e917eba1fb3096eb16561057",
        "fcac5c9e41bde9cdb0314d0f1e450d4352082234920815c06b6905232b79abd7",
    ];
    assert_eq!(pow.iter().map(|b| b.hash().to_string()).collect::<Vec<_>>(), recorded_pow);
    // The TFCs' blake3 hashes, heights 0 to 2.
    let recorded_bft = [
        "d2611005434b636e248226fa246f5a5fba716543f5b78bdafbcf1ffe4eb7511b",
        "90f65e8c7fb0186c8a0c36697edc2eac117f659c802ca8e100eada8e5c1fdb6d",
        "08b36cf667838a7be21b33d82d38891dd0552cd9acb7008df4380cd55d198084",
    ];
    assert_eq!([&bft0, &bft1, &bft2].map(|bft| hex(&bft.0.block.blake3_hash().0)), recorded_bft);
    // The namespaces: height 1's is the FeaturenetUpgrade2 branch id alone (the slashfork's
    // certificate height is above it), height 2's the slashfork and then the branch id.
    assert_eq!(hex(&namespace_1.0), "9932d22c5895e73c1b19160ea0a0836fe967c8d7004342cb15cc501625a150a5");
    assert_eq!(hex(&namespace_2.0), "4cecc02efa30501f4de097d2e2b734226672c320be3b8869d7f149efc3d6edaa");
    // The fat pointers whole: the vote template (hash, height, round with the commit bit), then
    // the signer count and each signer's key and signature.
    let recorded_fat_pointers = [
        "d2611005434b636e248226fa246f5a5fba716543f5b78bdafbcf1ffe4eb7511b0000000000000000000000800000",
        "90f65e8c7fb0186c8a0c36697edc2eac117f659c802ca8e100eada8e5c1fdb6d01000000000000000000008001009ec1cdbf37c48babd805f821ae1b9340a4a4da067768d01c77ab1d7ce52d17377de3eb92515b28adc963db1b74781dc21346b4810ccdf866dab789e1db66ae1fcebe58d04a9f3f03ec5a804540be4035c670999e8d1938700c49ee1b25095605",
        "08b36cf667838a7be21b33d82d38891dd0552cd9acb7008df4380cd55d19808402000000000000000000008001009ec1cdbf37c48babd805f821ae1b9340a4a4da067768d01c77ab1d7ce52d17378bda0cb3d6a1a5a6b0fd0471e48793ce590e69317ed464640d8c39cf18252433d849fc321a1f64e0b00026c56dde4087875e800b9bcd8836976466b515cffe0b",
    ];
    assert_eq!([&bft0, &bft1, &bft2].map(|bft| hex(&bft.0.fat_ptr.to_bytes())), recorded_fat_pointers);
    // The citing block's pointer digest, and the hashBlockCommitments that binds it.
    let height = honest.coinbase_height().expect("generated blocks have a height");
    let digest = zebra_chain::block::fat_pointer_digest_at(&network, height, &honest.fat_pointer_to_tfc);
    assert_eq!(hex(&digest), "5818454823cedb129059cd7f34d20ab90b61f612fe4a7ea9e65f7fd8ec99be80");
    assert_eq!(hex(&honest.header.commitment_bytes.0), "74ac93a1c150cc38c8c47cb593a9c861ae1f700875fb50d855bfaff8a4bee940");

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

/// From FeaturenetUpgrade2 the node's own template carries a commitment over its pointer: the
/// template's `blockcommitmentshash` is built with the pointer's digest, so the block mined from
/// it unchanged commits. Its parent cites a signed BFT decision (see `fat_pointer_binding_scene`),
/// so the mined block must cite one too (a pointer cannot revert to null), and its commitment
/// therefore binds a real digest.
#[test]
fn crosslink_template_commits_to_its_fat_pointer_from_featurenet_upgrade_2() {
    set_test_name(function_name!());
    let (mut tf, network) = fat_pointer_binding_node(Some(FAT_POINTER_BINDING_UPGRADE));
    let (honest, _) = fat_pointer_binding_scene(&mut tf, network);

    tf.push_instr_load_pow(&honest, 0);
    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_pow_chain_length(9 + BONDED_SHIFT, 0);
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

/// The generator, validator, and mining template agree on a non-null pointer across Upgrade 5.
#[test]
fn crosslink_template_and_validator_agree_on_a_fat_pointer_from_featurenet_upgrade_5() {
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;

    set_test_name(function_name!());
    let activation = 7 + BONDED_SHIFT as u32;
    let config = node_config_with_activation_heights(ConfiguredActivationHeights {
        featurenet_upgrade_2: Some(FAT_POINTER_BINDING_UPGRADE),
        featurenet_upgrade_5: Some(activation),
        ..Default::default()
    });
    let network = test_network(&HARNESS_PARAMETERS, &config);
    let mut tf = TF::new_with_node_config(&HARNESS_PARAMETERS, &config);
    let (honest, _) = fat_pointer_binding_scene(&mut tf, network.clone());
    assert_eq!(honest.coinbase_height(), Some(BlockHeight(activation)));
    assert!(zebra_chain::block::uses_bft_info_commitment(
        &network,
        BlockHeight(activation),
        &honest.fat_pointer_to_tfc,
    ));

    tf.push_instr_load_pow(&honest, 0);
    tf.push_instr_expect_pow_tip(&honest.hash(), 0);
    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    tf.push_instr_expect_pow_chain_length(activation as usize + 2, 0);
    test_bytes(tf.write_to_bytes());
}

/// A block one above its snapshot cites a TFC whose carried headers sit on another branch, so the
/// citing block is `1 < sigma + 1` above what the TFC finalizes. The snapshot is on the block's own
/// chain, so Last Final Snapshot passes, and only the depth rule that applies before
/// FeaturenetUpgrade5 can refuse it. `upgrade_5` is where the scene schedules that upgrade.
fn shallow_citation_scene(upgrade_5: u32) -> (TF, Arc<Block>, Arc<Block>) {
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;

    let config = node_config_with_activation_heights(ConfiguredActivationHeights {
        featurenet_upgrade_2: Some(FAT_POINTER_BINDING_UPGRADE),
        featurenet_upgrade_5: Some(upgrade_5),
        ..Default::default()
    });
    let network = test_network(&HARNESS_PARAMETERS, &config);
    let mut tf = TF::new_with_node_config(&HARNESS_PARAMETERS, &config);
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
    (tf, snapshot, carrier)
}

/// From FeaturenetUpgrade5 a block may cite a TFC whose snapshot is fewer than sigma + 1 blocks
/// below it.
#[test]
fn crosslink_shallow_citation_is_accepted_from_featurenet_upgrade_5() {
    set_test_name(function_name!());
    let (mut tf, _snapshot, carrier) = shallow_citation_scene(carrier_height());
    assert_eq!(carrier.coinbase_height(), Some(BlockHeight(carrier_height())));
    tf.push_instr_load_pow(&carrier, 0);
    tf.push_instr_expect_pow_tip(&carrier.hash(), 0);
    tf.push_instr_expect_pow_chain_length(carrier_height() as usize + 1, 0);
    test_bytes(tf.write_to_bytes());
}

/// Before FeaturenetUpgrade5 the same block is refused for good.
#[test]
fn crosslink_shallow_citation_is_refused_before_featurenet_upgrade_5() {
    set_test_name(function_name!());
    let (mut tf, snapshot, carrier) = shallow_citation_scene(carrier_height() + 1);
    tf.push_instr_load_pow(&carrier, SHOULD_FAIL);
    tf.push_instr_expect_pow_tip(&snapshot.hash(), 0);
    tf.push_instr_expect_pow_chain_length(carrier_height() as usize, 0);
    test_bytes(tf.write_to_bytes());
}

/// The height of `shallow_citation_scene`'s citing block: bonded_start's last block is at
/// `1 + BONDED_SHIFT`, four more follow it, and the citing block comes after those.
fn carrier_height() -> u32 {
    (1 + BONDED_SHIFT + 5) as u32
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
        let bytes = pow[i].zcash_serialize_to_vec().unwrap();
        std::fs::write(dir.join(format!("test_pow_block_{}.bin", POW_FILE_IDX[i])), bytes).unwrap();
    }

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    for (i, &link) in REGTEST_POW_IDX_FINALIZED_BY_POS_BLOCK.iter().enumerate() {
        let bft = next_pos(pos_h, fat_ptr, &pow[link + 1..link + 4], &[]);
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

/// A node with no FeaturenetUpgrade2 scheduled takes a chain to just below height 8, then
/// restarts with a node config that schedules it at 8, as on a new release (`restart`; without it,
/// the control has that config from the start). It switches at exactly that height: a block there
/// built for the old schedule is refused, and one built for the new is accepted, as is the node's
/// own next block.
fn restart_scheduling_an_upgrade(restart: bool) -> Vec<u8> {
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;

    let params = HARNESS_PARAMETERS;
    let activation = 8;
    let node_config = node_config_with_activation_heights(ConfiguredActivationHeights {
        featurenet_upgrade_2: Some(activation),
        ..Default::default()
    });
    let mut tf = if restart { TF::new(&params) } else { TF::new_with_node_config(&params, &node_config) };
    let default_schedule = regtest_network(&params);
    assert_featurenet_upgrade_2_beyond_scenarios(&default_schedule);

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

    let mut default_gen = gen.clone();
    default_gen.network = default_schedule;
    tf.push_instr_load_pow(&default_gen.next_block(&miner), SHOULD_FAIL);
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
    let mut right = left.clone();
    let common = left.tip.clone();
    let input = left.mature_coinbase_for(&key).unwrap();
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
    let block = TFC {
        version: 1,
        height: BftHeight(bft_height),
        previous_block_fat_ptr: parent_fat_ptr,
        fat_pointer_history_root: [0; 32],
        headers: pow_blocks
            .iter()
            .map(|b| zebrad::crosslink::bc_hdr_to_lrz(b.header.as_ref()))
            .collect(),
        slashforks: Vec::new(),
        do_not_include_until_bc_height: BlockHeight64(0),
    };
    TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(
        block,
        BftHeight64::from(BftHeight(bft_height)),
        1,
        &[],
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

/// A TFC above the latest version is refused. Were one decided, every honest proposal after
/// it would be below its parent's version, and only its proposer could extend BFT. The same block
/// at the latest version is accepted, so the version is the only thing wrong with it.
#[test]
fn crosslink_reject_pos_block_above_the_latest_version() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (_gen, _miner_addr, pow) = bonded_pow_chain_for(&mut tf, 8);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft0 = next_signed_pos(pos_h, fat_ptr, &pow[4..7]);
    push_decided_pos(&mut tf, &bft0, 0);

    let at_version = |version: u32| {
        let mut block = create_pos_and_ptr_to_finalize_pow_at_round(*pos_h, fat_ptr.clone(), &pow[5..8], 1, &[]).0.block;
        block.version = version;
        let seed = synthetic_finalizer_seed(SUPPLIED_FINALIZER);
        let fat_ptr = signed_fat_pointer(&block, u64::from(*pos_h), 1, &[seed.as_bytes()], &VoteNamespace::NIL);
        TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block, fat_ptr })
    };
    push_decided_pos(&mut tf, &at_version(3), SHOULD_FAIL);
    tf.push_instr_expect_pos_chain_length(1, 0);
    push_decided_pos(&mut tf, &at_version(2), 0);
    tf.push_instr_expect_pos_chain_length(2, 0);

    test_bytes(tf.write_to_bytes());
}

/// With no slashfork scheduled, a TFC's `do_not_include_until_bc_height` must equal its
/// parent's. Were a raised one decided, every honest block after it would inherit the value, and
/// at `u64::MAX` no PoW block could point at BFT again. The same block with the parent's value is
/// accepted, so the raise is the only thing wrong with it.
#[test]
fn crosslink_reject_pos_block_that_raises_do_not_include_without_a_slashfork() {
    use zebra_state::new_network::bft::TFC_VERSION_SLASHFORKS as LATEST;

    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);
    let (_gen, _miner_addr, pow) = bonded_pow_chain_for(&mut tf, 8);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft0 = next_signed_pos(pos_h, fat_ptr, &pow[4..7]);
    push_decided_pos(&mut tf, &bft0, 0);

    let with_do_not_include = |do_not_include: u64| {
        let mut block = create_pos_and_ptr_to_finalize_pow_at_round(*pos_h, fat_ptr.clone(), &pow[5..8], 1, &[]).0.block;
        block.version = LATEST;
        block.do_not_include_until_bc_height = BlockHeight64(do_not_include);
        let seed = synthetic_finalizer_seed(SUPPLIED_FINALIZER);
        let fat_ptr = signed_fat_pointer(&block, u64::from(*pos_h), 1, &[seed.as_bytes()], &VoteNamespace::NIL);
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
    use zebra_state::new_network::bft::{namespace_for_bft_height, TFC_VERSION_SLASHFORKS as LATEST};

    // A finalizer no scene bonds, so the rule changes no roster, in bytes that read the same in
    // either key order.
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
            "5a".repeat(32),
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
        let mut block = create_pos_and_ptr_to_finalize_pow_at_round(*pos_h, fat_ptr.clone(), &pow[5..8], 1, &[]).0.block;
        block.version = LATEST;
        block.do_not_include_until_bc_height = slashforks.last().map_or(BlockHeight64(0), |rule| rule.pow_activation_height);
        let namespace = namespace_for_bft_height(&slashforks, BftHeight64(height), false);
        block.slashforks = slashforks;
        let seed = synthetic_finalizer_seed(SUPPLIED_FINALIZER);
        let fat_ptr = signed_fat_pointer(&block, height, 1, &[seed.as_bytes()], &namespace);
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

/// With BFT bootstrapped from the chain, a PoW block at or below the activation height may not point
/// at a TFC. Every other scenario supplies BFT directly (`HARNESS_PARAMETERS`) and so never
/// meets this rule; this one runs the prototype's bootstrap so the rule itself stays tested.
#[test]
fn crosslink_reject_fat_pointer_below_bootstrap_activation() {
    set_test_name(function_name!());
    let mut tf = TF::new(&BOOTSTRAP_HARNESS_PARAMETERS);

    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let network = regtest_network(&BOOTSTRAP_HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen =
        BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    let mut pow = vec![gen.tip.clone()];
    tf.push_instr_load_pow(&gen.tip, 0);
    for _ in 2..5 {
        pow.push(gen.next_block(&miner_addr));
        tf.push_instr_load_pow(&gen.tip, 0);
    }

    // The TFC the PoW block points at is never loaded: on a network that bootstraps BFT
    // from the chain there is no TFC before the activation height, and none is needed for
    // a rule that refuses any pointer at or below it.
    let bft = next_pos(pos_h, fat_ptr, &pow[1..4], &[]);

    let fat_pointer_to_tfc = FatPointerToTFC {
        zk: None,
        vote_for_block_without_finalizer_public_key: bft.0.fat_ptr.vote_for_block_without_finalizer_public_key,
        signatures: bft
            .0
            .fat_ptr
            .signatures
            .iter()
            .map(|sig| FatPointerSignature { pub_key: sig.pub_key, vote_signature: sig.vote_signature })
            .collect(),
    };

    // Height 5 points at that TFC, far below the prototype's activation height.
    pow.push(gen.next_block(&miner_addr));
    gen.tip = Arc::new(Block {
        fat_pointer_to_tfc,
        header: Arc::new(BlockHeader {
            version: 5,
            ..*gen.tip.header
        }),
        ..gen.tip.as_ref().clone()
    });
    tf.push_instr_load_pow(&gen.tip, SHOULD_FAIL);
    tf.push_instr_expect_pow_chain_length(5, 0);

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

    let fat_pointer_to_tfc = FatPointerToTFC {
        zk: None,
        vote_for_block_without_finalizer_public_key: bft
            .0.fat_ptr
            .vote_for_block_without_finalizer_public_key,
            signatures: bft
                .0.fat_ptr
                .signatures
                .iter()
                .map(|sig| FatPointerSignature {
                    pub_key: sig.pub_key,
                    vote_signature: sig.vote_signature,
                })
        .collect(),
    };

    pow.push(gen.next_block(&miner_addr));
    gen.tip = Arc::new(Block {
        fat_pointer_to_tfc: fat_pointer_to_tfc.clone(),
        header: Arc::new(BlockHeader {
            version: 5,
            ..*gen.tip.header
        }),
        ..gen.tip.as_ref().clone()
    });
    tf.push_instr_load_pow(&gen.tip, 0);

    pow.push(gen.next_block(&miner_addr));
    gen.tip = Arc::new(Block {
        fat_pointer_to_tfc,
        header: Arc::new(BlockHeader {
            version: 5,
            ..*gen.tip.header
        }),
        ..gen.tip.as_ref().clone()
    });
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
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;

    let config = node_config_with_activation_heights(ConfiguredActivationHeights {
        featurenet_upgrade_2: Some(FAT_POINTER_BINDING_UPGRADE),
        featurenet_upgrade_5: Some(carrier_height()),
        ..Default::default()
    });
    let network = test_network(&HARNESS_PARAMETERS, &config);
    let mut tf = TF::new_with_node_config(&HARNESS_PARAMETERS, &config);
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
    // This sibling is absent from the node's local index. The gate cannot resolve it.
    gen.next_block(&miner);
    tf.push_instr_load_pow(&point_tip_at_bft(&mut gen, &sibling.0.fat_ptr), SHOULD_DEFER);
    test_bytes(tf.write_to_bytes());
}

// R1. Keep the same decision across both switches and ask the real proposal host each time.
#[test]
fn crosslink_reorg_below_decided_snapshot() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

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
    tf.push_instr_expect_proposal_snapshot(Some(&pow[10].hash()), 0);

    // A higher snapshot on the competing branch cannot extend pow[9].
    for i in 0..7 {
        alt.next_block(&other);
        // Win first with a null pointer, then cite the earlier common decision.
        if i == 6 {
            point_tip_at_bft(&mut alt, &common);
        }
        tf.push_instr_load_pow(&alt.tip, 0);
    }
    tf.push_instr_expect_finalized_tip(Some(&pow[1].hash()), 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_expect_proposal_snapshot(None, 0);

    // Return to the original branch and cite the decision so fin can advance.
    for i in 0..4 {
        gen.next_block(&miner_addr);
        if i == 3 {
            point_tip_at_bft(&mut gen, fat_ptr);
        }
        pow.push(gen.tip.clone());
        tf.push_instr_load_pow(&gen.tip, 0);
    }
    tf.push_instr_expect_finalized_tip(Some(&pow[9].hash()), 0);
    tf.push_instr_expect_proposal_snapshot(Some(&pow[14].hash()), 0);
    test_bytes(tf.write_to_bytes());
}

// The fork-choice floor of Rule F2 of the Trailing Finality ZIP: a decision does not move the node, `fin` does, and
// `fin` moves only where the best chain changes. The old shape of this test asserted the
// opposite -- that deciding a snapshot collapsed the node onto that branch -- which is the
// behaviour §4.3 replaces.
#[test]
fn crosslink_pow_follows_the_heaviest_chain_until_fin_moves_to_the_decided_branch() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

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

    // Branch A still extends, because `fin` is below the fork.
    tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
    tf.push_instr_expect_pow_chain_length(20 + BONDED_SHIFT, 0);

    let fat_pointer_to_tfc = FatPointerToTFC {
        zk: None,
        vote_for_block_without_finalizer_public_key: bft
            .0
            .fat_ptr
            .vote_for_block_without_finalizer_public_key,
        signatures: bft
            .0
            .fat_ptr
            .signatures
            .iter()
            .map(|sig| FatPointerSignature {
                pub_key: sig.pub_key,
                vote_signature: sig.vote_signature,
            })
            .collect(),
    };

    // Branch B overtakes: eight more blocks, the last of them citing the decided bft-block. Only
    // the tip's pointer matters, since `candidate` reads the best tip.
    for _ in 14..21 {
        pow.push(genb.next_block(&miner_addr2));
        tf.push_instr_load_pow(&genb.tip, 0);
    }
    genb.next_block(&miner_addr2);
    genb.tip = Arc::new(Block {
        fat_pointer_to_tfc,
        header: Arc::new(BlockHeader {
            version: 5,
            ..*genb.tip.header
        }),
        ..genb.tip.as_ref().clone()
    });
    pow.push(genb.tip.clone());
    tf.push_instr_load_pow(&genb.tip, 0);

    // Branch B is now the best chain and its tip cites the decision, so `fin` reaches pow[9].
    tf.push_instr_expect_pow_chain_length(22 + BONDED_SHIFT, 0);
    tf.push_instr_expect_pow_block_finality(&pow[9].hash(), Some(TFLBlockFinality::Finalized), 0);

    // With `fin` on branch B, branch A is gone: a block extending it forks below the finalized
    // tip, which is the fork-choice floor as Zebra enforces it (§4.3, §6.3).
    tf.push_instr_load_pow(&gen.next_block(&miner_addr), SHOULD_DEFER);
    tf.push_instr_expect_pow_chain_length(22 + BONDED_SHIFT, 0);

    test_bytes(tf.write_to_bytes());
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
    for _ in 21..108 {
        tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
    }
    gen.next_block(&miner_addr);
    tf.push_instr_load_pow(&point_tip_at_bft(&mut gen, &first_citation), 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    tf.push_instr_check_pos(&next, 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[0].hash()), 0);

    // This commit discards branch B.
    gen.next_block(&miner_addr);
    tf.push_instr_load_pow(&point_tip_at_bft(&mut gen, &first_citation), 0);
    tf.push_instr_expect_bft_dropped(true, Some(&decided_snapshot), 0);

    // A new process must recover the same reason for stopping BFT before doing more work.
    tf.push_instr_restart(true);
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
    tf.push_instr_expect_finalized_tip(Some(&pow[0].hash()), 0);
    tf.push_instr_expect_pow_chain_length(111 + BONDED_SHIFT, 0);
    tf.push_instr_mine_from_template(0);
    tf.push_instr_expect_pow_chain_length(112 + BONDED_SHIFT, 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[0].hash()), 0);

    tf.push_instr_restart(false);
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
    let block = TFC::new(&HARNESS_PARAMETERS, 2, BftHeight(0), FatPointerToTFC::null(), headers, Vec::new(), BlockHeight64(0)).expect("sigma linked headers");
    TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(block, BftHeight64(0), 0, &[]))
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
    let proposal = create_pos_and_ptr_to_finalize_pow(0, FatPointerToTFC::null(), &side[1..4], &[]);
    assert_eq!(pow.len(), 10);

    tf.push_instr_check_pos(&proposal, SHOULD_DEFER);
    tf.push_instr_expect_rejection_reason("NeedsBlock", 0);
    tf.push_instr_recv_pow(&side[0], 0, 0);
    tf.push_instr_check_pos(&proposal, 0);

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

    let fat_pointer_to_tfc = FatPointerToTFC {
        zk: None,
        vote_for_block_without_finalizer_public_key: bft
            .0
            .fat_ptr
            .vote_for_block_without_finalizer_public_key,
        signatures: bft
            .0
            .fat_ptr
            .signatures
            .iter()
            .map(|sig| FatPointerSignature {
                pub_key: sig.pub_key,
                vote_signature: sig.vote_signature,
            })
            .collect(),
    };

    // Branch A's next block cites a bft-block whose snapshot is branch B's pow[9]. It is σ + 1
    // above that snapshot, so only Last Final Snapshot can refuse it.
    gen.next_block(&miner_addr);
    gen.tip = Arc::new(Block {
        fat_pointer_to_tfc,
        header: Arc::new(BlockHeader {
            version: 5,
            ..*gen.tip.header
        }),
        ..gen.tip.as_ref().clone()
    });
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
    // Ironwood (NU6.3) note-commitment root. Its type is orchard::tree::Root and its value is
    // ignored by the chain-history commitment before NU6.3 (which regtest never reaches), so an
    // empty tree root is correct for every block we generate.
    ironwood_root: orchard::tree::Root,

    history_tree: HistoryTree,

    tip: Arc<Block>,

    // Every output of every generated block not yet spent by a generated block, so a block's
    // coinbase can include its transactions' fees and a test can find coinbase to spend.
    utxos: std::collections::HashMap<zebra_chain::transparent::OutPoint, zebra_chain::transparent::Utxo>,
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
            network: Network::new_regtest(Default::default()),
            sapling_root: sapling::tree::NoteCommitmentTree::default().root(),
            orchard_root: orchard::tree::NoteCommitmentTree::default().root(),
            ironwood_root: orchard::tree::NoteCommitmentTree::default().root(),
            history_tree: HistoryTree::default(),
            tip: tip.clone(),
            utxos: Default::default(),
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
        let time = chrono::DateTime::<Utc>::from_timestamp(1758127904, 0).expect("valid time");

        // Regtest difficulty is constant; Ironwood v6 expects the same threshold for the
        // first block after genesis as for every later block (the old special-cased value is
        // now rejected as InvalidDifficultyThreshold).
        let difficulty_threshold =
            CompactDifficulty::from_bytes_in_display_order(&[0x20, 0x0f, 0x0f, 0x0f]).unwrap();

        // Nothing precedes this block but genesis, so its transactions spend nothing and pay no fee.
        let tip = BlockGen::create_block(
            &network,
            miner_addr,
            BlockHeight(1),
            genesis_hash,
            time,
            &history_tree,
            difficulty_threshold,
            extra_txs,
            zebra_chain::amount::Amount::zero(),
        );
        let mut gen = BlockGen {
            network,
            history_tree,
            sapling_root: sapling::tree::NoteCommitmentTree::default().root(),
            orchard_root: orchard::tree::NoteCommitmentTree::default().root(),
            ironwood_root: orchard::tree::NoteCommitmentTree::default().root(),
            tip: tip.clone(),
            utxos: Default::default(),
        };
        gen.record_block(&tip);
        gen
    }

    /// Records `block`'s outputs as unspent and removes the outputs it spends.
    fn record_block(&mut self, block: &Block) {
        let height = block.coinbase_height().expect("generated blocks have a height");
        for tx in &block.transactions {
            for outpoint in tx.spent_outpoints() {
                self.utxos.remove(&outpoint);
            }
            let hash = tx.hash();
            for (index, output) in tx.outputs().iter().enumerate() {
                self.utxos.insert(
                    zebra_chain::transparent::OutPoint::from_usize(hash, index),
                    zebra_chain::transparent::Utxo { output: output.clone(), height, from_coinbase: tx.is_coinbase() },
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
                utxos.insert(outpoint, zebra_chain::transparent::Utxo { output: output.clone(), height, from_coinbase: false });
            }
        }
        total
    }

    /// The oldest unspent coinbase output paying `key` that the next block may spend.
    fn mature_coinbase_for(&self, key: &TestKey) -> Option<(zebra_chain::transparent::OutPoint, zebra_chain::transparent::Output)> {
        let next_height = self.tip.coinbase_height().expect("generated blocks have a height").0 + 1;
        let lock_script = key.lock_script();
        self.utxos
            .iter()
            .filter(|(_, utxo)| {
                utxo.from_coinbase
                    && utxo.output.lock_script == lock_script
                    && next_height >= utxo.height.0 + zebra_chain::transparent::MIN_TRANSPARENT_COINBASE_MATURITY
            })
            .min_by_key(|(outpoint, utxo)| (utxo.height, outpoint.hash.0, outpoint.index))
            .map(|(outpoint, utxo)| (*outpoint, utxo.output.clone()))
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

    /// `builder_coinbase`'s transaction built directly, for a transparent miner at a height that
    /// pays no funding streams or lockbox disbursements; `None` otherwise. The builder loads the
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
        use zebra_chain::parameters::subsidy::{block_subsidy, funding_stream_values, miner_subsidy};

        let Address::Transparent(addr) = miner_addr else { return None };
        if NetworkUpgrade::current(network, height) < NetworkUpgrade::Nu6_3 {
            return None;
        }
        let subsidy = block_subsidy(height, network).ok()?;
        if !funding_stream_values(height, network, subsidy).ok()?.is_empty() || !network.lockbox_disbursements(height).is_empty() {
            return None;
        }
        let miner_reward = (miner_subsidy(height, network, subsidy).ok()? + txs_fee).ok()?;
        let lock_script = match addr {
            TransparentAddress::PublicKeyHash(hash) => [&[0x76, 0xa9, 0x14][..], &hash[..], &[0x88, 0xac]].concat(),
            TransparentAddress::ScriptHash(hash) => [&[0xa9, 0x14][..], &hash[..], &[0x87]].concat(),
        };
        let data = BlockGen::miner_params(network, miner_addr).data().as_ref().map(|data| data.to_bytes()).unwrap_or_default();
        Some(Transaction::V6 {
            network_upgrade: NetworkUpgrade::current(network, height),
            lock_time: LockTime::unlocked(),
            expiry_height: height,
            inputs: vec![zebra_chain::transparent::Input::Coinbase { height, data, sequence: u32::MAX }],
            outputs: vec![zebra_chain::transparent::Output::new(miner_reward, zebra_chain::transparent::Script::new(&lock_script))],
            sapling_shielded_data: None,
            orchard_shielded_data: None,
            ironwood_shielded_data: None,
        })
    }

    pub fn create_block(
        network: &Network,
        miner_addr: &Address,
        height: BlockHeight,
        previous_block_hash: BlockHash,
        time: DateTime<Utc>,
        history_tree: &HistoryTree,
        difficulty_threshold: CompactDifficulty,
        extra_txs: &[Arc<Transaction>],
        txs_fee: zebra_chain::amount::Amount<zebra_chain::amount::NonNegative>,
    ) -> Arc<zebra_chain::block::Block> {
        let coinbase_tx = BlockGen::fast_coinbase(network, miner_addr, height, txs_fee)
            .unwrap_or_else(|| BlockGen::builder_coinbase(network, miner_addr, height, txs_fee));

        let mut transactions: Vec<Arc<Transaction>> = Vec::with_capacity(1 + extra_txs.len());
        transactions.push(coinbase_tx.into());
        transactions.extend(extra_txs.iter().cloned());

        // Both roots must cover *every* transaction in the block, not just the coinbase.
        let merkle_root: merkle::Root = transactions.iter().collect();
        let fat_pointer_to_tfc = FatPointerToTFC::null();
        let commitment_bytes =
            BlockGen::commitment_bytes(network, height, history_tree, &transactions, &fat_pointer_to_tfc, None);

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
    /// commits to the auth data of every transaction and, from FeaturenetUpgrade2, to the pointer
    /// (from FeaturenetUpgrade5, beside ZIP 244's commitment, then via a branch history).
    fn commitment_bytes(
        network: &Network,
        height: BlockHeight,
        history_tree: &HistoryTree,
        transactions: &[Arc<Transaction>],
        fat_pointer: &FatPointerToTFC,
        history_root: Option<[u8; 32]>,
    ) -> [u8; 32] {
        use zebra_chain::block::fat_pointer_history::{active, History, Layer};
        // A newly generated block starts with a null citation. Once there is a citation on
        // this branch the caller must stamp the block with its pointer and actual history.
        let history_root = history_root.or_else(|| {
            (active(network, height) && fat_pointer == &FatPointerToTFC::null())
                .then(|| History::new(Layer::Pow).root())
        });
        if NetworkUpgrade::Heartwood.activation_height(network) == Some(height) {
            return [0u8; 32];
        }
        match NetworkUpgrade::current(network, height) {
            NetworkUpgrade::Heartwood | NetworkUpgrade::Canopy => {
                <[u8; 32]>::from(history_tree.hash().unwrap_or([0u8; 32].into()))
            }
            _ => {
                let auth_data_root: merkle::AuthDataRoot = transactions.iter().collect();
                zebra_chain::block::block_commitments_at(
                    network,
                    height,
                    &history_tree
                        .hash()
                        .expect("history tree is non-empty after the Heartwood activation block"),
                    &auth_data_root,
                    fat_pointer,
                    history_root,
                )
                .expect("generator supplied the history for this upgrade")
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
            &block.fat_pointer_to_tfc,
            None,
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

    pub fn next_block_with_txs(
        &mut self,
        miner_addr: &Address,
        extra_txs: &[Arc<Transaction>],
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
                    ironwood: &self.ironwood_root,
                },
            )
            .unwrap();

        let height = zebra_chain::block::Height(self.tip.coinbase_height().unwrap().0 + 1);
        let hash = self.tip.header.hash();
        let time = self.tip.header.time + Duration::from_secs(70);

        let difficulty_threshold =
            CompactDifficulty::from_bytes_in_display_order(&[0x20, 0x0f, 0x0f, 0x0f]).unwrap();
        let fees = self.fees(extra_txs);
        self.tip = BlockGen::create_block(
            &self.network,
            miner_addr,
            height,
            hash,
            time,
            &self.history_tree,
            difficulty_threshold,
            extra_txs,
            fees,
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
    let mut tx = spend.clone();
    let Transaction::VCrosslink { inputs, .. } = &mut tx else {
        panic!("post-genesis regtest transactions are VCrosslink");
    };
    let zebra_chain::transparent::Input::PrevOut { unlock_script, .. } = &mut inputs[0] else {
        panic!("a spend's input names a previous output");
    };
    let mut bytes = unlock_script.as_raw_bytes().to_vec();
    bytes[8] ^= 1;
    *unlock_script = zebra_chain::transparent::Script::new(&bytes);
    tx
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
    let lock_script = key.lock_script();
    loop {
        let next_height = gen.tip.coinbase_height().expect("generated blocks have a height").0 + 1;
        let mut matured: Vec<_> = gen
            .utxos
            .iter()
            .filter(|(_, utxo)| {
                utxo.from_coinbase
                    && utxo.output.lock_script == lock_script
                    && next_height >= utxo.height.0 + zebra_chain::transparent::MIN_TRANSPARENT_COINBASE_MATURITY
            })
            .map(|(outpoint, utxo)| (utxo.height, *outpoint, utxo.output.clone()))
            .collect();
        if matured.len() >= count {
            matured.sort_by_key(|(height, outpoint, _)| (*height, outpoint.hash.0, outpoint.index));
            return matured.into_iter().take(count).map(|(_, outpoint, output)| (outpoint, output)).collect();
        }
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }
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
    // honest transaction from it is taken.
    let honest = transparent_spend(gen.next_upgrade(), &key, mature(&mut gen, &mut tf));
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
    // the bonded pool non-empty. The amounts after it depend on the issuance rules, which pay a
    // new bond in its own block, so this checks only that the pool moved.
    let target_key = zebrad::crosslink::test_format::test_finalizer_key(b"staking-target").0;
    let target = zcash_primitives::bft::FinalizerAddress::create(&target_key);
    let target_pub_key = target.pub_key.0;
    let input = mature(&mut gen, &mut tf);
    tf.push_instr_expect_pool_totals(0, 0, TEST_STAKE_IGNORED, 0);
    tf.push_instr_expect_finalizer_bank(target_pub_key, 0, 0);
    let bond = staking_tx_create_bond_funded(gen.next_upgrade(), b"funded-bond", target, 100_000_000, &key, input);
    let bond_key = bond.staking_action().expect("a staking transaction").bond_key().0;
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

    // a body that doesn't match the merkle root: from one peer, then the honest block from another
    let honest = gen.next_block(&miner);
    let mut forged = honest.as_ref().clone();
    forged.transactions.push(forged.transactions[0].clone());
    assert_eq!(forged.hash(), honest.hash());
    tf.push_instr_recv_pow(&forged, 0, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("merkle", 0);
    tf.push_instr_recv_pow(&honest, 1, 0);
    chain_length += 1;
    tf.push_instr_expect_pow_chain_length(chain_length, 0);

    // the same forger again: the node no longer asks a peer for a hash it served bad bytes
    // under, so the honest block comes from another peer, but it still asks the forger for
    // other blocks
    let honest = gen.next_block(&miner);
    let mut forged = honest.as_ref().clone();
    forged.transactions.push(forged.transactions[0].clone());
    tf.push_instr_recv_pow(&forged, 0, SHOULD_FAIL);
    tf.push_instr_recv_pow(&honest, 4, 0);
    chain_length += 1;
    tf.push_instr_expect_pow_chain_length(chain_length, 0);
    tf.push_instr_recv_pow(&gen.next_block(&miner), 0, 0);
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
// it. The amount must be 0 unless the bond is funded: the per-tx value balance must be
// non-negative, and coinbase outputs can't fund it before they mature (100 blocks).
// `target_finalizer` is a FinalizerAddress (a signed capability), not a bare key: consensus
// verifies its embedded signature (delegation.rs `addr.verify()`), so it must be minted from a
// real signing key via `FinalizerAddress::create`. The bond key is a real key for the same
// reason: consensus verifies the action's signature against it (check::staking_action_signature),
// so `bond_seed` names a key rather than supplying the pubkey bytes directly.
fn staking_tx_create_bond(
    upgrade: NetworkUpgrade,
    bond_seed: &[u8],
    target_finalizer: zcash_primitives::bft::FinalizerAddress,
    amount_zats: u64,
) -> Arc<Transaction> {
    use zcash_primitives::transaction::StakingAction;

    signed_staking_tx(upgrade, bond_seed, 0, |unique_pubkey, signature| StakingAction::CreateNewDelegationBond {
        amount_zats,
        unique_pubkey,
        bond_salt: zcash_primitives::bft::BondSalt([0; 32]),
        target_finalizer,
        signature,
    })
}

/// A staking-only transaction whose action is signed by the bond key `bond_seed` names. `action`
/// builds the action from the bond's public key and a signature: it is called once with a blank
/// signature to find the sighash, then again with the real one. `expiry_height` only tells apart
/// transactions that would otherwise be identical; 0 means none.
fn signed_staking_tx(
    upgrade: NetworkUpgrade,
    bond_seed: &[u8],
    expiry_height: u32,
    action: impl Fn(zcash_primitives::bft::BondKey, zcash_primitives::bft::BondSignature) -> zcash_primitives::transaction::StakingAction,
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

        let secret = secp256k1::SecretKey::from_slice(&sha2::Sha256::digest(seed))
            .expect("a SHA-256 digest is a valid secret key");
        let public = secp256k1::PublicKey::from_secret_key(&secp256k1::Secp256k1::new(), &secret);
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
        let message = secp256k1::Message::from_digest_slice(sighash).expect("a sighash is 32 bytes");
        let signature = secp256k1::Secp256k1::new().sign_ecdsa(&message, &self.secret).serialize_der();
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

/// A VCrosslink transaction spending `inputs`, all locked to `key`, into `outputs`, optionally
/// carrying a staking action signed by the bond key its seed names. The fee is whatever the inputs
/// leave over; the caller picks it by choosing the outputs.
///
/// Signing order doesn't matter: the staking action signs the sighash with no input selected,
/// which commits to the inputs' outpoints and amounts but not their unlock scripts, and each input
/// signs a sighash that covers the staking action without its signature.
///
/// `upgrade` must be the network upgrade at the height of the block the transaction goes in: its
/// consensus branch id is signed over and checked. `BlockGen::next_upgrade` gives it for the next
/// block.
fn signed_tx(
    upgrade: NetworkUpgrade,
    key: Option<&TestKey>,
    inputs: &[(zebra_chain::transparent::OutPoint, zebra_chain::transparent::Output)],
    outputs: Vec<zebra_chain::transparent::Output>,
    staking: Option<(&[u8], &dyn Fn(zcash_primitives::bft::BondKey, zcash_primitives::bft::BondSignature) -> zcash_primitives::transaction::StakingAction)>,
    expiry_height: u32,
) -> Arc<Transaction> {
    use zebra_chain::transaction::HashType;

    let network_upgrade = upgrade;
    let build = |unlock_scripts: &[zebra_chain::transparent::Script], staking_signature: zcash_primitives::bft::BondSignature| {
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
            let bond_pub_key = zebrad::crosslink::test_format::test_finalizer_key(bond_seed).1;
            action(zcash_primitives::bft::BondKey(bond_pub_key.0), staking_signature)
        });
        Arc::new(Transaction::VCrosslink {
            network_upgrade,
            lock_time: LockTime::unlocked(),
            expiry_height: BlockHeight(expiry_height),
            inputs,
            outputs: outputs.clone(),
            sapling_shielded_data: None,
            orchard_shielded_data: None,
            ironwood_shielded_data: None,
            staking_action,
        })
    };

    let blank_scripts = vec![zebra_chain::transparent::Script::new(&[]); inputs.len()];
    let previous_outputs = Arc::new(inputs.iter().map(|(_, output)| output.clone()).collect::<Vec<_>>());

    // The sighash covers the action without its signature (`sa.unsigned().tree_hash()` in
    // sighash.rs), so signing what the unsigned transaction hashes to leaves that hash unchanged.
    let staking_signature = match staking {
        Some((bond_seed, _)) => {
            let bond_signing_key = zebrad::crosslink::test_format::test_finalizer_key(bond_seed).0;
            let sighash = build(&blank_scripts, zcash_primitives::bft::BondSignature::NIL)
                .sighash(network_upgrade, HashType::ALL, previous_outputs.clone(), None)
                .expect("a VCrosslink transaction has a sighash");
            zcash_primitives::bft::BondSignature(<[u8; 64]>::from(bond_signing_key.sign(sighash.as_ref())))
        }
        None => zcash_primitives::bft::BondSignature::NIL,
    };

    let unsigned = build(&blank_scripts, staking_signature);
    let unlock_scripts: Vec<_> = inputs
        .iter()
        .enumerate()
        .map(|(index, (_, output))| {
            let key = key.expect("a transaction with inputs needs the key they are locked to");
            let script_code = output.lock_script.as_raw_bytes().to_vec();
            let sighash = unsigned
                .sighash(network_upgrade, HashType::ALL, previous_outputs.clone(), Some((index, script_code)))
                .expect("a VCrosslink transaction has a sighash");
            key.unlock_script(sighash.as_ref())
        })
        .collect();
    build(&unlock_scripts, staking_signature)
}

/// The fee a test transaction pays for the mempool to accept it: the ZIP-317 conventional fee, and
/// at least the cap of the size-based minimum relay fee.
///
/// The floor matters today: `conventional_actions` counts a VCrosslink transaction without a
/// staking action as 0 actions (STAKING_AUDIT S8), so its conventional fee is 0 and only the relay
/// fee rule applies. Once S8 is fixed the conventional fee takes over.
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

/// Bonds `amount_zats` to `target`, funded by `input` (locked to `key`), which also pays
/// `mempool_fee`; the rest comes back to `key`. Unlike an input-less staking action,
/// this pays a fee, so the mempool admits it.
fn staking_tx_create_bond_funded(
    upgrade: NetworkUpgrade,
    bond_seed: &[u8],
    target_finalizer: zcash_primitives::bft::FinalizerAddress,
    amount_zats: u64,
    key: &TestKey,
    input: (zebra_chain::transparent::OutPoint, zebra_chain::transparent::Output),
) -> Arc<Transaction> {
    use zcash_primitives::transaction::StakingAction;

    let create = move |unique_pubkey, signature| StakingAction::CreateNewDelegationBond {
        amount_zats,
        unique_pubkey,
        bond_salt: zcash_primitives::bft::BondSalt([0; 32]),
        target_finalizer,
        signature,
    };
    let bonded = zebra_chain::amount::Amount::<zebra_chain::amount::NonNegative>::try_from(amount_zats)
        .expect("a test bond amount is a valid amount");
    let input_value = input.1.value;
    let change = |fee: zebra_chain::amount::Amount<zebra_chain::amount::NonNegative>| {
        let spent = (bonded + fee).expect("bond plus fee is a valid amount");
        vec![zebra_chain::transparent::Output::new(
            (input_value - spent).expect("the input covers the bond and the fee"),
            key.lock_script(),
        )]
    };
    // The conventional fee depends only on the transaction's shape, not its amounts.
    let draft = signed_tx(upgrade, Some(key), &[input.clone()], change(zebra_chain::amount::Amount::zero()), Some((bond_seed, &create)), 0);
    let fee = mempool_fee(&draft);
    signed_tx(upgrade, Some(key), &[input], change(fee), Some((bond_seed, &create)), 0)
}

fn staking_tx_unbond(upgrade: NetworkUpgrade, bond_seed: &[u8]) -> Arc<Transaction> {
    use zcash_primitives::transaction::StakingAction;

    signed_staking_tx(upgrade, bond_seed, 0, |unique_pubkey, signature| StakingAction::BeginDelegationUnbonding {
        unique_pubkey,
        signature,
        spends: None,
    })
}

fn staking_tx_withdraw(upgrade: NetworkUpgrade, bond_seed: &[u8], amount_zats: u64, expiry_height: u32) -> Arc<Transaction> {
    use zcash_primitives::transaction::StakingAction;

    signed_staking_tx(upgrade, bond_seed, expiry_height, |unique_pubkey, signature| StakingAction::WithdrawDelegationBond {
        amount_zats,
        unique_pubkey,
        signature,
        spends: None,
    })
}

fn staking_tx_retarget(
    upgrade: NetworkUpgrade,
    bond_seed: &[u8],
    from_finalizer: zcash_primitives::bft::FinalizerAddress,
    to_finalizer: zcash_primitives::bft::FinalizerAddress,
) -> Arc<Transaction> {
    use zcash_primitives::transaction::StakingAction;

    signed_staking_tx(upgrade, bond_seed, 0, |unique_pubkey, signature| StakingAction::RetargetDelegationBond {
        unique_pubkey,
        signature,
        from_finalizer,
        to_finalizer,
        spends: None,
    })
}

#[test]
fn crosslink_pow_block_with_staking_tx() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen =
        BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    tf.push_instr_load_pow(&gen.tip, 0);

    // A validly-minted finalizer target (its embedded signature must verify in consensus).
    let target = zcash_primitives::bft::FinalizerAddress::create(
        &zebrad::crosslink::test_format::test_finalizer_key(b"staking-target").0,
    );

    // height 2 is the first height whose commitment is the ZIP-244 hashBlockCommitments
    // (height 1 carries the reserved all-zero commitment), so this exercises both the
    // merkle root and the auth-data commitment accounting for the extra transaction
    let block_with_tx =
        gen.next_block_with_txs(&miner_addr, &[staking_tx_create_bond(gen.next_upgrade(), b"staking-bond", target, 0)]);
    assert_eq!(block_with_tx.transactions.len(), 2);
    tf.push_instr_load_pow(&block_with_tx, 0);

    for _ in 3..5 {
        tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
    }
    tf.push_instr_expect_pow_chain_length(5, 0);

    // appending a transaction without rebuilding the header must be rejected: the
    // merkle root & commitment no longer match the transaction list
    let mut tampered = gen.next_block(&miner_addr).as_ref().clone();
    tampered
        .transactions
        .push(staking_tx_create_bond(gen.next_upgrade(), b"staking-bond-tampered", target, 0));
    tf.push_instr_load_pow(&tampered, SHOULD_FAIL);
    tf.push_instr_expect_pow_chain_length(5, 0);

    test_bytes(tf.write_to_bytes());
}

/// `create_pos_and_ptr_to_finalize_pow_at_round` at round 1, as the scenes were built: the
/// pointer is header bytes of every PoW block citing it, so the recorded block hashes
/// (`crosslink_block_hashes_without_featurenet_upgrade_2_are_unchanged`) depend on the round.
fn create_pos_and_ptr_to_finalize_pow(
    bft_height: u32,
    parent_fat_ptr: FatPointerToTFC,
    pow_blocks: &[Arc<Block>],
    sigs: &[FatPointerSignature],
) -> TFCAndFatPointerToItWrap {
    create_pos_and_ptr_to_finalize_pow_at_round(bft_height, parent_fat_ptr, pow_blocks, 1, sigs)
}

/// A TFC at `bft_height` over `pow_blocks`, with the fat pointer to it decided at `round`
/// with `sigs`. Under the nil roster of `HARNESS_PARAMETERS` the only certificate the node admits
/// from FeaturenetUpgrade2 is an empty one at round 0 (`certificate_is_valid`).
fn create_pos_and_ptr_to_finalize_pow_at_round(
    bft_height: u32,
    parent_fat_ptr: FatPointerToTFC,
    pow_blocks: &[Arc<Block>],
    round: u32,
    sigs: &[FatPointerSignature],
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
    // the snapshot is not carried. Before FeaturenetUpgrade5 the PoW-side fat-pointer check
    // resolves its height from the chain to enforce `pow_height >= snapshot + sigma + 1`.
    let block = TFC::new(
        &HARNESS_PARAMETERS,
        1,
        BftHeight(bft_height),
        parent_fat_ptr,
        hdrs,
        Vec::new(),
        BlockHeight64(0),
    )
    .expect("valid PoS block");

    // TODO:
    let _sig = FatPointerSignature {
        pub_key: PubKeyID([0xabu8; 32]),
        vote_signature: [0xbcu8; 64],
    };

    TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(block, BftHeight64::from(BftHeight(bft_height)), round, sigs))
}

/// `next_pos_at_round` at round 1; see `create_pos_and_ptr_to_finalize_pow`.
fn next_pos(
    cur_bft_height: &mut u32,
    cur_fat_ptr: &mut FatPointerToTFC,
    pow_blocks: &[Arc<Block>],
    sigs: &[FatPointerSignature],
) -> TFCAndFatPointerToItWrap {
    next_pos_at_round(cur_bft_height, cur_fat_ptr, pow_blocks, 1, sigs)
}

fn next_pos_at_round(
    cur_bft_height: &mut u32,
    cur_fat_ptr: &mut FatPointerToTFC,
    pow_blocks: &[Arc<Block>],
    round: u32,
    sigs: &[FatPointerSignature],
) -> TFCAndFatPointerToItWrap {
    // NOTE: BFT heights are 0-based: a block's height is the chain position it will
    // occupy (validate_tfc), so the first block is at height 0. Incrementing
    // *after* keeps the counter equal to the resulting chain *length*, which is what
    // EXPECT_POS_CHAIN_LENGTH callers pass it in as.
    let bft = create_pos_and_ptr_to_finalize_pow_at_round(*cur_bft_height, cur_fat_ptr.clone(), pow_blocks, round, sigs);
    *cur_bft_height += 1;
    *cur_fat_ptr = bft.0.fat_ptr.clone();
    bft
}

/// The TFC a finalizer would propose at `bft_height` on top of `parent`, finalizing the
/// block just below `tail`: `tail` is the sigma PoW blocks above that snapshot, as the node's own
/// proposer takes them. Version 2 and `do_not_include_until_bc_height` carried from the parent, as
/// the node proposes when no slashfork is scheduled at this height.
fn bft_proposal(
    params: &zcash_primitives::bft::ZcashCrosslinkParameters,
    bft_height: u32,
    parent: FatPointerToTFC,
    parent_do_not_include: u64,
    tail: &[Arc<Block>],
) -> TFC {
    let headers = tail.iter().map(|b| zebrad::crosslink::bc_hdr_to_lrz(b.header.as_ref())).collect();
    TFC::new(params, 2, BftHeight(bft_height), parent, headers, Vec::new(), BlockHeight64(parent_do_not_include)).expect("a proposal over sigma linked headers")
}

/// The bytes a proposer sends for `block`: what tenderlink carries as the proposal value.
fn bft_proposal_value(block: &TFC) -> Vec<u8> {
    block.zcash_serialize_to_vec().expect("a TFC serializes")
}

/// The fat pointer finalizers make by precommitting `block` at BFT `height` and `round`: one
/// signature per finalizer, each over the vote (its key, the block's hash, the height, and the
/// round with the commit bit), with the height's vote namespace appended unless it is nil.
/// Finalizers are named by the seeds their keys come from, as everywhere in these tests.
fn signed_fat_pointer(
    block: &TFC,
    height: u64,
    round: u32,
    finalizer_seeds: &[&[u8]],
    vote_namespace: &VoteNamespace,
) -> FatPointerToTFC {
    let unsigned = FatPointerToTFC::from_parts(block.blake3_hash(), BftHeight64(height), round, &[]);
    certificate_over(unsigned.vote_for_block_without_finalizer_public_key, finalizer_seeds, vote_namespace)
}

/// A fat pointer whose vote bytes are `template` (block hash, height, round with the commit bit),
/// signed by the finalizers with these seeds in the order given, each over its key and the
/// template, with the namespace appended unless it is nil. For certificates a node would not
/// make: the template is taken as given.
fn certificate_over(template: [u8; 44], finalizer_seeds: &[&[u8]], vote_namespace: &VoteNamespace) -> FatPointerToTFC {
    let signatures: Vec<FatPointerSignature> = finalizer_seeds
        .iter()
        .map(|seed| {
            let (key, pub_key) = zebrad::crosslink::test_format::test_finalizer_key(seed);
            let mut signed = pub_key.0.to_vec();
            signed.extend_from_slice(&template);
            if *vote_namespace != VoteNamespace::NIL {
                signed.extend_from_slice(&vote_namespace.0);
            }
            FatPointerSignature { pub_key, vote_signature: <[u8; 64]>::from(key.sign(&signed)) }
        })
        .collect();
    FatPointerToTFC { vote_for_block_without_finalizer_public_key: template, signatures, zk: None }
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
    assert_eq!(block.version, 2);
    let value = bft_proposal_value(&block);
    assert_eq!(TFC::zcash_deserialize(&value[..]).expect("the value parses as a TFC"), block);

    let seeds: [&[u8]; 3] = [b"finalizer-0", b"finalizer-1", b"finalizer-2"];
    let namespace = VoteNamespace([7; 32]);
    for (signed_for, checked_with, verifies) in
        [(VoteNamespace::NIL, VoteNamespace::NIL, true), (namespace, namespace, true), (namespace, VoteNamespace::NIL, false), (VoteNamespace::NIL, namespace, false)]
    {
        let fat_ptr = signed_fat_pointer(&block, 0, 1, &seeds, &signed_for);
        assert_eq!(fat_ptr.signatures.len(), seeds.len());
        assert_eq!(fat_ptr.points_at_block_hash(), block.blake3_hash());
        assert_eq!(fat_ptr.validate_signatures(&checked_with), verifies, "signed for {signed_for:?}, checked with {checked_with:?}");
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
    let bft = next_pos(pos_h, fat_ptr, &pow_common[0..3], &[]);
    tf.push_instr_load_pos(&bft, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("nothing is bonded", 0);
    tf.push_instr_expect_pos_chain_length(0, 0);

    for _ in 4..7 {
        tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
    }
    tf.push_instr_expect_pow_chain_length(7, 0);

    test_bytes(tf.write_to_bytes());
}

/// A known bond entry with zero voting power does not make a usable genesis roster.
#[test]
fn crosslink_bft_genesis_with_zero_power_bond_is_refused() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let (key, _) = zebrad::crosslink::test_format::test_finalizer_key(b"zero-power-bond");
    let target = zcash_primitives::bft::FinalizerAddress::create(&key);
    let upgrade = NetworkUpgrade::current(&network, zebra_chain::block::Height(1));
    let bond = staking_tx_create_bond(upgrade, b"zero-power-bond", target, 0);
    let mut gen = BlockGen::init_at_genesis_plus_1_with_txs(
        network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr, &[bond],
    );
    let mut pow = vec![gen.tip.clone()];
    for _ in 2..=4 {
        pow.push(gen.next_block(&miner_addr));
    }
    for block in &pow {
        tf.push_instr_load_pow(block, 0);
    }

    let bft = next_pos(&mut 0, &mut FatPointerToTFC::null(), &pow[1..], &[]);
    tf.push_instr_load_pos(&bft, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("nothing is bonded", 0);
    tf.push_instr_expect_pos_chain_length(0, 0);
    test_bytes(tf.write_to_bytes());
}

fn incumbent_excluded_at(height: u64) -> TF {
    use zebrad::crosslink::test_format::test_finalizer_key;

    let (_, incumbent) = test_finalizer_key(synthetic_finalizer_seed(SUPPLIED_FINALIZER).as_bytes());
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
    use zcash_primitives::bft::FinalizerAddress;
    use zebrad::crosslink::test_format::test_finalizer_key;

    // The incumbent votes through height 3. At height 4 only the newcomer is eligible.
    let mut tf = incumbent_excluded_at(4);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = bonded_start(&mut tf, regtest_network(&HARNESS_PARAMETERS));
    let mut pow = vec![gen.tip.clone()];
    for _ in 0..8 {
        pow.push(gen.next_block(&miner));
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

    // Only the sibling snapshot has the newcomer. A second bond contributes zero.
    let (new, newcomer) = test_finalizer_key(b"snapshot newcomer");
    let (empty, zero) = test_finalizer_key(b"snapshot zero");
    let bond = staking_tx_create_bond_funded(
        gen.next_upgrade(), b"new stake", FinalizerAddress::create(&new), 100_000_000,
        &key, gen.mature_coinbase_for(&key).expect("mature coinbase"),
    );
    let unfunded = staking_tx_create_bond(
        gen.next_upgrade(), b"zero stake", FinalizerAddress::create(&empty), 0,
    );
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[bond, unfunded]), 0);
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
    tf.push_instr_expect_roster_includes(zero.0, TEST_STAKE_IGNORED, SHOULD_FAIL);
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
    let (prv_key, pub_key) =
        zebrad::crosslink::test_format::test_finalizer_key("some_pub_key".as_bytes());
    let target = zcash_primitives::bft::FinalizerAddress::create(&prv_key);
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    let mut pow_common = vec![gen.tip.clone()];
    while gen.mature_coinbase_for(&miner).is_none() {
        pow_common.push(gen.next_block(&miner_addr));
    }
    let input = gen.mature_coinbase_for(&miner).expect("mined coinbase matured");
    let bond = staking_tx_create_bond_funded(gen.next_upgrade(), b"newcomer-bond", target, 100_000_000, &miner, input);
    pow_common.push(gen.next_block_with_txs(&miner_addr, &[bond]));
    for _ in 0..3 {
        pow_common.push(gen.next_block(&miner_addr));
    }
    for block in &pow_common {
        tf.push_instr_load_pow(block, 0);
    }

    // The three headers after the bond point back to its positive-stake block.
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());
    let bft = next_pos(pos_h, fat_ptr, &pow_common[pow_common.len() - 3..], &[]);
    tf.push_instr_load_pos(&bft, 0);
    tf.push_instr_expect_roster_includes(pub_key.0, TEST_STAKE_IGNORED, 0);

    test_bytes(tf.write_to_bytes());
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
/// The merkle root still matches the transaction list; the commitment is recomputed, which
/// changes it only from FeaturenetUpgrade2, where it binds the pointer. The block hash does
/// change, which is why this has to happen before the next block is generated from this one.
fn point_tip_at_bft(gen: &mut BlockGen, fat_ptr: &FatPointerToTFC) -> Arc<Block> {
    point_tip_with_history(gen, fat_ptr, None)
}

fn point_tip_with_history(gen: &mut BlockGen, fat_ptr: &FatPointerToTFC, root: Option<[u8; 32]>) -> Arc<Block> {
    let height = gen.tip.coinbase_height().expect("generated blocks have a height");
    // The generator pushes a block into its history tree only when it builds the next one, so the
    // tree still ends at the tip's parent, which is what the tip's commitment covers.
    let commitment_bytes =
        BlockGen::commitment_bytes(&gen.network, height, &gen.history_tree, &gen.tip.transactions, fat_ptr, root);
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
/// sigma confirmations above it -- so bft2 over [P6,P7,P8] is what puts the marker on P5. Before
/// FeaturenetUpgrade5 a certificate may only be carried by a PoW block at `snapshot + sigma + 1`
/// or above (bft0's earliest legal carrier is P7); the interleave cites each one in the first
/// block built after it, which is exactly that minimum.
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
// - `crosslink_block_hashes_without_featurenet_upgrade_2_are_unchanged`: it pins scene 1's hashes
//   as recorded before the fat pointer was bound into the header (commit 32a059c6), when the
//   scene had no roster and unsigned certificates.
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
        false => next_pos(pos_h, fat_ptr, window, &[]),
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
    let activation = bootstrap.activation_height().unwrap();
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
        .map(|instr| Arc::new(Block::zcash_deserialize(instr.data_slice(&bytes)).expect("the scene's blocks parse")))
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
    *zebrad::crosslink::TEST_READ_OPTIONS.lock().unwrap() = zebrad::crosslink::test_format::ReadOptions { trusted_before, race: false, importing_prefix: true };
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
/// set panic = "abort". The block is valid in every other way, so nothing rejects it earlier.
#[test]
fn crosslink_reject_pow_block_with_oversized_staking_amount() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen =
        BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    tf.push_instr_load_pow(&gen.tip, 0);

    let target = zcash_primitives::bft::FinalizerAddress::create(
        &zebrad::crosslink::test_format::test_finalizer_key(b"staking-target").0,
    );
    let oversized = zebra_chain::amount::MAX_MONEY as u64 + 1;
    let block = gen.next_block_with_txs(
        &miner_addr,
        &[staking_tx_create_bond(gen.next_upgrade(), b"oversized-bond", target, oversized)],
    );
    tf.push_instr_load_pow(&block, SHOULD_FAIL);

    // Answering this needs the node still running, with its chain unchanged.
    tf.push_instr_expect_pow_chain_length(2, 0);

    test_bytes(tf.write_to_bytes());
}

/// `coinbase` rebuilt as a VCrosslink transaction that also creates a bond of `amount_zats`, signed
/// by the bond key. Its outputs are unchanged, so nothing pays for the bond.
fn coinbase_creating_bond(
    coinbase: &Transaction,
    upgrade: NetworkUpgrade,
    bond_seed: &[u8],
    target_finalizer: zcash_primitives::bft::FinalizerAddress,
    amount_zats: u64,
) -> Transaction {
    use zebra_chain::transaction::HashType;
    use zcash_primitives::transaction::StakingAction;

    let (bond_signing_key, bond_pub_key) = zebrad::crosslink::test_format::test_finalizer_key(bond_seed);
    let build = |signature: zcash_primitives::bft::BondSignature| Transaction::VCrosslink {
        network_upgrade: upgrade,
        lock_time: LockTime::unlocked(),
        expiry_height: coinbase.expiry_height().expect("a coinbase expires at its own height"),
        inputs: coinbase.inputs().to_vec(),
        outputs: coinbase.outputs().to_vec(),
        sapling_shielded_data: None,
        orchard_shielded_data: None,
        ironwood_shielded_data: None,
        staking_action: Some(StakingAction::CreateNewDelegationBond {
            amount_zats,
            unique_pubkey: zcash_primitives::bft::BondKey(bond_pub_key.0),
            bond_salt: zcash_primitives::bft::BondSalt([0; 32]),
            target_finalizer,
            signature,
        }),
    };

    let sighash = build(zcash_primitives::bft::BondSignature::NIL)
        .sighash(upgrade, HashType::ALL, Arc::new(Vec::new()), None)
        .expect("a VCrosslink transaction has a sighash");
    build(zcash_primitives::bft::BondSignature(<[u8; 64]>::from(bond_signing_key.sign(sighash.as_ref()))))
}

/// A coinbase that creates a bond, with its outputs still paying the full subsidy, is rejected.
/// Coinbase balance leaves staking value out, so this used to mint the bond from nothing. The bad
/// block is built on a copy of the generator, so the good block at the same height follows it.
#[test]
fn crosslink_reject_pow_block_with_staking_action_in_coinbase() {
    set_test_name(function_name!());
    let mut tf = TF::new(&HARNESS_PARAMETERS);

    let network = regtest_network(&HARNESS_PARAMETERS);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let mut gen =
        BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    tf.push_instr_load_pow(&gen.tip, 0);

    let target = zcash_primitives::bft::FinalizerAddress::create(
        &zebrad::crosslink::test_format::test_finalizer_key(b"staking-target").0,
    );
    const BOND_ZATS: u64 = 1_000_000_000_000;
    let upgrade = gen.next_upgrade();
    let mut bad_gen = gen.clone();
    let honest = bad_gen.next_block(&miner_addr);
    let coinbase = coinbase_creating_bond(&honest.transactions[0], upgrade, b"coinbase-bond", target, BOND_ZATS);
    tf.push_instr_load_pow(&bad_gen.tip_with_coinbase(&honest, coinbase), SHOULD_FAIL);

    // Answering this needs the node still running, with its chain unchanged.
    tf.push_instr_expect_pow_chain_length(2, 0);

    tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
    tf.push_instr_expect_pow_chain_length(3, 0);

    test_bytes(tf.write_to_bytes());
}

/// Takes three bonds through a lifecycle in real blocks, and at each stage offers a block with a
/// pair of actions that each apply alone but not together: unbond then retarget (STAKING_AUDIT
/// S3), and one bond withdrawn twice, which also panicked the commit. Both were accepted before
/// 65c7e1b4. Each bad block is built on a copy of the generator, so the good block at the same
/// height follows it; the node must reject the bad one and still accept the good one.
#[test]
fn crosslink_reject_action_on_a_bond_after_it_unbonds_or_withdraws_in_the_block() {
    set_test_name(function_name!());

    // The shortest realistic calendar keeps the lifecycle to a few dozen blocks rather than 300.
    let params = HARNESS_PARAMETERS;
    let staking = short_staking(&params);
    let params = zcash_primitives::bft::ZcashCrosslinkParameters { staking, ..params };
    let mut tf = TF::new(&params);

    let network = regtest_network(&params);
    let miner_addr = Address::decode(&network, "t27eWDgjFYJGVXmzrXeVjnb5J3uXDM9xH9v").unwrap();
    let finalizer = |seed: &[u8]| {
        zcash_primitives::bft::FinalizerAddress::create(&zebrad::crosslink::test_format::test_finalizer_key(seed).0)
    };
    let (target, other) = (finalizer(b"finalizer-a"), finalizer(b"finalizer-b"));

    let mut gen =
        BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner_addr);
    tf.push_instr_load_pow(&gen.tip, 0);
    let height = |gen: &BlockGen| gen.tip.coinbase_height().expect("generated blocks have a height").0;
    let mine_empty_until = |gen: &mut BlockGen, tf: &mut TF, next_height: u32| {
        while height(gen) + 1 < next_height {
            tf.push_instr_load_pow(&gen.next_block(&miner_addr), 0);
        }
    };

    // Unbonding needs action_delay blocks after creation, withdrawal the same after unbonding,
    // and both must land in a staking day window: the start of the next two periods.
    const CREATED: u32 = 2;
    let unbond = staking.period;
    let withdraw = 2 * staking.period;
    for (at, after) in [(unbond, CREATED), (withdraw, unbond)] {
        assert!(at >= after + staking.action_delay && at % staking.period < staking.day_window);
    }

    let block = gen.next_block_with_txs(
        &miner_addr,
        &[
            staking_tx_create_bond(gen.next_upgrade(), b"bond-a", target, 0),
            staking_tx_create_bond(gen.next_upgrade(), b"bond-b", target, 0),
            staking_tx_create_bond(gen.next_upgrade(), b"bond-c", target, 0),
        ],
    );
    assert_eq!(height(&gen), CREATED);
    tf.push_instr_load_pow(&block, 0);

    mine_empty_until(&mut gen, &mut tf, unbond);
    let block = gen.next_block_with_txs(&miner_addr, &[staking_tx_unbond(gen.next_upgrade(), b"bond-a"), staking_tx_unbond(gen.next_upgrade(), b"bond-b")]);
    tf.push_instr_load_pow(&block, 0);

    // Bond C unbonds, then retargets in the same block. Each is valid on its own here.
    let bad = gen
        .clone()
        .next_block_with_txs(&miner_addr, &[staking_tx_unbond(gen.next_upgrade(), b"bond-c"), staking_tx_retarget(gen.next_upgrade(), b"bond-c", target, other)]);
    tf.push_instr_load_pow(&bad, SHOULD_FAIL);
    tf.push_instr_expect_pow_chain_length(unbond as usize + 1, 0);
    let block = gen.next_block_with_txs(&miner_addr, &[staking_tx_retarget(gen.next_upgrade(), b"bond-c", target, other)]);
    tf.push_instr_load_pow(&block, 0);

    mine_empty_until(&mut gen, &mut tf, withdraw);
    let block = gen.next_block_with_txs(&miner_addr, &[staking_tx_withdraw(gen.next_upgrade(), b"bond-b", 0, 0)]);
    tf.push_instr_load_pow(&block, 0);

    // Bond A withdrawn twice in one block: two transactions, told apart by their expiry.
    let bad = gen.clone().next_block_with_txs(
        &miner_addr,
        &[staking_tx_withdraw(gen.next_upgrade(), b"bond-a", 0, 0), staking_tx_withdraw(gen.next_upgrade(), b"bond-a", 0, 10_000)],
    );
    tf.push_instr_load_pow(&bad, SHOULD_FAIL);
    tf.push_instr_expect_pow_chain_length(withdraw as usize + 1, 0);
    let block = gen.next_block_with_txs(&miner_addr, &[staking_tx_withdraw(gen.next_upgrade(), b"bond-a", 0, 0)]);
    tf.push_instr_load_pow(&block, 0);
    tf.push_instr_expect_pow_chain_length(withdraw as usize + 2, 0);

    test_bytes(tf.write_to_bytes());
}

/// From FeaturenetUpgrade4 a bond withdraws only once the chain the block extends has finalized
/// the height the selected withdrawal finality rule requires (#287). A withdrawal waits while
/// finality is stalled, so the stake stays slashable.
///
/// The bond unbonds on one staking day and is withdrawn on the next. No block cites a TFC,
/// so finality is stalled and the withdrawal is refused. Then the tip cites a TFC finalizing
/// the block just below the required height, which is still refused, and then one finalizing the
/// required height itself, which lets it through. The heights follow the selected rule, so the
/// scene holds for each of `zcash_primitives::bft::WithdrawalFinality`'s rules. With the rule off
/// (`WITHDRAWAL_FINALITY` is `None`) both refusals are accepted and this fails.
#[test]
fn crosslink_withdrawal_waits_for_finality_from_featurenet_upgrade_4() {
    set_test_name(function_name!());
    test_bytes(withdrawal_finality_scene(WithdrawalCase::Boundary));
}

/// As `crosslink_withdrawal_waits_for_finality_from_featurenet_upgrade_4`, with the TFC
/// that finalizes far enough cited before the first withdrawal, which then goes through: the
/// refusals there come from finality alone.
#[test]
fn crosslink_withdrawal_waits_for_finality_from_featurenet_upgrade_4_control() {
    set_test_name(function_name!());
    test_bytes(withdrawal_finality_scene(WithdrawalCase::Early));
}

/// As `crosslink_withdrawal_waits_for_finality_from_featurenet_upgrade_4`, on a chain where
/// FeaturenetUpgrade3 is active and FeaturenetUpgrade4 is not: the first withdrawal goes through
/// while finality is stalled, as it does on nodes that predate the rule.
#[test]
fn crosslink_withdrawal_needs_no_finality_before_featurenet_upgrade_4() {
    set_test_name(function_name!());
    test_bytes(withdrawal_finality_scene(WithdrawalCase::Legacy));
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
    Legacy,
    Fork,
}

fn withdrawal_finality_scene(case: WithdrawalCase) -> Vec<u8> {
    use std::collections::BTreeMap;
    use zcash_primitives::transaction::StakingAction;
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;

    const BOND: &[u8] = b"withdrawal-finality-bond";
    const REFUSAL: &str = "withdrawal waits for finality";

    // `bonded_start` bonds the supplied finalizer at height BONDED_SHIFT, which the day window
    // must reach, and three withdrawals must fit in a staking day after finality reaches the
    // start of it (rule D, or C with one period), which takes sigma + 1 blocks and one more for
    // the TFC that says so. The short calendar's window is shorter than either.
    let params = HARNESS_PARAMETERS;
    let sigma = params.bc_confirmation_depth_sigma as u32;
    let short = short_staking(&params);
    let day_window = short.day_window.max(BONDED_SHIFT as u32 + 1).max(2 * sigma + 4);
    let action_delay = short.action_delay.max(day_window + 1);
    let staking = zcash_primitives::bft::StakingParameters { day_window, action_delay, period: short.period.max(day_window + action_delay) };
    assert!(staking.is_valid());
    let params = zcash_primitives::bft::ZcashCrosslinkParameters { staking, ..params };
    // While no rule is selected the scene is built for D, so the control still runs.
    let rule = zcash_primitives::bft::WITHDRAWAL_FINALITY.unwrap_or(zcash_primitives::bft::WithdrawalFinality::NextStakingPeriod);
    let upgrade_4 = !matches!(case, WithdrawalCase::Legacy);
    let upgrade_3 = 1 + BONDED_SHIFT as u32 + 1;
    let node_config = node_config_with_activation_heights(ConfiguredActivationHeights {
        featurenet_upgrade_3: Some(upgrade_3),
        featurenet_upgrade_4: upgrade_4.then_some(upgrade_3 + 1),
        ..Default::default()
    });
    let mut tf = TF::new_with_node_config(&params, &node_config);
    let network = test_network(&params, &node_config);

    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = bonded_start(&mut tf, network.clone());
    let height = |gen: &BlockGen| gen.tip.coinbase_height().expect("generated blocks have a height").0;
    assert!(height(&gen) < upgrade_3);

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
    let signing_key = zebrad::crosslink::test_format::test_finalizer_key(synthetic_finalizer_seed(SUPPLIED_FINALIZER).as_bytes()).0;
    let target = zcash_primitives::bft::FinalizerAddress::create(&signing_key);

    // Decides the next TFC, finalizing `snapshot`: it carries the sigma blocks above it.
    // FeaturenetUpgrade2 is active here, so the genesis has the empty certificate at round 0, and
    // a later height is signed by SUPPLIED_FINALIZER, the whole roster, under the namespace and
    // quorum the stake at the previous snapshot decides by.
    // `previous_snapshot` is what the TFC below finalized, whose stake is this one's roster.
    let finalizing = |tf: &mut TF, blocks: &BTreeMap<u32, Arc<Block>>, pos_h: &mut u32, fat_ptr: &mut FatPointerToTFC, previous_snapshot: Option<u32>, snapshot: u32| {
        let tail: Vec<Arc<Block>> = (snapshot + 1..=snapshot + sigma).map(|height| blocks[&height].clone()).collect();
        let mut bft = create_pos_and_ptr_to_finalize_pow_at_round(*pos_h, fat_ptr.clone(), &tail, 0, &[]);
        assert_eq!(bft.0.block.snapshot_block_hash().0, blocks[&snapshot].hash().0);
        assert_eq!(previous_snapshot.is_none(), *pos_h == 0);
        if *pos_h > 0 {
            let bft_height = *pos_h;
            let strict = zebra_state::new_network::bft::strict_quorum_at(&network, previous_snapshot.map(zebra_chain::block::Height));
            let namespace = zebra_state::new_network::bft::namespace_for_bft_height(&[], BftHeight64::from(BftHeight(bft_height)), strict);
            let seed = synthetic_finalizer_seed(SUPPLIED_FINALIZER);
            bft.0.fat_ptr = signed_fat_pointer(&bft.0.block, bft_height.into(), 0, &[seed.as_bytes()], &namespace);
        }
        tf.push_instr_load_pos(&bft, 0);
        *pos_h += 1;
        *fat_ptr = bft.0.fat_ptr.clone();
        bft
    };

    // A bond earns from the block that creates it to the one before it unbonds, and withdraws
    // exactly what it then holds. `bonded_start` bonded the supplied finalizer at BONDED_SHIFT.
    const BONDED: u64 = 10_000_000;
    let bond_key = zebrad::crosslink::test_format::test_finalizer_key(BOND).1 .0;
    let withdrawn = {
        let upgrade_1 = NetworkUpgrade::FeaturenetUpgrade1.activation_height(&network).map(|height| height.0);
        let mut model = PayoutModel {
            bonds: vec![(zebrad::crosslink::test_format::test_finalizer_key(b"supplied-bond").1 .0, SUPPLIED_STAKE, target.pub_key.0)],
            banks: Default::default(),
            active_roster_max_n: params.active_roster_max_n,
        };
        for height in BONDED_SHIFT as u32..unbonded_at {
            if height == created_at {
                model.bonds.push((bond_key, BONDED, target.pub_key.0));
            }
            match upgrade_1.is_some_and(|upgrade_1| height >= upgrade_1) {
                true => model.pay_split(pos_issuance(&network, height)),
                false => model.pay_per_bond(pos_issuance(&network, height)),
            }
        }
        model.bonds.iter().find(|bond| bond.0 == bond_key).expect("the bond was made above").1
    };

    mine_until(&mut gen, &mut tf, &mut blocks, created_at);
    let input = gen.mature_coinbase_for(&key).expect("a coinbase has matured since bonded_start's");
    let create = staking_tx_create_bond_funded(gen.next_upgrade(), BOND, target, BONDED, &key, input);
    let block = gen.next_block_with_txs(&miner, &[create.clone()]);
    load(&mut tf, &mut blocks, block);
    assert_eq!(height(&gen), created_at);

    mine_until(&mut gen, &mut tf, &mut blocks, unbonded_at);
    let unbond = signed_staking_tx(gen.next_upgrade(), BOND, 0, |unique_pubkey, signature| StakingAction::BeginDelegationUnbonding {
        unique_pubkey,
        signature,
        spends: Some(TxId::from(create.hash())),
    });
    let block = gen.next_block_with_txs(&miner, &[unbond.clone()]);
    load(&mut tf, &mut blocks, block);
    assert_eq!(height(&gen), unbonded_at);

    let withdraw = signed_staking_tx(gen.next_upgrade(), BOND, 0, |unique_pubkey, signature| StakingAction::WithdrawDelegationBond {
        amount_zats: withdrawn,
        unique_pubkey,
        signature,
        spends: Some(TxId::from(unbond.hash())),
    });

    mine_until(&mut gen, &mut tf, &mut blocks, first_try - 1);
    let (pos_h, fat_ptr) = (&mut 0, &mut FatPointerToTFC::null());

    if matches!(case, WithdrawalCase::Fork) {
        let enough = finalizing(&mut tf, &blocks, pos_h, fat_ptr, None, required);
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
        let enough = finalizing(&mut tf, &blocks, pos_h, fat_ptr, None, required);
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

    if !upgrade_4 {
        assert!(NetworkUpgrade::FeaturenetUpgrade4.activation_height(&network).is_none_or(|activation| activation.0 > first_try));
        let block = gen.next_block_with_txs(&miner, &[withdraw.clone()]);
        load(&mut tf, &mut blocks, block);
        tf.push_instr_expect_pow_chain_length(first_try as usize + 1, 0);
        return tf.write_to_bytes();
    }

    // Stalled: no block on the chain has cited a TFC.
    tf.push_instr_load_pow(&gen.clone().next_block_with_txs(&miner, &[withdraw.clone()]), SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason(REFUSAL, 0);

    // The tip cites a TFC finalizing the block just below `required`.
    let just_short = finalizing(&mut tf, &blocks, pos_h, fat_ptr, None, required - 1);
    let block = next_citing(&mut gen, &[], &just_short.0.fat_ptr);
    load(&mut tf, &mut blocks, block);
    tf.push_instr_load_pow(&next_citing(&mut gen.clone(), &[withdraw.clone()], &just_short.0.fat_ptr), SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason(REFUSAL, 0);

    let enough = finalizing(&mut tf, &blocks, pos_h, fat_ptr, Some(required - 1), required);
    let block = next_citing(&mut gen, &[], &enough.0.fat_ptr);
    load(&mut tf, &mut blocks, block);
    let block = next_citing(&mut gen, &[withdraw.clone()], &enough.0.fat_ptr);
    load(&mut tf, &mut blocks, block);
    assert_eq!(height(&gen), first_try + 2);
    tf.push_instr_expect_pow_chain_length(first_try as usize + 3, 0);

    tf.write_to_bytes()
}

fn convert_reward(upgrade: NetworkUpgrade, bank: &[u8], bond: &[u8], amount_zats: u64) -> Arc<Transaction> {
    use zcash_primitives::{bft::{sign_finalizer_reward_conversion, BondSalt}, transaction::StakingAction};
    let (key, this_finalizer) = zebrad::crosslink::test_format::test_finalizer_key(bank);
    signed_staking_tx(upgrade, bond, 0, |unique_pubkey, signature| StakingAction::ConvertFinalizerRewardToDelegationBond {
        unique_pubkey,
        signature,
        bond_salt: BondSalt([0; 32]),
        this_finalizer,
        amount_zats,
        finalizer_signature: sign_finalizer_reward_conversion(&key, &unique_pubkey, amount_zats),
    })
}

/// S2. Each branch has its own current bond transaction, target, and lockbox.
/// Two draws can exhaust the parent balance. No draw can spend this block's pay.
#[test]
fn crosslink_staking_actions_follow_their_branch() {
    use zcash_primitives::{bft::FinalizerAddress, transaction::StakingAction};
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;
    use zebrad::crosslink::test_format::test_finalizer_key;

    set_test_name(function_name!());
    let staking = short_staking(&HARNESS_PARAMETERS);
    let params = zcash_primitives::bft::ZcashCrosslinkParameters { staking, ..HARNESS_PARAMETERS };
    let config = node_config_with_activation_heights(ConfiguredActivationHeights {
        featurenet_upgrade_3: Some(5), featurenet_upgrade_4: Some(6), ..Default::default()
    });
    let network = test_network(&params, &config);
    let mut tf = TF::new_with_node_config(&params, &config);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut right = BlockGen::init_at_genesis_plus_1(network.clone(), BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&right.tip, 0);
    let height = |g: &BlockGen| g.tip.coinbase_height().unwrap().0;
    while height(&right) + 1 < staking.period {
        tf.push_instr_load_pow(&right.next_block(&miner), 0);
    }
    let upgrade = right.next_upgrade();
    let finalizer = |seed: &[u8]| FinalizerAddress::create(&test_finalizer_key(seed).0);
    let (a, b, c) = (finalizer(b"A"), finalizer(b"B"), finalizer(b"C"));
    const BOND: &[u8] = b"fork-bond";
    let retarget = |from_finalizer, to_finalizer, prior: &Arc<Transaction>| {
        signed_staking_tx(upgrade, BOND, 0, |unique_pubkey, signature| StakingAction::RetargetDelegationBond {
            unique_pubkey, signature, from_finalizer, to_finalizer, spends: Some(TxId::from(prior.hash())),
        })
    };
    let unbond = |prior: &Arc<Transaction>| {
        signed_staking_tx(upgrade, BOND, 0, |unique_pubkey, signature| StakingAction::BeginDelegationUnbonding {
            unique_pubkey, signature, spends: Some(TxId::from(prior.hash())),
        })
    };
    let input = right.mature_coinbase_for(&key).unwrap();
    let create = staking_tx_create_bond_funded(upgrade, BOND, a, 100_000_000, &key, input);
    tf.push_instr_load_pow_rejected(&right.clone().next_block_with_txs(&miner, &[create.clone(), unbond(&create)]), "staking action delay");
    let first = retarget(a, b, &create);
    tf.push_instr_load_pow(&right.next_block_with_txs(&miner, &[create, first.clone()]), 0);
    let bank = pos_issuance(&network, staking.period) / 10;
    tf.push_instr_expect_finalizer_bank(b.pub_key.0, bank, 0);

    let mut left = right.clone();
    let draw = |name: &[u8], amount| convert_reward(upgrade, b"B", name, amount);
    let one = draw(b"first", 7);
    let two = draw(b"second", bank - 7);
    let reject = |tf: &mut TF, g: &BlockGen, txs: &[Arc<Transaction>], why: &str| {
        tf.push_instr_load_pow_rejected(&g.clone().next_block_with_txs(&miner, txs), why);
    };
    reject(&mut tf, &left, &[one.clone(), draw(b"second", bank - 6)], "cannot cover conversion");
    reject(&mut tf, &left, &[one.clone(), draw(b"first", 8)], "duplicate delegation bond");
    let second = retarget(b, c, &first);
    tf.push_instr_load_pow(&left.next_block_with_txs(&miner, &[second.clone(), one, two]), 0);

    // The move from B spends a stale transaction here. Even a fresh txid
    // cannot authorize it with the wrong source. On the sibling it works.
    let sibling = retarget(b, a, &first);
    reject(&mut tf, &left, &[sibling.clone()], "current txid");
    reject(&mut tf, &left, &[retarget(b, a, &second)], "current target");
    let back = retarget(c, b, &second);
    let again = retarget(b, c, &back);
    tf.push_instr_load_pow(&left.next_block_with_txs(&miner, &[back, again]), 0);
    while height(&left) % staking.period < staking.day_window {
        tf.push_instr_load_pow(&left.next_block(&miner), 0);
    }
    tf.push_instr_load_pow(&left.next_block_with_txs(&miner, &[convert_reward(upgrade, b"C", b"outside-day", 1)]), 0);
    tf.push_instr_load_pow(&right.next_block_with_txs(&miner, &[sibling.clone()]), 0);
    tf.push_instr_expect_pow_tip(&left.tip.hash(), 0);
    tf.push_instr_expect_staking_replay_matches(0);

    // Overtaking removes all three conversions. Retargeting a mature bond
    // does not restart the delay, even immediately before unbonding.
    while height(&right) + 1 < 2 * staking.period {
        tf.push_instr_load_pow(&right.next_block(&miner), 0);
    }
    let moved = retarget(a, c, &sibling);
    tf.push_instr_load_pow(&right.next_block_with_txs(&miner, &[moved.clone(), unbond(&moved)]), 0);
    tf.push_instr_expect_pow_tip(&right.tip.hash(), 0);
    tf.push_instr_expect_bond(test_finalizer_key(b"first").1.0, TF_BOND_ABSENT, TEST_STAKE_IGNORED, 0);
    tf.push_instr_expect_staking_replay_matches(0);
    test_bytes(tf.write_to_bytes());
}

/// The slash window includes the first block's ending state and every
/// retarget away in its interior, including visits lasting less than a block.
#[test]
fn crosslink_staking_burns_precede_actions() {
    use zcash_primitives::bft::FinalizerAddress;
    use zebrad::crosslink::test_format::test_finalizer_key;

    set_test_name(function_name!());
    // Regtest subsidy reaches zero before TOML's first allowed activation
    // (10,368). Supply the rule directly for this short staking calendar.
    let staking = zcash_primitives::bft::StakingParameters { period: 14, day_window: 3, action_delay: 4 };
    let activation = 3 * staking.period;
    let params = zcash_primitives::bft::ZcashCrosslinkParameters { staking, ..HARNESS_PARAMETERS };
    let start = activation - staking.slash_analysis_window();
    let bad = FinalizerAddress::create(&test_finalizer_key(b"terminated").0);
    let safe = FinalizerAddress::create(&test_finalizer_key(b"survives").0);
    let (network, config) = network_with_featurenet_upgrade_at(&params, 5);
    let mut tf = TF::new_with_node_config(&params, &config);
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
    let mut inputs = matured_coinbases(&mut tf, &mut gen, &key, seeds.len() + 1);
    let last = inputs.pop().unwrap();
    until(&mut tf, &mut gen, activation - 2 * staking.period);
    let upgrade = gen.next_upgrade();
    let bonds = seeds.into_iter().zip(inputs).map(|(seed, input)| {
        let target = if seed == b"visit" { safe } else { bad };
        staking_tx_create_bond_funded(upgrade, seed, target, 10_000_000, &key, input)
    }).collect::<Vec<_>>();
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &bonds), 0);

    until(&mut tf, &mut gen, start);
    let leave = |seed| staking_tx_retarget(upgrade, seed, bad, safe);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[leave(b"edge")]), 0);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[
        leave(b"inside"), staking_tx_retarget(upgrade, b"visit", safe, bad), leave(b"visit"),
    ]), 0);
    until(&mut tf, &mut gen, activation - staking.period);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[staking_tx_unbond(upgrade, b"unbond")]), 0);
    until(&mut tf, &mut gen, activation);
    tf.push_instr_expect_finalizer_bank(bad.pub_key.0, 0, SHOULD_FAIL);
    tf.push_instr_load_pow_rejected(&gen.clone().next_block_with_txs(&miner, &[leave(b"active")]), "burned");
    // The old balance burned before the first transaction. A new bond's
    // commission arrives after every transaction in the activation block.
    let new = staking_tx_create_bond_funded(upgrade, b"new", bad, 100_000_000, &key, last);
    let draw = convert_reward(upgrade, b"terminated", b"draw", 1);
    tf.push_instr_load_pow_rejected(
        &gen.clone().next_block_with_txs(&miner, &[new.clone(), draw.clone()]),
        "reward bank 0 cannot cover conversion",
    );
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[new]), 0);
    for seed in seeds {
        let status = if seed == b"edge" { TF_BOND_ACTIVE } else { TF_BOND_BURNED };
        tf.push_instr_expect_bond(test_finalizer_key(seed).1.0, status, TEST_STAKE_IGNORED, 0);
    }
    tf.push_instr_expect_bond(test_finalizer_key(b"new").1.0, TF_BOND_ACTIVE, TEST_STAKE_IGNORED, 0);
    tf.push_instr_expect_finalizer_bank(bad.pub_key.0, 0, SHOULD_FAIL);
    tf.push_instr_expect_staking_replay_matches(0);
    // The very same signed conversion can spend the credit in the next block.
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[draw]), 0);
    tf.push_instr_expect_bond(test_finalizer_key(b"draw").1.0, TF_BOND_ACTIVE, TEST_STAKE_IGNORED, 0);
    tf.push_instr_expect_staking_replay_matches(0);
    *zebrad::crosslink::TEST_INSTR_BYTES.lock().unwrap() = tf.write_to_bytes();
    start_with_slashfork(Some(zebra_chain::parameters::SlashForkConfig {
        pow_activation_height: BlockHeight64(u64::from(activation)),
        bft_certificate_height: BftHeight64(1),
        terminated_finalizers: vec![bad.pub_key],
    }));
}

/// A test can mine to a key it holds and spend the matured coinbase with a fee: first a plain
/// transparent spend, then a bond creation funded the same way. Each passes the mempool's ZIP-317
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

    // A bond funded by the next matured coinbase output.
    while gen.mature_coinbase_for(&key).is_none() {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }
    let target = zcash_primitives::bft::FinalizerAddress::create(
        &zebrad::crosslink::test_format::test_finalizer_key(b"staking-target").0,
    );
    let bond_seed = b"funded-bond";
    let bond = staking_tx_create_bond_funded(
        gen.next_upgrade(),
        bond_seed,
        target,
        100_000_000,
        &key,
        gen.mature_coinbase_for(&key).expect("matured above"),
    );
    tf.push_instr_submit_tx(&bond, 0);
    tf.push_instr_expect_mempool_contains(&bond, 0);

    let block = gen.next_block_with_txs(&miner, &[bond.clone()]);
    tf.push_instr_load_pow(&block, 0);
    tf.push_instr_expect_mempool_absent(&bond, 0);
    // Stakers are paid every block, so the bond's amount moves on from the one bonded; the block
    // being accepted is what shows the value balanced.
    let bond_key = zebrad::crosslink::test_format::test_finalizer_key(bond_seed).1 .0;
    tf.push_instr_expect_bond(bond_key, TF_BOND_ACTIVE, TEST_STAKE_IGNORED, 0);

    test_bytes(tf.write_to_bytes());
}

/// A regtest network for `params` with FeaturenetUpgrade1 at `height`, and the node config that
/// gives the node the same one.
fn network_with_featurenet_upgrade_at(params: &zcash_primitives::bft::ZcashCrosslinkParameters, height: u32) -> (Network, String) {
    let heights = zebra_chain::parameters::testnet::ConfiguredActivationHeights {
        featurenet_upgrade_1: Some(height),
        ..Default::default()
    };
    let node_config = node_config_with_activation_heights(heights);
    let network = test_network(params, &node_config);
    assert_eq!(
        NetworkUpgrade::FeaturenetUpgrade1.activation_height(&network),
        Some(zebra_chain::block::Height(height)),
        "the test network schedules the upgrade where the scenario puts it",
    );
    (network, node_config)
}

/// The staking state one block's PoS issuance acts on, and the two payout rules, written from
/// their descriptions so the scenario below checks the node against something other than itself.
/// Rounding follows the descriptions too: every share rounds down and the remainder goes to the
/// biggest staker.
///
/// Before FeaturenetUpgrade1 (`pay_per_bond`): each active bond earns its stake-weighted share of
/// the issuance, a roster finalizer's bank counting as stake; one tenth of a bond's share, rounded
/// down, goes to its finalizer's bank if that finalizer is in the roster, and the bond keeps the
/// rest; a bank keeps its whole share. From the upgrade on (`pay_split`): one tenth, rounded down,
/// is the finalizer pool and the rest the bond pool; the bond pool is shared by active bonds and
/// roster banks by amount; the finalizer pool by roster finalizers by stake, bonds plus bank.
#[derive(Clone, Debug, PartialEq)]
struct PayoutModel {
    /// (bond key, amount, target finalizer)
    bonds: Vec<([u8; 32], u64, [u8; 32])>,
    banks: std::collections::BTreeMap<[u8; 32], u64>,
    /// The network's roster cap.
    active_roster_max_n: usize,
}

impl PayoutModel {
    /// Finalizers with stake, biggest first, ties to the larger key; the first
    /// `active_roster_max_n` are the roster.
    fn ranked(&self) -> Vec<(u64, [u8; 32])> {
        let mut stakes = std::collections::BTreeMap::<[u8; 32], u64>::new();
        for &(_, amount, target) in &self.bonds {
            *stakes.entry(target).or_insert(0) += amount;
        }
        for (&finalizer, &bank) in &self.banks {
            if bank != 0 {
                *stakes.entry(finalizer).or_insert(0) += bank;
            }
        }
        let mut ranked: Vec<(u64, [u8; 32])> = stakes.into_iter().map(|(finalizer, stake)| (stake, finalizer)).collect();
        ranked.sort_by(|a, b| b.cmp(a));
        ranked
    }

    fn roster(&self) -> Vec<[u8; 32]> {
        self.ranked().into_iter().take(self.active_roster_max_n).map(|(_, finalizer)| finalizer).collect()
    }

    /// The stakers that share a pool: every bond, then every roster bank with something in it.
    /// The biggest takes the remainder; ties go to a bond over a bank, then to the smaller key.
    fn stakers(&self, roster: &[[u8; 32]]) -> (Vec<(bool, [u8; 32], u64)>, usize) {
        let mut stakers: Vec<(bool, [u8; 32], u64)> = self.bonds.iter().map(|&(key, amount, _)| (false, key, amount)).collect();
        for (&finalizer, &bank) in &self.banks {
            if bank != 0 && roster.contains(&finalizer) {
                stakers.push((true, finalizer, bank));
            }
        }
        let biggest = (0..stakers.len())
            .max_by(|&a, &b| {
                let (a_bank, a_key, a_amount) = stakers[a];
                let (b_bank, b_key, b_amount) = stakers[b];
                a_amount.cmp(&b_amount).then(b_bank.cmp(&a_bank)).then(b_key.cmp(&a_key))
            })
            .expect("the scenario has stake");
        (stakers, biggest)
    }

    fn shares(stakers: &[(bool, [u8; 32], u64)], biggest: usize, pool: u64) -> Vec<u64> {
        let total: u64 = stakers.iter().map(|&(_, _, amount)| amount).sum();
        let mut shares: Vec<u64> = stakers.iter().map(|&(_, _, amount)| (amount as u128 * pool as u128 / total as u128) as u64).collect();
        let paid: u64 = shares.iter().sum();
        shares[biggest] += pool - paid;
        shares
    }

    fn pay_per_bond(&mut self, issuance: u64) {
        let roster = self.roster();
        let (stakers, biggest) = self.stakers(&roster);
        let shares = Self::shares(&stakers, biggest, issuance);
        let mut credits = std::collections::BTreeMap::<[u8; 32], u64>::new();
        for (index, &(is_bank, key, _)) in stakers.iter().enumerate() {
            let share = shares[index];
            if is_bank {
                *credits.entry(key).or_insert(0) += share;
                continue;
            }
            let bond = self.bonds.iter_mut().find(|bond| bond.0 == key).expect("a staker that is not a bank is a bond");
            let commission = if roster.contains(&bond.2) { share / 10 } else { 0 };
            bond.1 += share - commission;
            *credits.entry(bond.2).or_insert(0) += commission;
        }
        for (finalizer, credit) in credits {
            *self.banks.entry(finalizer).or_insert(0) += credit;
        }
    }

    fn pay_split(&mut self, issuance: u64) {
        let finalizer_pool = issuance / 10;
        let bond_pool = issuance - finalizer_pool;
        let ranked: Vec<(u64, [u8; 32])> =
            self.ranked().into_iter().take(self.active_roster_max_n).collect();
        let roster: Vec<[u8; 32]> = ranked.iter().map(|&(_, finalizer)| finalizer).collect();

        let (stakers, biggest) = self.stakers(&roster);
        let shares = Self::shares(&stakers, biggest, bond_pool);
        let mut credits = std::collections::BTreeMap::<[u8; 32], u64>::new();
        for (index, &(is_bank, key, _)) in stakers.iter().enumerate() {
            if is_bank {
                *credits.entry(key).or_insert(0) += shares[index];
            } else {
                self.bonds.iter_mut().find(|bond| bond.0 == key).expect("a staker that is not a bank is a bond").1 += shares[index];
            }
        }

        let roster_stake: u64 = ranked.iter().map(|&(stake, _)| stake).sum();
        let mut paid = 0;
        for &(stake, finalizer) in &ranked {
            let share = (stake as u128 * finalizer_pool as u128 / roster_stake as u128) as u64;
            paid += share;
            *credits.entry(finalizer).or_insert(0) += share;
        }
        *credits.entry(ranked[0].1).or_insert(0) += finalizer_pool - paid;

        for (finalizer, credit) in credits {
            *self.banks.entry(finalizer).or_insert(0) += credit;
        }
    }

    fn expect(&self, tf: &mut TF) {
        for &(key, amount, _) in &self.bonds {
            tf.push_instr_expect_bond(key, TF_BOND_ACTIVE, amount, 0);
        }
        for (&finalizer, &bank) in &self.banks {
            tf.push_instr_expect_finalizer_bank(finalizer, bank, 0);
        }
        let bonded: u64 = self.bonds.iter().map(|&(_, amount, _)| amount).sum();
        let banked: u64 = self.banks.values().sum();
        tf.push_instr_expect_pool_totals(bonded, 0, banked, 0);
    }
}

/// The staking issuance of the block at `height`.
fn pos_issuance(network: &Network, height: u32) -> u64 {
    use zebra_chain::parameters::subsidy::{block_subsidy, pos_subsidy};

    let height = zebra_chain::block::Height(height);
    let subsidy = block_subsidy(height, network).expect("a regtest height has a subsidy");
    u64::from(pos_subsidy(height, network, subsidy).expect("the staking share is a valid amount"))
}

/// D5 and CM3 go in opposite key directions. Seven tied bonds share one
/// pool. Only the three largest finalizer keys share the other. Both leave dust.
#[test]
fn crosslink_reward_remainders_follow_opposite_key_orders() {
    set_test_name(function_name!());
    let params = zcash_primitives::bft::ZcashCrosslinkParameters { active_roster_max_n: 3, ..HARNESS_PARAMETERS };
    let (network, config) = network_with_featurenet_upgrade_at(&params, 5);
    let mut tf = TF::new_with_node_config(&params, &config);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network.clone(), BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let inputs = matured_coinbases(&mut tf, &mut gen, &key, 7);
    let mut model = PayoutModel { bonds: Vec::new(), banks: Default::default(), active_roster_max_n: 3 };
    let bonds = inputs.into_iter().enumerate().map(|(i, input)| {
        let signing = zebrad::crosslink::test_format::test_finalizer_key(format!("tie-finalizer-{i}").as_bytes()).0;
        let target = zcash_primitives::bft::FinalizerAddress::create(&signing);
        let tx = staking_tx_create_bond_funded(gen.next_upgrade(), format!("tie-bond-{i}").as_bytes(), target, 10_000_000, &key, input);
        model.bonds.push((tx.staking_action().unwrap().bond_key().0, 10_000_000, target.pub_key.0));
        tx
    }).collect::<Vec<_>>();
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &bonds), 0);
    let issue = pos_issuance(&network, gen.tip.coinbase_height().unwrap().0);
    assert_ne!((issue - issue / 10) % 7, 0);
    assert_ne!((issue / 10) % 3, 0);
    model.pay_split(issue);
    model.expect(&mut tf);
    test_bytes(tf.write_to_bytes());
}

/// FeaturenetUpgrade1 changes how a block's staking issuance is paid out. One more finalizer than
/// the roster has seats has a bond each, so the smallest is outside it. The bonds are made in
/// the block before the upgrade, which pays them under the old rule, and the upgrade block pays
/// under the new one. After each, every bond, every bank and the pool totals are checked.
///
/// The roster finalizer outside the roster is what tells the rules apart: before the upgrade its
/// bond keeps its whole share and the finalizers get less than a tenth; from the upgrade on its bond
/// gets its share of nine tenths and the roster always gets the full tenth. With every finalizer
/// in the roster the two rules pay the same, rounding aside.
#[test]
fn crosslink_payout_changes_rule_at_featurenet_upgrade_1() {
    set_test_name(function_name!());
    const UPGRADE: u32 = 20;
    const FINALIZERS: usize = HARNESS_PARAMETERS.active_roster_max_n + 1;
    let (network, node_config) = network_with_featurenet_upgrade_at(&HARNESS_PARAMETERS, UPGRADE);
    let mut tf = TF::new_with_node_config(&HARNESS_PARAMETERS, &node_config);

    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network.clone(), BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let inputs = matured_coinbases(&mut tf, &mut gen, &key, FINALIZERS);
    let height = |gen: &BlockGen| gen.tip.coinbase_height().expect("generated blocks have a height").0;
    assert!(height(&gen) + 1 < UPGRADE - 1, "the coinbases mature before the bond block");
    while height(&gen) + 1 < UPGRADE - 1 {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }

    // Twelve bonds of 1 ZEC and one of 0.1 ZEC, each to its own finalizer, in the block before the
    // upgrade. Powers of 10, so the bond rule that starts with the upgrade is not in play.
    let mut model = PayoutModel { bonds: Vec::new(), banks: Default::default(), active_roster_max_n: HARNESS_PARAMETERS.active_roster_max_n };
    let mut bonds = Vec::new();
    for (index, input) in inputs.into_iter().enumerate() {
        let finalizer = zcash_primitives::bft::FinalizerAddress::create(
            &zebrad::crosslink::test_format::test_finalizer_key(format!("payout-finalizer-{index}").as_bytes()).0,
        );
        let amount = if index + 1 == FINALIZERS { 10_000_000 } else { 100_000_000 };
        let bond = staking_tx_create_bond_funded(
            gen.next_upgrade(),
            format!("payout-bond-{index}").as_bytes(),
            finalizer,
            amount,
            &key,
            input,
        );
        model.bonds.push((bond.staking_action().expect("a staking transaction").bond_key().0, amount, finalizer.pub_key.0));
        bonds.push(bond);
    }
    assert_eq!(gen.next_upgrade(), NetworkUpgrade::Nu6_3, "the bond block is before the upgrade");
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &bonds), 0);
    model.pay_per_bond(pos_issuance(&network, UPGRADE - 1));
    model.expect(&mut tf);

    // The upgrade block. The two rules must disagree on it, or this scenario shows nothing.
    assert_eq!(gen.next_upgrade(), NetworkUpgrade::FeaturenetUpgrade1, "the next block is the upgrade's");
    let issuance = pos_issuance(&network, UPGRADE);
    let mut old_rule = model.clone();
    old_rule.pay_per_bond(issuance);
    model.pay_split(issuance);
    assert_ne!(old_rule, model, "the two payout rules pay this block the same, so it cannot tell them apart");
    tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    model.expect(&mut tf);
    // And the replay the wallet scanner uses agrees with the node, across the change of rule.
    tf.push_instr_expect_staking_replay_matches(0);

    test_bytes(tf.write_to_bytes());
}

/// From FeaturenetUpgrade1 on, a new bond must be a power of 10 zats. One that is not is accepted
/// in the block before the upgrade and refused in the upgrade block, where a power of 10 is
/// accepted.
#[test]
fn crosslink_new_bonds_must_be_a_power_of_10_from_featurenet_upgrade_1() {
    set_test_name(function_name!());
    const UPGRADE: u32 = 10;
    let (network, node_config) = network_with_featurenet_upgrade_at(&HARNESS_PARAMETERS, UPGRADE);
    let mut tf = TF::new_with_node_config(&HARNESS_PARAMETERS, &node_config);

    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let mut inputs = matured_coinbases(&mut tf, &mut gen, &key, 3).into_iter();
    let height = |gen: &BlockGen| gen.tip.coinbase_height().expect("generated blocks have a height").0;
    assert!(height(&gen) + 1 < UPGRADE - 1, "the coinbases mature before the last block before the upgrade");
    while height(&gen) + 1 < UPGRADE - 1 {
        tf.push_instr_load_pow(&gen.next_block(&miner), 0);
    }
    let target = zcash_primitives::bft::FinalizerAddress::create(
        &zebrad::crosslink::test_format::test_finalizer_key(b"power-of-10-target").0,
    );
    let mut bond = |gen: &BlockGen, seed: &[u8], amount: u64| {
        staking_tx_create_bond_funded(gen.next_upgrade(), seed, target, amount, &key, inputs.next().expect("three inputs matured"))
    };

    assert_eq!(gen.next_upgrade(), NetworkUpgrade::Nu6_3);
    let before = bond(&gen, b"before-the-upgrade", 150_000_000);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[before]), 0);

    assert_eq!(gen.next_upgrade(), NetworkUpgrade::FeaturenetUpgrade1);
    let refused = bond(&gen, b"after-the-upgrade", 150_000_000);
    tf.push_instr_load_pow_rejected(&gen.clone().next_block_with_txs(&miner, &[refused]), "power of 10");
    let accepted = bond(&gen, b"after-the-upgrade-power-of-10", 100_000_000);
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &[accepted]), 0);
    tf.push_instr_expect_staking_replay_matches(0);

    test_bytes(tf.write_to_bytes());
}

/// Crosslink parameters whose bootstrap a scenario can reach: the roster is the stakes at height
/// 10, and BFT starts at height 111, the first more than MAX_BLOCK_REORG_HEIGHT above it.
const BFT_ROUNDS_PARAMETERS: zcash_primitives::bft::ZcashCrosslinkParameters = zcash_primitives::bft::ZcashCrosslinkParameters {
    bootstrap: zcash_primitives::bft::BftBootstrap::FromChain { staking_height: 0, roster_height: 10, activation_height: 111 },
    ..HARNESS_PARAMETERS
};

/// More than tenderlink's 250 ms send tick, so every ADVANCE_TIME by it runs exactly one tick.
const BFT_TICK_MILLIS: u64 = 251;

/// The node's D28 timeouts: milliseconds in round 0, and how many more each round adds.
const D28_TIMEOUTS: tenderlink::d28::Timeouts = tenderlink::d28::runtime::DEFAULT_TIMEOUTS;
const D28_PROPOSE_TIMEOUT_MILLIS: (u64, u64) = (D28_TIMEOUTS.propose, D28_TIMEOUTS.inc_propose);
const D28_PREVOTE_TIMEOUT_MILLIS: (u64, u64) = (D28_TIMEOUTS.prevote, D28_TIMEOUTS.inc_prevote);
const D28_PRECOMMIT_TIMEOUT_MILLIS: (u64, u64) = (D28_TIMEOUTS.precommit, D28_TIMEOUTS.inc_precommit);

/// One of the D28_*_TIMEOUT_MILLIS in `round`.
fn d28_timeout_millis((base, per_round): (u64, u64), round: u32) -> u64 {
    base + per_round * u64::from(round)
}

/// Bonds the node and three synthetic finalizers and loads blocks up to BFT activation, so the
/// node runs BFT from height 1 with those four. The synthetic finalizers, and the node's stake (a
/// small multiple of theirs, at most half the total, so no decision is the node's alone), are
/// picked so that the node proposes round r of height 1 exactly when `node_proposes[r]`. Which
/// member proposes follows from the stakes and keys alone, so it is known before the node runs.
fn bft_rounds_scene(tf: &mut TF, node_proposes: &[bool]) -> BftRoundsScene {
    bft_rounds_scene_loading_to(tf, node_proposes, 111)
}

/// As `bft_rounds_scene`, generating the same blocks up to BFT activation but loading those
/// above the bonds only up to `last_loaded`. The rest are in `pow` for the scenario to load.
fn bft_rounds_scene_loading_to(tf: &mut TF, node_proposes: &[bool], last_loaded: u32) -> BftRoundsScene {
    bft_rounds_scene_with(tf, BFT_ROUNDS_PARAMETERS, node_proposes, last_loaded)
}

/// As `bft_rounds_scene_loading_to`, with the same bootstrap and a configurable roster cap.
/// All four members bond even when fewer than four seats are available.
fn bft_rounds_scene_with(tf: &mut TF, params: zcash_primitives::bft::ZcashCrosslinkParameters, node_proposes: &[bool], last_loaded: u32) -> BftRoundsScene {
    const STAKE: u64 = 100_000_000;
    assert_eq!(params.bootstrap, BFT_ROUNDS_PARAMETERS.bootstrap);
    let network = regtest_network(&params);
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);

    let node = zebrad::crosslink::test_format::test_finalizer_key(TEST_NODE_FINALIZER_SEED.as_bytes());
    // Within the indices the harness connects by itself.
    let n = SYNTHETIC_FINALIZERS_MAX_N;
    let pub_keys: Vec<[u8; 32]> = (0..n).map(|k| synthetic_finalizer_pub_key(k.into())).collect();
    let (node_stake, finalizers) = [1, 2, 3]
        .into_iter()
        .flat_map(|factor| {
            (0..n).flat_map(move |a| (a + 1..n).flat_map(move |b| (b + 1..n).map(move |c| (factor * STAKE, [a, b, c]))))
        })
        .find(|(node_stake, finalizers)| {
            let members: Vec<([u8; 32], u64)> = std::iter::once((node.1 .0, *node_stake))
                .chain(finalizers.iter().map(|&k| (pub_keys[usize::from(k)], STAKE)))
                .collect();
            node_proposes.iter().enumerate().all(|(round, &is_node)| (bft_proposer(&members, params.active_roster_max_n, 1, round as u32) == Some(node.1 .0)) == is_node)
        })
        .expect("some stakes and three synthetic finalizers put the proposer where asked");

    let members = std::iter::once((node.0, node_stake)).chain(finalizers.iter().map(|&k| {
        (zebrad::crosslink::test_format::test_finalizer_key(synthetic_finalizer_seed(k.into()).as_bytes()).0, STAKE)
    }));
    let inputs = matured_coinbases(tf, &mut gen, &key, 4);
    let bonds: Vec<Arc<Transaction>> = inputs
        .into_iter()
        .zip(members)
        .enumerate()
        .map(|(i, (input, (signing_key, stake)))| {
            let finalizer = zcash_primitives::bft::FinalizerAddress::create(&signing_key);
            staking_tx_create_bond_funded(gen.next_upgrade(), format!("bft-rounds-bond-{i}").as_bytes(), finalizer, stake, &key, input)
        })
        .collect();
    let height = |gen: &BlockGen| gen.tip.coinbase_height().expect("generated blocks have a height").0;
    assert!(height(&gen) < 10, "the bonds land by the roster height");
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &bonds), 0);
    let mut pow = Vec::new();
    while height(&gen) < 111 {
        let block = gen.next_block(&miner);
        if height(&gen) <= last_loaded {
            tf.push_instr_load_pow(&block, 0);
        }
        pow.push(block);
    }
    let member_pub_keys: Vec<([u8; 32], u64)> = std::iter::once((node.1 .0, node_stake))
        .chain(finalizers.iter().map(|&k| (pub_keys[usize::from(k)], STAKE)))
        .collect();
    BftRoundsScene { finalizers, node_stake, total_stake: node_stake + 3 * STAKE, member_pub_keys, active_roster_max_n: params.active_roster_max_n, params, pow, gen, miner }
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
    params: zcash_primitives::bft::ZcashCrosslinkParameters,
    /// The blocks loaded after the bonds, which include every height above the roster height.
    pow: Vec<Arc<Block>>,
    /// At the last block loaded, for scenarios that extend the chain.
    gen: BlockGen,
    miner: Address,
}

impl BftRoundsScene {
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

    /// The BFT genesis the node decides at activation: version 2, finalizing the roster height.
    fn genesis(&self) -> TFC {
        let zcash_primitives::bft::BftBootstrap::FromChain { roster_height, .. } = self.params.bootstrap else { unreachable!() };
        bft_proposal(&self.params, 0, FatPointerToTFC::null(), 0, &self.tail_above(roster_height))
    }

    /// The sigma blocks above `snapshot`: the headers of a TFC finalizing it.
    fn tail_above(&self, snapshot: u32) -> Vec<Arc<Block>> {
        let sigma = self.params.bc_confirmation_depth_sigma as u32;
        (snapshot + 1..=snapshot + sigma).map(|h| self.pow_at(h).clone()).collect()
    }

    /// A valid height-1 proposal, on the genesis, finalizing `snapshot`.
    fn height_1_proposal(&self, snapshot: u32) -> TFC {
        let parent = FatPointerToTFC::from_parts(self.genesis().blake3_hash(), BftHeight64(0), 0, &[]);
        bft_proposal(&self.params, 1, parent, 0, &self.tail_above(snapshot))
    }
}

/// VR3–4. Four equally funded finalizers compete for two seats. New bonds on the
/// same branch must not change the installed voters in the middle of height 1.
#[test]
fn crosslink_voting_roster_frozen_while_pow_advances() {
    set_test_name(function_name!());
    let params = zcash_primitives::bft::ZcashCrosslinkParameters {
        active_roster_max_n: 2,
        ..BFT_ROUNDS_PARAMETERS
    };
    let mut tf = TF::new(&params);
    let mut scene = bft_rounds_scene_with(&mut tf, params, &[], 111);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(1, 0, None, 0);

    let miner = TestKey::new(b"crosslink test miner");
    let newcomer = zebrad::crosslink::test_format::test_finalizer_key(b"after-roster-cut").0;
    let bonds: Vec<_> = matured_coinbases(&mut tf, &mut scene.gen, &miner, 4)
        .into_iter().enumerate().map(|(i, input)| staking_tx_create_bond_funded(
            scene.gen.next_upgrade(), format!("late-stake-{i}").as_bytes(),
            zcash_primitives::bft::FinalizerAddress::create(&newcomer), 100_000_000, &miner, input,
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
    tf.push_instr_expect_bft_step(1, 0, Some(TMStep::Precommit), 0);

    for k in finalizers {
        tf.push_instr_bft_recv_vote(k, TF_BFT_FOR_NODE_PROPOSAL | TF_BFT_PRECOMMIT, 1, 0, &[0; 32], 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(2, 0, None, 0);

    test_bytes(tf.write_to_bytes());
}

/// #422: a node syncing from empty, behind a peer that holds decided BFT heights, runs
/// tenderlink from the head of what it fetched, not from height 1.
///
/// The peer answers the node's first BFT_REQ while PoW is still below the activation height. Those
/// decisions wait for the BFT genesis, which the node derives only at activation, and the peer has
/// nothing more to send, so no BFT answer arrives for longer than the catch-up evidence lasts
/// (`BFT_EVIDENCE_WINDOW`). Then PoW reaches activation, the node decides the genesis, and the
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
    const BEFORE_ACTIVATION: u32 = 100;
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
    let answer = bft_sync::bft_decisions_packet(decided.iter().map(|(height, block, fat_ptr)| (*height, block, fat_ptr)));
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

/// BFT_ROUNDS_PARAMETERS with four seats, the circuit's seat count for hash-based certificates.
const ZKP_PARAMETERS: zcash_primitives::bft::ZcashCrosslinkParameters = zcash_primitives::bft::ZcashCrosslinkParameters {
    active_roster_max_n: 4,
    ..BFT_ROUNDS_PARAMETERS
};

/// What the peer in `zkp_sync_scene` serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ZkpSync {
    /// Every certificate with its signatures.
    Signatures,
    /// A proof of every certificate below the tip, then those certificates without signatures.
    Proof,
    /// As `Proof`, with the proof sent only after the node has met the certificates.
    ProofLate,
    /// As `Proof`, with one byte of the proof changed.
    TamperedProof,
    /// As `Proof`, with one of the leaves the proof message lists changed.
    TamperedLeaf,
    /// The certificates below the tip without signatures, and no proof.
    NoProof,
}

/// A fresh node fetching decided heights whose certificates are hash-based (`zebra_state::new_network::zkp`)
/// reaches the same decided chain from certificates with their signatures as from a proof and
/// certificates without them.
#[test]
fn crosslink_zkp_fresh_node_syncs_hash_based_certificates_with_their_signatures() {
    set_test_name(function_name!());
    test_bytes(zkp_sync_scene_bytes(ZkpSync::Signatures));
}

/// As crosslink_zkp_fresh_node_syncs_hash_based_certificates_with_their_signatures, with a proof
/// standing in for every signature below the tip.
#[test]
fn crosslink_zkp_fresh_node_syncs_certificates_without_signatures_under_a_proof() {
    set_test_name(function_name!());
    test_bytes(zkp_sync_scene_bytes(ZkpSync::Proof));
}

/// Certificates without signatures met before their proof wait, undetermined, and are taken once
/// the proof arrives.
#[test]
fn crosslink_zkp_fresh_node_takes_certificates_when_their_proof_comes_later() {
    set_test_name(function_name!());
    test_bytes(zkp_sync_scene_bytes(ZkpSync::ProofLate));
}

/// A changed proof is refused, so the certificates it would have covered are not taken.
#[test]
fn crosslink_zkp_fresh_node_refuses_a_tampered_proof() {
    set_test_name(function_name!());
    test_bytes(zkp_sync_scene_bytes(ZkpSync::TamperedProof));
}

/// A proof message whose leaves are not the ones proven is refused.
#[test]
fn crosslink_zkp_fresh_node_refuses_a_proof_with_a_changed_leaf() {
    set_test_name(function_name!());
    test_bytes(zkp_sync_scene_bytes(ZkpSync::TamperedLeaf));
}

/// Certificates without signatures and without a proof are not taken.
#[test]
fn crosslink_zkp_fresh_node_refuses_certificates_without_signatures_or_proof() {
    set_test_name(function_name!());
    test_bytes(zkp_sync_scene_bytes(ZkpSync::NoProof));
}

/// The voting roster the scene's node holds for every height: its four members by stake and then
/// key, both descending, under the nil namespace.
fn zkp_voting_roster(scene: &BftRoundsScene) -> zebra_state::new_network::bft::VotingRoster {
    let mut members = scene.member_pub_keys.clone();
    members.sort_by_key(|&(key, stake)| std::cmp::Reverse((stake, key)));
    let mut cumulative_stake = 0;
    let roster = members
        .into_iter()
        .map(|(key, stake)| {
            let member = tenderlink::SortedRosterMember { pub_key: zcash_primitives::bft::PubKeyID(key), stake, cumulative_stake };
            cumulative_stake += stake;
            member
        })
        .collect();
    zebra_state::new_network::bft::VotingRoster { roster, vote_namespace: VoteNamespace::NIL, strict_quorum: true }
}

/// `zkp_sync_scene` on a rayon pool of its own. Signing and proving use rayon, and the node refuses
/// to start if rayon's global pool was built before it.
fn zkp_sync_scene_bytes(mode: ZkpSync) -> Vec<u8> {
    rayon::ThreadPoolBuilder::new().build().expect("a rayon pool").install(|| zkp_sync_scene(mode))
}

/// The scene of fresh_node_behind_its_peers_scene's control, with hash-based certificates made by
/// the three synthetic finalizers and served as `mode` says.
fn zkp_sync_scene(mode: ZkpSync) -> Vec<u8> {
    use zebra_state::new_network::{bft_sync, zkp};
    const DECIDED: u64 = 4;
    const BEFORE_ACTIVATION: u32 = 100;
    const PEER: u64 = 7;
    let seats = ZKP_PARAMETERS.active_roster_max_n;
    let mut tf = TF::new(&ZKP_PARAMETERS);
    let scene = bft_rounds_scene_with(&mut tf, ZKP_PARAMETERS, &[false], BEFORE_ACTIVATION);
    assert!(3 * (scene.total_stake - scene.node_stake) > 2 * scene.total_stake, "the synthetic finalizers decide without the node");

    let voting = zkp_voting_roster(&scene);
    let node_pub_key = scene.member_pub_keys[0].0;
    let signers: Vec<usize> = (0..voting.roster.len()).filter(|&j| voting.roster[j].pub_key.0 != node_pub_key).collect();
    let proving = !matches!(mode, ZkpSync::Signatures | ZkpSync::NoProof);
    let stripped_below = if mode == ZkpSync::Signatures { 0 } else { DECIDED };

    let mut prover = zkp::Prover::new(zkp::Tree::Tfc, seats);
    let mut parent = FatPointerToTFC::from_parts(scene.genesis().blake3_hash(), BftHeight64(0), 0, &[]);
    let mut decided: Vec<SceneDecision> = Vec::new();
    for height in 1..=DECIDED {
        let snapshot = 21 + u32::try_from(height - 1).expect("a small height");
        let block = bft_proposal(&scene.params, height as u32, parent.clone(), 0, &scene.tail_above(snapshot));
        let template = FatPointerToTFC::from_parts(block.blake3_hash(), BftHeight64(height), 0, &[]).vote_for_block_without_finalizer_public_key;
        let full = zkp::sign_certificate(template, &voting, &signers, seats);
        if proving && height < DECIDED {
            let started = std::time::Instant::now();
            prover.prove(&zkp::step_witness(&full, &voting, seats).expect("a signed certificate has a witness")).expect("the step proves");
            println!("zkp: proved BFT height {height} in {:?}", started.elapsed());
        }
        let sent = if height < stripped_below { full.stripped() } else { full };
        // Stripping changes no hash: certificates commit to the bitmap and `R` alone.
        assert_eq!(block.blake3_hash(), bft_proposal(&scene.params, height as u32, parent.stripped(), 0, &scene.tail_above(snapshot)).blake3_hash());
        parent = sent.clone();
        decided.push((height, block, sent));
    }

    let proof = proving.then(|| {
        let started = std::time::Instant::now();
        let mut packet = prover.proof_packet().expect("the proof compresses");
        println!("zkp: compressed in {:?}; proof message {} bytes", started.elapsed(), packet.len());
        // Type, tree, leaf count, seats, then the proof's length.
        let proof_len = u32::from_le_bytes(packet[12..16].try_into().unwrap()) as usize;
        match mode {
            ZkpSync::TamperedProof => packet[16 + proof_len / 2] ^= 0x10,
            ZkpSync::TamperedLeaf => {
                let last_leaf = packet.len() - 32;
                packet[last_leaf] ^= 1;
            }
            _ => {}
        }
        packet
    });

    tf.push_instr_advance_time(1, 0);
    if let (Some(proof), false) = (&proof, mode == ZkpSync::ProofLate) {
        tf.push_instr_recv_stp_packet(proof, PEER, 0);
    }
    tf.push_instr_recv_stp_packet(&bft_sync::bft_status_packet(DECIDED + 1), PEER, 0);
    let answer = bft_sync::bft_decisions_packet(decided.iter().map(|(height, block, fat_ptr)| (*height, block, fat_ptr)));
    println!("zkp: {mode:?}: decisions message {} bytes", answer.len());
    tf.push_instr_recv_stp_packet(&answer, PEER, 0);
    tf.push_instr_expect_pos_chain_length(0, 0);
    tf.push_instr_advance_time(1_000, 0);
    for block in scene.pow.iter().filter(|block| block.coinbase_height().is_some_and(|h| h.0 > BEFORE_ACTIVATION)) {
        tf.push_instr_load_pow(block, 0);
    }

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    if mode == ZkpSync::ProofLate {
        // Held, not refused: the proof then lets every height through.
        tf.push_instr_expect_pos_chain_length(1, 0);
        tf.push_instr_recv_stp_packet(proof.as_ref().unwrap(), PEER, 0);
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    }
    if matches!(mode, ZkpSync::Signatures | ZkpSync::Proof | ZkpSync::ProofLate) {
        tf.push_instr_expect_pos_chain_length(DECIDED as usize + 1, 0);
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        tf.push_instr_expect_bft_step(DECIDED + 1, 0, None, 0);
    } else {
        // The genesis alone: the first fetched height has no certificate this node can take.
        tf.push_instr_expect_pos_chain_length(1, 0);
    }

    tf.write_to_bytes()
}

/// What the peer in `zkp_epoch_scene` serves: every certificate with an Epoch aggregate proof in
/// place of its signatures, with at most one defect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EpochSync {
    Aggregate,
    /// Height 1's aggregate with one byte changed.
    ProofByte,
    /// Height 1 carrying a valid aggregate of the same block's certificate at height 2.
    OtherHeight,
    /// Height 1's `r_b` changed.
    RootB,
    /// Height 1's bitmap changed to another minimal quorum.
    Bitmap,
    /// Height 1 proven against a roster with the node's stake changed.
    RosterStake,
    /// Height 1 proven against a roster with the node's BLINCS key changed.
    RosterKey,
    /// Height 1's certificate with both its signatures and an aggregate.
    Both,
    /// Valid aggregates, and a node whose circuit file is missing.
    CircuitAbsent,
}

/// A fresh node fetching decided heights whose certificates carry an Epoch aggregate proof of
/// their BLINCS signatures in place of signatures reaches the same decided chain and tenderlink
/// height as crosslink_zkp_fresh_node_syncs_hash_based_certificates_with_their_signatures.
#[test]
fn crosslink_zkp_fresh_node_syncs_certificates_under_epoch_aggregates() {
    set_test_name(function_name!());
    test_bytes(zkp_epoch_scene_bytes(EpochSync::Aggregate));
}

#[test]
fn crosslink_zkp_epoch_refuses_a_changed_proof_byte() {
    set_test_name(function_name!());
    test_bytes(zkp_epoch_scene_bytes(EpochSync::ProofByte));
}

#[test]
fn crosslink_zkp_epoch_refuses_another_heights_aggregate() {
    set_test_name(function_name!());
    test_bytes(zkp_epoch_scene_bytes(EpochSync::OtherHeight));
}

#[test]
fn crosslink_zkp_epoch_refuses_a_changed_blincs_root() {
    set_test_name(function_name!());
    test_bytes(zkp_epoch_scene_bytes(EpochSync::RootB));
}

#[test]
fn crosslink_zkp_epoch_refuses_a_changed_bitmap() {
    set_test_name(function_name!());
    test_bytes(zkp_epoch_scene_bytes(EpochSync::Bitmap));
}

#[test]
fn crosslink_zkp_epoch_refuses_an_aggregate_over_another_stake() {
    set_test_name(function_name!());
    test_bytes(zkp_epoch_scene_bytes(EpochSync::RosterStake));
}

#[test]
fn crosslink_zkp_epoch_refuses_an_aggregate_over_another_key() {
    set_test_name(function_name!());
    test_bytes(zkp_epoch_scene_bytes(EpochSync::RosterKey));
}

#[test]
fn crosslink_zkp_epoch_refuses_signatures_and_aggregate_together() {
    set_test_name(function_name!());
    test_bytes(zkp_epoch_scene_bytes(EpochSync::Both));
}

#[test]
fn crosslink_zkp_epoch_refuses_aggregates_without_the_circuit_file() {
    set_test_name(function_name!());
    test_bytes(zkp_epoch_scene_bytes(EpochSync::CircuitAbsent));
}

/// The exported Epoch quorum circuit: the path `CROSSLINK_ZKP_EPOCH_CIRCUIT` names, else the one
/// `crosslink_zkp_epoch/export.sh` writes. Panics when there is none.
fn epoch_circuit_path() -> String {
    use zebra_state::new_network::zkp;
    let path = std::env::var(zkp::EPOCH_CIRCUIT_VAR)
        .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../crosslink_zkp_epoch/circuits/quorum.iwk").to_string());
    assert!(
        std::path::Path::new(&path).is_file(),
        "no Epoch circuit at {path}: run crosslink_zkp_epoch/export.sh (crosslink_zkp/EPOCH_PORT.md, Setup) or set {}",
        zkp::EPOCH_CIRCUIT_VAR
    );
    path
}

/// `zkp_epoch_scene` on a rayon pool of its own, with the node's circuit file set as `mode` says.
fn zkp_epoch_scene_bytes(mode: EpochSync) -> Vec<u8> {
    use zebra_state::new_network::zkp;
    let path = epoch_circuit_path();
    let node_path = if mode == EpochSync::CircuitAbsent { format!("{path}.absent") } else { path.clone() };
    std::env::set_var(zkp::EPOCH_CIRCUIT_VAR, node_path);
    // Loading the circuit uses rayon too.
    rayon::ThreadPoolBuilder::new().build().expect("a rayon pool").install(|| {
        let started = std::time::Instant::now();
        let circuit = zkp::epoch::Circuit::quorum(&path).expect("the Epoch circuit loads");
        println!("zkp: loaded the Epoch circuit in {:?}", started.elapsed());
        zkp_epoch_scene(mode, &circuit)
    })
}

/// zkp_sync_scene's scene, every certificate served with an Epoch aggregate in place of its
/// signatures, with the defect `mode` names.
fn zkp_epoch_scene(mode: EpochSync, circuit: &zebra_state::new_network::zkp::epoch::Circuit) -> Vec<u8> {
    use zebra_state::new_network::{bft_sync, zkp};
    const DECIDED: u64 = 4;
    const BEFORE_ACTIVATION: u32 = 100;
    const PEER: u64 = 7;
    let seats = ZKP_PARAMETERS.active_roster_max_n;
    let mut tf = TF::new(&ZKP_PARAMETERS);
    let scene = bft_rounds_scene_with(&mut tf, ZKP_PARAMETERS, &[false], BEFORE_ACTIVATION);

    let voting = zkp_voting_roster(&scene);
    let node_pub_key = scene.member_pub_keys[0].0;
    let node_seat = voting.roster.iter().position(|m| m.pub_key.0 == node_pub_key).expect("the node is a member");
    let signers: Vec<usize> = (0..voting.roster.len()).filter(|&j| j != node_seat).collect();

    let mut parent = FatPointerToTFC::from_parts(scene.genesis().blake3_hash(), BftHeight64(0), 0, &[]);
    let mut decided: Vec<SceneDecision> = Vec::new();
    for height in 1..=DECIDED {
        let snapshot = 21 + u32::try_from(height - 1).expect("a small height");
        let block = bft_proposal(&scene.params, height as u32, parent.clone(), 0, &scene.tail_above(snapshot));
        let template = FatPointerToTFC::from_parts(block.blake3_hash(), BftHeight64(height), 0, &[]).vote_for_block_without_finalizer_public_key;
        let full = zkp::sign_certificate(template, &voting, &signers, seats);
        let mut roster = zkp::epoch_roster(&voting).expect("four seats");
        if height == 1 {
            match mode {
                EpochSync::RosterStake => {
                    // Lowering a non-signer's stake keeps the quorum the prover checks.
                    assert!(roster[node_seat].stake > 1);
                    roster[node_seat].stake -= 1;
                }
                EpochSync::RosterKey => roster[node_seat].pk[47] ^= 1,
                _ => {}
            }
        }
        let started = std::time::Instant::now();
        let mut sent = zkp::aggregate_certificate_under(circuit, &full, &voting, &roster).expect("the aggregate proves");
        let zk = sent.zk.as_ref().unwrap();
        println!(
            "zkp: aggregated BFT height {height} in {:?}: aggregate {} bytes; certificate {} bytes with signatures, {} with the aggregate",
            started.elapsed(),
            zk.aggregate.as_ref().unwrap().len(),
            full.to_bytes().len(),
            sent.to_bytes().len(),
        );
        let zk = sent.zk.as_mut().unwrap();
        match (mode, height) {
            (EpochSync::ProofByte, 1) => {
                let proof = zk.aggregate.as_mut().unwrap();
                let i = proof.len() / 2;
                proof[i] ^= 0x10;
            }
            (EpochSync::OtherHeight, 1) => {
                // A valid aggregate of the same block's certificate at height 2.
                let mut other = template;
                other[32..40].copy_from_slice(&2u64.to_le_bytes());
                let signed = zkp::sign_certificate(other, &voting, &signers, seats);
                let proven = zkp::aggregate_certificate(circuit, &signed, &voting).expect("the aggregate proves");
                zk.aggregate = proven.zk.unwrap().aggregate;
            }
            (EpochSync::RootB, 1) => zk.r_b[0] ^= 1,
            (EpochSync::Bitmap, 1) => {
                let other = (1..1u16 << seats)
                    .find(|&b| b != zk.bitmap && zkp::quorum(b, &voting).is_some())
                    .expect("another minimal quorum in this scene");
                zk.bitmap = other;
            }
            (EpochSync::Both, 1) => zk.entries = full.zk.as_ref().unwrap().entries.clone(),
            _ => {}
        }
        parent = sent.clone();
        decided.push((height, block, sent));
    }

    tf.push_instr_advance_time(1, 0);
    tf.push_instr_recv_stp_packet(&bft_sync::bft_status_packet(DECIDED + 1), PEER, 0);
    let answer = bft_sync::bft_decisions_packet(decided.iter().map(|(height, block, fat_ptr)| (*height, block, fat_ptr)));
    println!("zkp: {mode:?}: decisions message {} bytes", answer.len());
    // A certificate with both signatures and an aggregate does not parse, so the node drops the
    // peer that sent it.
    tf.push_instr_recv_stp_packet(&answer, PEER, if mode == EpochSync::Both { SHOULD_FAIL } else { 0 });
    tf.push_instr_expect_pos_chain_length(0, 0);
    tf.push_instr_advance_time(1_000, 0);
    for block in scene.pow.iter().filter(|block| block.coinbase_height().is_some_and(|h| h.0 > BEFORE_ACTIVATION)) {
        tf.push_instr_load_pow(block, 0);
    }

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    if mode == EpochSync::Aggregate {
        tf.push_instr_expect_pos_chain_length(DECIDED as usize + 1, 0);
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
        tf.push_instr_expect_bft_step(DECIDED + 1, 0, None, 0);
    } else {
        // The genesis alone: height 1's certificate is refused.
        tf.push_instr_expect_pos_chain_length(1, 0);
    }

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
    signers.sort_by_key(|&k| std::cmp::Reverse(synthetic_finalizer_pub_key(k)));
    let seeds: Vec<String> = signers.iter().map(|&k| synthetic_finalizer_seed(k)).collect();
    let seeds: Vec<&[u8]> = seeds.iter().map(|seed| seed.as_bytes()).collect();
    signed_fat_pointer(block, height, 0, &seeds, &VoteNamespace::NIL)
}

fn bft_rounds_decisions(scene: &BftRoundsScene, first_snapshot: u32, n: u64) -> Vec<SceneDecision> {
    let mut parent = FatPointerToTFC::from_parts(scene.genesis().blake3_hash(), BftHeight64(0), 0, &[]);
    let mut decided = Vec::new();
    for height in 1..=n {
        let snapshot = first_snapshot + u32::try_from(height - 1).expect("a small height");
        let block = bft_proposal(&scene.params, height as u32, parent.clone(), 0, &scene.tail_above(snapshot));
        let fat_ptr = scene_certificate(scene, &block, height);
        parent = fat_ptr.clone();
        decided.push((height, block, fat_ptr));
    }
    decided
}

/// Loads `decision` as an import does: checked and stored by the node, while tenderlink runs.
fn push_scene_decision(tf: &mut TF, (_, block, fat_ptr): &SceneDecision, flags: u32) {
    let data = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block: block.clone(), fat_ptr: fat_ptr.clone() });
    tf.push_instr_load_pos(&data, flags);
}

/// #469: a node importing a chain prefix with its finalizer key signs nothing at the heights the
/// file decides. The node would propose 1.0; the file decides height 1 as an import, a little
/// after BFT reaches it. Read the way `import-chain` reads it, the file holds D28 back until the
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
    // D28 does not start below the file's last TFC at all; without the hold it runs and proposes.
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    if !held {
        tf.push_instr_expect_bft_proposer(TF_BFT_THE_NODE, 1, 0, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    if held {
        // Not running, D28 has signed nothing at 1.0 before the file's TFC arrives.
        tf.push_instr_expect_bft_restores(1, Some(true), 0);
    } else {
        // Any proposal of the node's at 1.0: signing it goes through the signing image, as every vote does.
        tf.push_instr_expect_bft_sent(2, 1, 0, None, 0);
    }

    push_scene_decision(&mut tf, &decided[0], 0);
    tf.push_instr_expect_pos_chain_length(2, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    // Above the file's last TFC, D28 starts.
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
    *zebrad::crosslink::TEST_READ_OPTIONS.lock().unwrap() = zebrad::crosslink::test_format::ReadOptions { trusted_before: 0, race: false, importing_prefix: true };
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
    tf.push_instr_expect_bft_step(1, 0, Some(TMStep::Precommit), 0);

    for decision in &decided {
        push_scene_decision(&mut tf, decision, 0);
    }
    tf.push_instr_expect_pos_chain_length(4, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_bft_step(4, 0, None, 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);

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
        let packet = bft_sync::bft_decisions_packet(batch.iter().map(|(height, block, fat_ptr)| (*height, block, fat_ptr)));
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
    assert!(fat_ptr.validate_signatures(&VoteNamespace::NIL));
    let mut bad = fat_ptr.clone();
    bad.signatures[0].vote_signature[0] ^= 1;
    assert!(!bad.validate_signatures(&VoteNamespace::NIL));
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
        decisions.iter().map(|(height, block, fat_ptr)| (*height, block, fat_ptr)),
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
    let mut bad = fat_ptr.clone();
    bad.signatures[0].vote_signature[0] ^= 1;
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
    tf.push_instr_expect_bft_step(1, 0, Some(TMStep::Precommit), 0);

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

/// A finalizer that restarts starts D28 at once when it holds a signing image: whatever it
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
        // D28 writes its image as it starts, a tick after the genesis decision, so whether the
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
/// still holds D28's signing image, which lives in the seed's directory. It prevoted the proposal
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
    for decision in &bft_rounds_decisions(&scene, 20, 3) {
        push_scene_decision(&mut tf, decision, 0);
    }
    tf.push_instr_expect_pos_chain_length(4, 0);

    if lose_snapshot {
        tf.push_instr_restart_losing(true, SNAPSHOT_OF_3);
        tf.push_instr_expect_pos_chain_length(3, 0);
    } else {
        tf.push_instr_restart(true);
        tf.push_instr_expect_pos_chain_length(4, 0);
    }
    tf.push_instr_expect_bft_restores(1, None, 0);
    for block in scene.pow.iter().filter(|block| block.coinbase_height().is_some_and(|height| height.0 >= SNAPSHOT_OF_3)) {
        tf.push_instr_load_pow(block, 0);
    }
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_expect_pos_chain_length(4, 0);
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
        AtDecidedHeight::Unsigned => (other.clone(), FatPointerToTFC::from_parts(other.blake3_hash(), BftHeight64(2), 0, &[])),
        AtDecidedHeight::Same => (decided[1].1.clone(), decided[1].2.clone()),
    };
    if as_import {
        // An import of a decided height is refused whatever it carries.
        push_scene_decision(&mut tf, &(2, block, fat_ptr), SHOULD_FAIL);
    } else {
        let packet = bft_sync::bft_decisions_packet(std::iter::once((2u64, &block, &fat_ptr)));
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
    let genesis = FatPointerToTFC::from_parts(scene.genesis().blake3_hash(), BftHeight64(0), 0, &[]);
    let sigma = BFT_ROUNDS_PARAMETERS.bc_confirmation_depth_sigma;
    let miner = scene.miner.clone();
    let mut made_up_gen = scene.gen.clone();
    // Above the node's tip, loaded only at the end.
    let later: Vec<Arc<Block>> = (0..1 + sigma).map(|_| scene.gen.next_block(&miner)).collect();
    let honest = bft_proposal(&BFT_ROUNDS_PARAMETERS, 1, genesis.clone(), 0, &later[1..]);
    let honest_fat_ptr = scene_certificate(&scene, &honest, 1);
    let decision_packet = |block: &TFC, fat_ptr: &FatPointerToTFC| {
        bft_sync::bft_decisions_packet(std::iter::once((1u64, block, fat_ptr)))
    };

    if bad_peer_answers {
        // On a branch no node has, and signed by nobody.
        let other = Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash([9u8; 20]));
        let made_up: Vec<Arc<Block>> = (0..1 + sigma).map(|_| made_up_gen.next_block(&other)).collect();
        let bogus = bft_proposal(&BFT_ROUNDS_PARAMETERS, 1, genesis, 0, &made_up[1..]);
        let bogus_fat_ptr = FatPointerToTFC::from_parts(bogus.blake3_hash(), BftHeight64(1), 0, &[]);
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
    let genesis = FatPointerToTFC::from_parts(scene.genesis().blake3_hash(), BftHeight64(0), 0, &[]);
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
    let genesis = FatPointerToTFC::from_parts(scene.genesis().blake3_hash(), BftHeight64(0), 0, &[]);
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
    tf.push_instr_expect_bft_step(1, 0, Some(TMStep::Precommit), SHOULD_FAIL);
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
    let decided = signed_fat_pointer(&scene.height_1_proposal(20), 1, 0, &seeds, &VoteNamespace::NIL);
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
        D28_PREVOTE_TIMEOUT_MILLIS
    } else {
        D28_PROPOSE_TIMEOUT_MILLIS
    };
    tf.push_instr_expect_bft_sent(0, 1, 0, None, SHOULD_FAIL);
    for _ in 0..=d28_timeout_millis(timeout, 0).div_ceil(BFT_TICK_MILLIS) {
        tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    }
    tf.push_instr_expect_bft_sent(0, 1, 0, None, 0);
    tf.push_instr_expect_bft_sent(1, 1, 0, None, SHOULD_FAIL);
    if early {
        for _ in 0..=d28_timeout_millis(D28_PREVOTE_TIMEOUT_MILLIS, 0).div_ceil(BFT_TICK_MILLIS) {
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
    for _ in 0..=d28_timeout_millis(D28_PRECOMMIT_TIMEOUT_MILLIS, 0).div_ceil(BFT_TICK_MILLIS) {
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

    // A side chain at heights 112..115 off the scene's tip; its first block is the snapshot.
    let miner2 = zcash_keys::address::Address::Transparent(
        zcash_transparent::address::TransparentAddress::PublicKeyHash([1u8; 20]),
    );
    let mut genb = scene.gen.clone();
    let side: Vec<Arc<Block>> = (0..4).map(|_| genb.next_block(&miner2)).collect();
    for block in &side {
        tf.push_instr_load_pow(block, 0);
    }
    let parent = FatPointerToTFC::from_parts(scene.genesis().blake3_hash(), BftHeight64(0), 0, &[]);
    let value = bft_proposal_value(&bft_proposal(&BFT_ROUNDS_PARAMETERS, 1, parent, 0, &side[1..4]));
    let id = bft_value_id(&value);

    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    tf.push_instr_bft_recv_proposal(proposer, 1, 0, -1, 0, &value, 0);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    // A prevote for it: the node validated it as Pass, and tenderlink has cached that.
    tf.push_instr_expect_bft_sent(0, 1, 0, Some(&id), 0);

    // The main chain runs on until committing its height 112 drops the side chain. One block
    // more publishes the chains as they are after that commit.
    let miner = scene.miner.clone();
    for _ in 112..=212 {
        tf.push_instr_load_pow(&scene.gen.next_block(&miner), 0);
    }
    tf.push_instr_expect_pow_chain_length(213, 0);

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

    // The parked decision put its snapshot on the decided chain, so the node asks for it by hash.
    // It sits below the finalized tip on a chain the node did not commit.
    tf.push_instr_recv_pow(&side[0], 0, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("already finalized", 0);
    tf.push_instr_expect_bft_dropped(true, Some(&side[0].hash()), 0);
    tf.push_instr_expect_node_alive(0);
    tf.push_instr_load_pow(&scene.gen.next_block(&miner), 0);
    tf.push_instr_expect_pow_chain_length(214, 0);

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
    for _ in 0..d28_timeout_millis(D28_PRECOMMIT_TIMEOUT_MILLIS, 0).div_ceil(BFT_TICK_MILLIS) {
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
    assert_eq!(4 * scene.node_stake, scene.total_stake);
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
        for _ in 0..d28_timeout_millis(D28_PREVOTE_TIMEOUT_MILLIS, 1).div_ceil(BFT_TICK_MILLIS) {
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
    for _ in 0..=d28_timeout_millis(D28_PRECOMMIT_TIMEOUT_MILLIS, 1).div_ceil(BFT_TICK_MILLIS) {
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

/// Crosslink parameters for twelve seats, the deployed roster cap: a dozen funded bonds land by
/// the roster height, 20, and BFT starts at 121, the first height more than
/// MAX_BLOCK_REORG_HEIGHT above it.
const TWELVE_SEATS_PARAMETERS: zcash_primitives::bft::ZcashCrosslinkParameters = zcash_primitives::bft::ZcashCrosslinkParameters {
    bootstrap: zcash_primitives::bft::BftBootstrap::FromChain { staking_height: 0, roster_height: 20, activation_height: 121 },
    ..HARNESS_PARAMETERS
};

/// Each seat's stake. Rewards start at the BFT activation height, so every snapshot below it holds
/// exactly this much per seat.
const SEAT_STAKE: u64 = 100_000_000;

/// A regtest network with FeaturenetUpgrade2 at `height`, or at its default height beyond the
/// scenario, and the node config that gives the node the same schedule.
fn network_with_featurenet_upgrade_2_at(params: &zcash_primitives::bft::ZcashCrosslinkParameters, height: Option<u32>) -> (Network, String) {
    let Some(height) = height else {
        return (regtest_network(params), String::new());
    };
    let node_config = node_config_with_activation_heights(zebra_chain::parameters::testnet::ConfiguredActivationHeights {
        featurenet_upgrade_2: Some(height),
        ..Default::default()
    });
    let network = test_network(params, &node_config);
    assert_eq!(
        NetworkUpgrade::FeaturenetUpgrade2.activation_height(&network),
        Some(zebra_chain::block::Height(height)),
        "the test network schedules the upgrade where the scenario puts it",
    );
    (network, node_config)
}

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
/// to BFT activation, so the node runs BFT from height 1 with twelve equal seats: 2f+1 is eight of
/// them, at these stakes, and the strict quorum nine. The synthetic finalizers are picked so that the node proposes
/// at each `(height, round)` in `node_proposes` exactly when its flag says so.
fn twelve_seats_scene(tf: &mut TF, network: Network, node_proposes: &[((u64, u32), bool)]) -> TwelveSeats {
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let active_roster_max_n = network.crosslink_parameters().active_roster_max_n;
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);

    let node = zebrad::crosslink::test_format::test_finalizer_key(TEST_NODE_FINALIZER_SEED.as_bytes());
    let members_with = |finalizers: &[u16]| -> Vec<([u8; 32], u64)> {
        std::iter::once((node.1 .0, SEAT_STAKE))
            .chain(finalizers.iter().map(|&k| (synthetic_finalizer_pub_key(k.into()), SEAT_STAKE)))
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
                .all(|&((height, round), is_node)| (bft_proposer(&members, active_roster_max_n, height, round) == Some(node.1 .0)) == is_node)
                .then_some(picked)
        })
        .expect("some eleven synthetic finalizers put the proposer where asked");
    // Roster order, which is the order a certificate's signatures are in.
    let roster_order: Vec<[u8; 32]> = bft_roster_order(&members_with(&finalizers));
    let mut finalizers = finalizers;
    finalizers.sort_by_key(|&k| roster_order.iter().position(|pub_key| *pub_key == synthetic_finalizer_pub_key(k.into())));

    let signing_keys = std::iter::once(node.0).chain(finalizers.iter().map(|&k| {
        zebrad::crosslink::test_format::test_finalizer_key(synthetic_finalizer_seed(k.into()).as_bytes()).0
    }));
    let inputs = matured_coinbases(tf, &mut gen, &key, 12);
    let bonds: Vec<Arc<Transaction>> = inputs
        .into_iter()
        .zip(signing_keys)
        .enumerate()
        .map(|(i, (input, signing_key))| {
            let finalizer = zcash_primitives::bft::FinalizerAddress::create(&signing_key);
            staking_tx_create_bond_funded(gen.next_upgrade(), format!("twelve-seats-bond-{i}").as_bytes(), finalizer, SEAT_STAKE, &key, input)
        })
        .collect();
    let height = |gen: &BlockGen| gen.tip.coinbase_height().expect("generated blocks have a height").0;
    assert!(height(&gen) < 20, "the bonds land by the roster height");
    tf.push_instr_load_pow(&gen.next_block_with_txs(&miner, &bonds), 0);
    let mut pow = Vec::new();
    while height(&gen) < 121 {
        let block = gen.next_block(&miner);
        tf.push_instr_load_pow(&block, 0);
        pow.push(block);
    }
    let member_pub_keys = members_with(&finalizers);
    TwelveSeats { finalizers, member_pub_keys, active_roster_max_n, pow, gen, miner }
}

/// The members' keys in the order the node's roster puts them.
fn bft_roster_order(members: &[([u8; 32], u64)]) -> Vec<[u8; 32]> {
    let members: Vec<zcash_primitives::transaction::RosterMember> = members
        .iter()
        .map(|&(pub_key, voting_power)| zcash_primitives::transaction::RosterMember { pub_key: zcash_primitives::bft::PubKeyID(pub_key), voting_power, ..Default::default() })
        .collect();
    zebra_state::new_network::bft::tenderlink_roster_from_internal(&members, &Default::default())
        .into_iter()
        .map(|member| member.pub_key.0)
        .collect()
}

impl TwelveSeats {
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

    /// The BFT genesis the node decides at activation: version 2, finalizing the roster height.
    fn genesis(&self) -> TFC {
        bft_proposal(&TWELVE_SEATS_PARAMETERS, 0, FatPointerToTFC::null(), 0, &self.tail_above(20))
    }

    /// A valid height-1 proposal, on the genesis, finalizing `snapshot`.
    fn height_1_proposal(&self, snapshot: u32) -> TFC {
        let parent = FatPointerToTFC::from_parts(self.genesis().blake3_hash(), BftHeight64(0), 0, &[]);
        bft_proposal(&TWELVE_SEATS_PARAMETERS, 1, parent, 0, &self.tail_above(snapshot))
    }

    /// The seeds of the first `n` synthetic finalizers in roster order.
    fn seeds(&self, n: usize) -> Vec<String> {
        self.finalizers[..n].iter().map(|&k| synthetic_finalizer_seed(k.into())).collect()
    }
}

/// The live Tenderlink engine uses a strict quorum on both sides of the upgrade.
/// Historical certificate admission has its own per-height rule.
///
/// The quorum is counted in stake. Twelve seats of `SEAT_STAKE` are `n = 12 * SEAT_STAKE`, so
/// 2f+1 is `8 * SEAT_STAKE - 1` and needs eight seats, one unit short of two thirds; the strict
/// quorum is `8 * SEAT_STAKE + 1`, nine seats. Seven of twelve is 2f+1 only for unit stakes.
fn bft_quorum_across_featurenet_upgrade_2(upgrade: Option<u32>) {
    let (network, node_config) = network_with_featurenet_upgrade_2_at(&TWELVE_SEATS_PARAMETERS, upgrade);
    let mut tf = TF::new_with_node_config(&TWELVE_SEATS_PARAMETERS, &node_config);
    let scene = twelve_seats_scene(&mut tf, network, &[((1, 0), false), ((2, 0), false)]);
    let proposer_1 = u16::try_from(scene.proposer(1, 0)).expect("the node does not propose height 1");
    let proposer_2 = u16::try_from(scene.proposer(2, 0)).expect("the node does not propose height 2");

    // Height 1's roster is the stake at height 20, below the upgrade. Its block finalizes 60.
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

    // Height 2's roster is the stake at 60, above the upgrade when it is scheduled. Its proposal
    // cites height 1 with the nine precommits that decided it.
    let seeds = scene.seeds(9);
    let seeds: Vec<&[u8]> = seeds.iter().map(|seed| seed.as_bytes()).collect();
    let decided_1 = signed_fat_pointer(&block_1, 1, 0, &seeds, &VoteNamespace::NIL);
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

#[test]
fn crosslink_live_bft_quorum_is_strict_across_featurenet_upgrade_2() {
    set_test_name(function_name!());
    // Between the roster height, 20, and height 1's snapshot, 60.
    bft_quorum_across_featurenet_upgrade_2(Some(50));
}

#[test]
fn crosslink_live_bft_quorum_is_strict_without_featurenet_upgrade_2() {
    set_test_name(function_name!());
    bft_quorum_across_featurenet_upgrade_2(None);
}

/// From FeaturenetUpgrade2 a PoW block's fat pointer must be a certificate for the TFC it
/// names, and a BFT proposal's previous-block pointer one for its parent. The node decides BFT
/// height 1 through its own engine on nine of twelve precommits; then one PoW block per malformed
/// certificate for that block is offered at the same height, each refused with the upgrade below
/// the scenario and accepted with it above, beside an honest certificate accepted either
/// way. A height-2 proposal whose previous-block pointer carries forged signatures is refused and
/// accepted the same way.
fn fat_pointer_certificates_across_featurenet_upgrade_2(upgrade: Option<u32>) {
    let (network, node_config) = network_with_featurenet_upgrade_2_at(&TWELVE_SEATS_PARAMETERS, upgrade);
    let mut tf = TF::new_with_node_config(&TWELVE_SEATS_PARAMETERS, &node_config);
    let mut scene = twelve_seats_scene(&mut tf, network, &[((1, 0), false)]);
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

    // Height 1's roster is the stake at height 20, at or above the upgrade when it is scheduled.
    let strict = upgrade.is_some();
    let namespace = zebra_state::new_network::bft::namespace_for_bft_height(&[], BftHeight64(1), strict);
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
    let honest = certificate_over(decided, &seeds[..9], &namespace);

    let outsider = (0..SYNTHETIC_FINALIZERS_MAX_N)
        .find(|k| !scene.finalizers.contains(k))
        .map(|k| synthetic_finalizer_seed(k.into()))
        .expect("more synthetic finalizers than seats");
    let mut with_outsider = honest.clone();
    with_outsider.signatures.push(certificate_over(decided, &[outsider.as_bytes()], &namespace).signatures[0].clone());
    let mut duplicate = honest.clone();
    duplicate.signatures.insert(1, honest.signatures[1].clone());
    let mut out_of_order = honest.clone();
    out_of_order.signatures.reverse();
    let mut other_round = honest.clone();
    other_round.vote_for_block_without_finalizer_public_key[40] = 1;
    let mut bad_signature = honest.clone();
    bad_signature.signatures[4].vote_signature[0] ^= 1;
    let mut forged = honest.clone();
    for signature in &mut forged.signatures {
        signature.vote_signature[0] ^= 1;
    }

    let malformed: [(&str, FatPointerToTFC); 10] = [
        ("no signatures", certificate_over(decided, &[], &namespace)),
        ("a signer outside the roster", with_outsider),
        ("a duplicate signer", duplicate),
        ("signers out of roster order", out_of_order),
        ("eight of twelve, below the strict quorum", certificate_over(decided, &seeds[..8], &namespace)),
        ("the wrong height", certificate_over(template(2, 0x8000_0000), &seeds[..9], &namespace)),
        ("a round other than the one signed", other_round),
        ("the commit bit clear", certificate_over(template(1, 0), &seeds[..9], &namespace)),
        ("a bad signature", bad_signature),
        ("the namespace before the upgrade", certificate_over(decided, &seeds[..9], &VoteNamespace::NIL)),
    ];
    let miner = scene.miner.clone();
    for (_defect, certificate) in &malformed {
        let mut sibling = scene.gen.clone();
        sibling.next_block(&miner);
        tf.push_instr_load_pow(&point_tip_at_bft(&mut sibling, certificate), if strict { SHOULD_FAIL } else { 0 });
    }
    scene.gen.next_block(&miner);
    let honest_block = point_tip_at_bft(&mut scene.gen, &honest);
    tf.push_instr_load_pow(&honest_block, 0);
    tf.push_instr_expect_pow_chain_length(123, 0);
    if strict {
        tf.push_instr_expect_pow_tip(&honest_block.hash(), 0);
    }

    // A height-2 proposal citing height 1 by hash, with forged signatures or with a certificate.
    let height_2 = |previous: FatPointerToTFC| {
        let block = bft_proposal(&TWELVE_SEATS_PARAMETERS, 2, previous, 0, &scene.tail_above(60));
        TFCAndFatPointerToItWrap(TFCAndFatPointerToIt::from_parts(block, BftHeight64(2), 0, &[]))
    };
    tf.push_instr_check_pos(&height_2(forged), if strict { SHOULD_FAIL } else { 0 });
    tf.push_instr_check_pos(&height_2(honest), 0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_fat_pointer_certificates_are_checked_from_featurenet_upgrade_2() {
    set_test_name(function_name!());
    // Below the roster height, so every BFT height and every PoW block here is past it.
    fat_pointer_certificates_across_featurenet_upgrade_2(Some(15));
}

#[test]
fn crosslink_fat_pointer_certificates_are_hash_only_below_featurenet_upgrade_2() {
    set_test_name(function_name!());
    fat_pointer_certificates_across_featurenet_upgrade_2(None);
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
    for _ in 152..=249 {
        tf.push_instr_load_pow(&extend(&mut best, &miner), 0);
    }
    // Now a switch at 149 would require replacing 100 blocks. Try a
    // previously known fork and a branch discovered only at this point.
    tf.push_instr_load_pow(&extend(&mut early, &other), SHOULD_DEFER); // missing parent
    let third = Address::Transparent(zcash_transparent::address::TransparentAddress::PublicKeyHash([3; 20]));
    tf.push_instr_load_pow(&extend(&mut late, &third), SHOULD_FAIL); // already committed this height
    tf.push_instr_expect_rejection_reason("OrphanedBlock", 0);
    tf.push_instr_expect_pow_tip(&best.tip.hash(), 0);
    tf.push_instr_expect_finalized_tip(Some(&pow[snapshot].hash()), 0);
    tf.push_instr_expect_bft_dropped(false, None, 0);
    for _ in 151..=250 {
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
fn crosslink_distinct_citations_for_the_same_tfc_across_reorg_and_restart() {
    set_test_name(function_name!());
    distinct_citations_scene(false);
}

#[test]
fn crosslink_pointer_histories_across_reorg_and_restart() {
    set_test_name(function_name!());
    distinct_citations_scene(true);
}

fn distinct_citations_scene(upgrade: bool) {
    use zebra_chain::block::fat_pointer_history::{History, Layer, Leaf};
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;

    let params = &TWELVE_SEATS_PARAMETERS;
    // Genesis snapshots 20, TFC 1 snapshots 40. TFC 2 is the first that must commit
    // to a predecessor. On PoW the two siblings both skip the unsigned genesis.
    let node_config = node_config_with_activation_heights(ConfiguredActivationHeights {
        featurenet_upgrade_2: Some(15),
        featurenet_upgrade_6: upgrade.then_some(30),
        ..Default::default()
    });
    let network = test_network(params, &node_config);
    let mut tf = TF::new_with_node_config(params, &node_config);
    let mut scene = twelve_seats_scene(&mut tf, network, &[((1, 0), false)]);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    let keys = scene.seeds(10);
    let keys: Vec<_> = keys.iter().map(|k| k.as_bytes()).collect();
    let namespace = |h| zebra_state::new_network::bft::namespace_for_bft_height(&[], BftHeight64(h), true);
    let first = scene.height_1_proposal(40);
    let a = signed_fat_pointer(&first, 1, 0, &keys[..9], &namespace(1));
    let b = signed_fat_pointer(&first, 1, 0, &keys[1..], &namespace(1));
    assert_ne!(a.signatures, b.signatures);
    push_decided_pos(&mut tf, &TFCAndFatPointerToItWrap(TFCAndFatPointerToIt {
        block: first, fat_ptr: a.clone(),
    }), 0);

    let miner = scene.miner.clone();
    scene.gen.next_block(&miner);
    let roster = bft_roster_order(&scene.member_pub_keys);
    let leaf = |pointer| Leaf::from_pointer(pointer, roster.iter().copied().map(PubKeyID)).unwrap();
    let mut pow = History::new(Layer::Pow);
    let mut sibling = pow.clone();
    sibling.extend(Some(leaf(&a))).unwrap();
    pow.extend(Some(leaf(&b))).unwrap();
    assert_ne!(pow.root(), sibling.root());
    let left = point_tip_with_history(&mut scene.gen.clone(), &a, upgrade.then(|| sibling.root()));
    let right = point_tip_with_history(&mut scene.gen, &b, upgrade.then(|| pow.root()));
    assert_eq!(left.header.previous_block_hash, right.header.previous_block_hash);
    assert_ne!(left.hash(), right.hash());
    if upgrade {
        // Keep the hash, swap only the certificate. Both quorums are valid.
        let swapped = Arc::new(Block { fat_pointer_to_tfc: b.clone(), ..left.as_ref().clone() });
        tf.push_instr_load_pow(&swapped, SHOULD_FAIL);
        tf.push_instr_expect_rejection_reason("InvalidChainHistoryBlockTxAuthCommitment", 0);
    }
    tf.push_instr_load_pow(&left, 0);
    tf.push_instr_expect_pow_tip(&left.hash(), 0);
    tf.push_instr_load_pow(&right, 0);

    let mut tail = Vec::new();
    for _ in 0..params.bc_confirmation_depth_sigma {
        scene.gen.next_block(&miner);
        if upgrade && tail.is_empty() {
            // This would be a perfectly valid root on A, but the parent is B.
            let switched = point_tip_with_history(&mut scene.gen.clone(), &a, Some(sibling.root()));
            tf.push_instr_load_pow(&switched, SHOULD_FAIL);
        }
        let child = point_tip_with_history(&mut scene.gen, &b, upgrade.then(|| pow.root()));
        tf.push_instr_load_pow(&child, 0);
        tail.push(child);
    }
    let mut second = bft_proposal(params, 2, a.clone(), 0, &tail);
    if upgrade {
        let mut bft = History::new(Layer::Bft);
        bft.extend(Some(leaf(&a))).unwrap();
        let mut wrong = History::new(Layer::Bft);
        wrong.extend(Some(leaf(&b))).unwrap();
        let legacy = second.clone();
        second.version = 3;
        second.fat_pointer_history_root = bft.root();
        // Correctly signed but wrong era, branch, or layer.
        for block in [
            legacy,
            TFC { fat_pointer_history_root: wrong.root(), ..second.clone() },
            TFC { fat_pointer_history_root: sibling.root(), ..second.clone() },
        ] {
            let fat_ptr = signed_fat_pointer(&block, 2, 0, &keys[..9], &namespace(2));
            push_decided_pos(&mut tf, &TFCAndFatPointerToItWrap(TFCAndFatPointerToIt {
                block, fat_ptr,
            }), SHOULD_FAIL);
            tf.push_instr_expect_pos_chain_length(2, 0);
        }
    }
    let cert = signed_fat_pointer(&second, 2, 0, &keys[..9], &namespace(2));
    push_decided_pos(&mut tf, &TFCAndFatPointerToItWrap(TFCAndFatPointerToIt {
        block: second, fat_ptr: cert.clone(),
    }), 0);
    scene.gen.next_block(&miner);
    pow.extend(Some(leaf(&cert))).unwrap();
    let tip = point_tip_with_history(&mut scene.gen, &cert, upgrade.then(|| pow.root()));
    tf.push_instr_load_pow(&tip, 0);
    tf.push_instr_expect_finalized_tip(Some(&right.hash()), 0);
    tf.push_instr_restart(false);
    tf.push_instr_expect_pow_tip(&tip.hash(), 0);
    tf.push_instr_expect_finalized_tip(Some(&right.hash()), 0);
    tf.push_instr_expect_pos_chain_length(3, 0);
    if upgrade {
        tf.push_instr_mine_from_template_into(1, 0);
        tf.push_instr_expect_pow_tip_slot(1, 0);
    }
    test_bytes(tf.write_to_bytes());
}

/// The proposer must use v3 when its parent snapshots the
/// activation height. BFT records both predecessors. PoW cites 0 then 2.
#[test]
fn crosslink_pointer_histories_genesis_proposal_and_skip() {
    use zebra_chain::block::fat_pointer_history::{History, Layer, Leaf};
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;

    set_test_name(function_name!());
    let params = &TWELVE_SEATS_PARAMETERS;
    let config = node_config_with_activation_heights(ConfiguredActivationHeights {
        featurenet_upgrade_2: Some(15),
        featurenet_upgrade_6: Some(20),
        ..Default::default()
    });
    let mut tf = TF::new_with_node_config(params, &config);
    let mut scene = twelve_seats_scene(&mut tf, test_network(params, &config), &[((1, 0), false)]);
    let roster = bft_roster_order(&scene.member_pub_keys);
    let leaf = |pointer| Leaf::from_pointer(pointer, roster.iter().copied().map(PubKeyID)).unwrap();
    let seeds = scene.seeds(9);
    let keys: Vec<_> = seeds.iter().map(|key| key.as_bytes()).collect();
    let namespace = |h| zebra_state::new_network::bft::namespace_for_bft_height(&[], BftHeight64(h), true);

    let mut first = scene.height_1_proposal(60);
    let genesis = first.previous_block_fat_ptr.clone();
    let mut bft = History::new(Layer::Bft);
    bft.extend(Some(leaf(&genesis))).unwrap();
    first.version = 3;
    first.fat_pointer_history_root = bft.root();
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

    let a = signed_fat_pointer(&first, 1, 0, &keys, &namespace(1));
    bft.extend(Some(leaf(&a))).unwrap();
    let mut second = bft_proposal(params, 2, a.clone(), 0, &scene.tail_above(80));
    second.version = 3;
    second.fat_pointer_history_root = bft.root();
    let b = signed_fat_pointer(&second, 2, 2, &keys, &namespace(2));
    push_decided_pos(&mut tf, &TFCAndFatPointerToItWrap(TFCAndFatPointerToIt {
        block: second, fat_ptr: b.clone(),
    }), 0);
    tf.push_instr_expect_pos_chain_length(3, 0);

    let mut pow = History::new(Layer::Pow);
    pow.extend(Some(leaf(&genesis))).unwrap();
    scene.gen.next_block(&scene.miner);
    tf.push_instr_load_pow(&point_tip_with_history(&mut scene.gen, &genesis, Some(pow.root())), 0);
    scene.gen.next_block(&scene.miner);
    let mut backfilled = pow.clone();
    backfilled.extend(Some(leaf(&a))).unwrap();
    backfilled.extend(Some(leaf(&b))).unwrap();
    let wrong = point_tip_with_history(&mut scene.gen.clone(), &b, Some(backfilled.root()));
    tf.push_instr_load_pow(&wrong, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("InvalidChainHistoryBlockTxAuthCommitment", 0);
    pow.extend(Some(leaf(&b))).unwrap();
    let tip = point_tip_with_history(&mut scene.gen, &b, Some(pow.root()));
    tf.push_instr_load_pow(&tip, 0);
    tf.push_instr_expect_pow_tip(&tip.hash(), 0);
    tf.push_instr_restart(false);
    tf.push_instr_expect_pow_tip(&tip.hash(), 0);
    tf.push_instr_expect_pos_chain_length(3, 0);
    test_bytes(tf.write_to_bytes());
}

/// Activation does not erase the requirement to repeat the parent's signer set.
/// The first active block appends the carried citation, the next one repeats.
#[test]
fn crosslink_pointer_histories_repeat_at_activation() {
    use zebra_chain::block::fat_pointer_history::{History, Layer, Leaf};
    use zebra_chain::parameters::testnet::ConfiguredActivationHeights;

    set_test_name(function_name!());
    let params = &TWELVE_SEATS_PARAMETERS;
    let config = node_config_with_activation_heights(ConfiguredActivationHeights {
        featurenet_upgrade_2: Some(15),
        featurenet_upgrade_5: Some(122),
        featurenet_upgrade_6: Some(123),
        ..Default::default()
    });
    let mut tf = TF::new_with_node_config(params, &config);
    let mut scene = twelve_seats_scene(&mut tf, test_network(params, &config), &[((1, 0), false)]);
    let first = scene.height_1_proposal(40);
    let seeds = scene.seeds(10);
    let keys: Vec<_> = seeds.iter().map(|key| key.as_bytes()).collect();
    let namespace = zebra_state::new_network::bft::namespace_for_bft_height(&[], BftHeight64(1), true);
    let a = signed_fat_pointer(&first, 1, 0, &keys[..9], &namespace);
    let b = signed_fat_pointer(&first, 1, 0, &keys[1..], &namespace);
    tf.push_instr_advance_time(BFT_TICK_MILLIS, 0);
    push_decided_pos(&mut tf, &TFCAndFatPointerToItWrap(TFCAndFatPointerToIt {
        block: first, fat_ptr: a.clone(),
    }), 0);
    let roster = bft_roster_order(&scene.member_pub_keys);
    let root = |pointer| {
        let mut pow = History::new(Layer::Pow);
        pow.extend(Some(Leaf::from_pointer(pointer, roster.iter().copied().map(PubKeyID)).unwrap())).unwrap();
        pow.root()
    };
    scene.gen.next_block(&scene.miner);
    tf.push_instr_load_pow(&point_tip_at_bft(&mut scene.gen, &a), 0);
    scene.gen.next_block(&scene.miner);
    let switched = point_tip_with_history(&mut scene.gen.clone(), &b, Some(root(&b)));
    tf.push_instr_load_pow(&switched, SHOULD_FAIL);
    let missing = point_tip_with_history(&mut scene.gen.clone(), &a, Some(History::new(Layer::Pow).root()));
    tf.push_instr_load_pow(&missing, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("InvalidChainHistoryBlockTxAuthCommitment", 0);
    let active = point_tip_with_history(&mut scene.gen, &a, Some(root(&a)));
    tf.push_instr_load_pow(&active, 0);
    tf.push_instr_expect_pow_tip(&active.hash(), 0);
    tf.push_instr_mine_from_template_into(1, 0);
    tf.push_instr_expect_pow_tip_slot(1, 0);
    test_bytes(tf.write_to_bytes());
}

/// From FeaturenetUpgrade2 the block commitment binds the whole certificate.
/// Nine of twelve seats is a strict quorum, so several signer sets can certify
/// the same TFC. Swapping a pointer leaves the block hash unchanged (#417).
/// Validation must still detect a different certificate under the old commitment.
/// The node decides BFT height 1 through its own engine on nine precommits. The PoW block
/// carries the nine-signer certificate, and two copies keep its header, hence its commitment, but
/// carry a certificate over the same vote from another valid signer set: the nine after the first
/// signer, and all ten. Each copy is a strict quorum in roster order under the right namespace, so
/// it passes the certificate check (`admit_fat_pointer`) and every other rule, and only the
/// commitment check can refuse it: that is what makes these copies isolate the binding. With the
/// upgrade below the scenario the honest block is accepted and each copy refused with the
/// commitment error; with it above, a copy is the honest block by hash.
fn fat_pointer_binding_on_a_roster_across_featurenet_upgrade_2(upgrade: Option<u32>) {
    let (network, node_config) = network_with_featurenet_upgrade_2_at(&TWELVE_SEATS_PARAMETERS, upgrade);
    let mut tf = TF::new_with_node_config(&TWELVE_SEATS_PARAMETERS, &node_config);
    let mut scene = twelve_seats_scene(&mut tf, network, &[((1, 0), false)]);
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

    // Height 1's roster is the stake at height 20, at or above the upgrade when it is scheduled.
    let strict = upgrade.is_some();
    let namespace = zebra_state::new_network::bft::namespace_for_bft_height(&[], BftHeight64(1), strict);
    let seeds = scene.seeds(10);
    let seeds: Vec<&[u8]> = seeds.iter().map(|seed| seed.as_bytes()).collect();
    let honest = signed_fat_pointer(&block_1, 1, 0, &seeds[..9], &namespace);
    let other_signers = [
        signed_fat_pointer(&block_1, 1, 0, &seeds[1..10], &namespace),
        signed_fat_pointer(&block_1, 1, 0, &seeds[..10], &namespace),
    ];

    let miner = scene.miner.clone();
    scene.gen.next_block(&miner);
    let honest_block = point_tip_at_bft(&mut scene.gen, &honest);
    let with_pointer = |pointer: FatPointerToTFC| {
        Arc::new(Block {
            fat_pointer_to_tfc: pointer,
            ..honest_block.as_ref().clone()
        })
    };
    // A copy has the honest block's hash, which leaves out the pointer (#417), so the copies come
    // first: once the node holds the honest block, a copy is a block it already has.
    let copies: Vec<Arc<Block>> = other_signers.iter().map(|certificate| with_pointer(certificate.clone())).collect();
    for (certificate, copy) in other_signers.iter().zip(&copies) {
        assert_eq!(certificate.vote_for_block_without_finalizer_public_key, honest.vote_for_block_without_finalizer_public_key);
        assert_ne!(certificate.signatures, honest.signatures);
        assert_eq!(copy.header.commitment_bytes, honest_block.header.commitment_bytes);
        assert_eq!(copy.hash(), honest_block.hash());
        if strict {
            tf.push_instr_load_pow(copy, SHOULD_FAIL);
            tf.push_instr_expect_rejection_reason("InvalidChainHistoryBlockTxAuthCommitment", 0);
            tf.push_instr_expect_pow_chain_length(122, 0);
        }
    }
    tf.push_instr_load_pow(&honest_block, 0);
    tf.push_instr_expect_pow_chain_length(123, 0);
    tf.push_instr_expect_pow_tip(&honest_block.hash(), 0);
    for copy in &copies {
        tf.push_instr_load_pow(copy, ANY_OUTCOME);
        tf.push_instr_expect_pow_chain_length(123, 0);
        tf.push_instr_expect_pow_tip(&honest_block.hash(), 0);
    }
    tf.push_instr_expect_node_alive(0);

    test_bytes(tf.write_to_bytes());
}

#[test]
fn crosslink_fat_pointer_binding_covers_the_signature_list_from_featurenet_upgrade_2() {
    set_test_name(function_name!());
    // Below the roster height, so every BFT height and every PoW block here is past it.
    fat_pointer_binding_on_a_roster_across_featurenet_upgrade_2(Some(15));
}

#[test]
fn crosslink_fat_pointer_binding_leaves_the_signature_list_free_below_featurenet_upgrade_2() {
    set_test_name(function_name!());
    fat_pointer_binding_on_a_roster_across_featurenet_upgrade_2(None);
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
    let mut fat_ptr = signed_fat_pointer(&block, 1, 0, &seeds, &VoteNamespace::NIL);
    fat_ptr.signatures[0].vote_signature[0] ^= 1;

    let data = TFCAndFatPointerToItWrap(TFCAndFatPointerToIt { block, fat_ptr });
    tf.push_instr_load_pos(&data, SHOULD_FAIL);
    tf.push_instr_expect_rejection_reason("does not verify", 0);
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
    let fat_ptr = signed_fat_pointer(&block, 1, 0, &seeds, &VoteNamespace::NIL);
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
    // Short of the activation height, so the node has not derived genesis itself yet.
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
    let fat_ptr = FatPointerToTFC::from_parts(fake.blake3_hash(), BftHeight64(0), 0, &[]);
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
// their own (BFT_ROUNDS_PARAMETERS, `fat_pointer_binding_on_a_roster_across_featurenet_upgrade_2`).
//
// The signatures are made under the namespace `[0; 32]`, which is the node's for a height with no
// slashfork scheduled at or below it and a snapshot before FeaturenetUpgrade2
// (`namespace_for_bft_height`). The node refuses a decision signed otherwise.

/// The synthetic finalizer a supplied-BFT scene bonds, and its bond.
const SUPPLIED_FINALIZER: u64 = 0;
const SUPPLIED_STAKE: u64 = 100_000_000;

/// How much higher a scene's `pow[0]` is after `bonded_start` than at the block after the PoW
/// genesis, where scenes started before they had a roster: `pow[i]` is at height
/// `i + 1 + BONDED_SHIFT`.
const BONDED_SHIFT: usize = 3;

/// The start of a supplied-BFT scene: loads blocks mined to the test miner until a coinbase
/// matures, a block bonding SUPPLIED_FINALIZER, and one more. Returns the generator at that last
/// block, which the scene treats as its first, so even a BFT genesis whose headers start at it
/// finalizes the bond: its snapshot is the bond block.
fn bonded_start(tf: &mut TF, network: Network) -> BlockGen {
    let key = TestKey::new(b"crosslink test miner");
    let miner = key.address();
    let mut gen = BlockGen::init_at_genesis_plus_1(network, BlockGen::REGTEST_GENESIS_HASH, &miner);
    tf.push_instr_load_pow(&gen.tip, 0);
    let [input] = <[_; 1]>::try_from(matured_coinbases(tf, &mut gen, &key, 1)).expect("one matured coinbase");
    let signing_key = zebrad::crosslink::test_format::test_finalizer_key(synthetic_finalizer_seed(SUPPLIED_FINALIZER).as_bytes()).0;
    let finalizer = zcash_primitives::bft::FinalizerAddress::create(&signing_key);
    let bond = staking_tx_create_bond_funded(gen.next_upgrade(), b"supplied-bond", finalizer, SUPPLIED_STAKE, &key, input);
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
    let unsigned = create_pos_and_ptr_to_finalize_pow_at_round(*cur_bft_height, cur_fat_ptr.clone(), pow_blocks, round, &[]);
    let bft = if *cur_bft_height == 0 {
        unsigned
    } else {
        let seed = synthetic_finalizer_seed(SUPPLIED_FINALIZER);
        let fat_ptr = signed_fat_pointer(&unsigned.0.block, u64::from(*cur_bft_height), round, &[seed.as_bytes()], &VoteNamespace::NIL);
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
