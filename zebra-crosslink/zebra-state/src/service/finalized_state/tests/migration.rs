//! Differential migration oracle and column-family coverage tests for `FinalizedState`.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[cfg(feature = "indexer")]
use std::collections::HashMap;

use semver::{Prerelease, Version};
use tempfile::tempdir;
use zebra_chain::{
    amount::NonNegative,
    block::{Block, Height},
    block_info::BlockInfo,
    history_tree::{HistoryTree, NonEmptyHistoryTree},
    ironwood, orchard,
    parameters::Network,
    primitives::zcash_history::BlockCommitmentTreeRoots,
    sapling,
    serialization::ZcashDeserializeInto,
    sprout,
    subtree::NoteCommitmentSubtree,
    value_balance::ValueBalance,
};

#[cfg(feature = "indexer")]
use zebra_chain::{
    amount::DeferredPoolBalanceChange,
    block,
    transaction::{LockTime, Transaction},
    transparent,
};

#[cfg(feature = "indexer")]
use crate::{
    service::finalized_state::disk_format::transparent::AddressBalanceLocationUpdates,
    CheckpointVerifiedBlock, FinalizedBlock, SemanticallyVerifiedBlock, Treestate,
};

use crate::{
    constants::{state_database_format_version_in_code, STATE_DATABASE_KIND},
    service::finalized_state::{
        disk_db::{DiskDb, DiskWriteBatch, ReadDisk, WriteDisk},
        disk_format::{
            transparent::AddressBalanceLocation, upgrade::DbFormatChange, IntoDisk, OutputLocation,
            RawBytes, TransactionLocation,
        },
        zebra_db::{
            bft::{
                BFT_BLOCK_BY_HEIGHT, BFT_CONFLICTING_CERTIFICATES, BFT_FAT_POINTER_BY_HEIGHT,
                CERTIFICATE_SIGNATURES, CROSSLINK_BFT_DROPPED,
            },
            bond::{
                BOND_BY_KEY, BOND_STATUS_BY_KEY, FINALIZER_ADDRESS_BY_KEY, FINALIZER_HOT_KEY_BY_ID,
                FINALIZER_HOT_KEY_CERTIFICATE_BY_ID_VERSION, FINALIZER_LAST_CONVERSION_BY_KEY,
                STAKING_POOL, STAKING_POOL_BOND_BY_KEY, STAKING_POOL_FIN_BY_KEY,
            },
            chain::{BLOCK_INFO, CHAIN_VALUE_POOLS},
            fin::CROSSLINK_FIN,
            flyclient::FLYCLIENT_NODE_BY_END_HEIGHT,
            transparent::BALANCE_BY_PQ_KEY,
        },
        FinalizedState, ZebraDb, STATE_COLUMN_FAMILIES_IN_CODE,
    },
    tests::setup::pq_lock,
    Config,
};

/// Column families that coinbase-only blocks `0..=2` do not populate naturally.
const EMPTY_AFTER_GENESIS_BLOCKS_CFS: &[&str] = &[
    "history_tree",
    "sprout_nullifiers",
    "sapling_nullifiers",
    "sapling_note_commitment_subtree",
    "orchard_nullifiers",
    "orchard_note_commitment_subtree",
    "ironwood_nullifiers",
    "ironwood_note_commitment_subtree",
    "tx_loc_by_spent_out_loc",
    BALANCE_BY_PQ_KEY,
];

/// Ironwood column families introduced in state format v28.
const IRONWOOD_CFS: [&str; 4] = [
    "ironwood_nullifiers",
    "ironwood_anchors",
    "ironwood_note_commitment_tree",
    "ironwood_note_commitment_subtree",
];

fn wait_for_format_change_exit(db: &mut ZebraDb) {
    assert!(
        db.wait_for_format_change_exit(Duration::from_secs(30)),
        "format change thread should exit within timeout"
    );
    assert!(
        db.finished_format_upgrades(),
        "format upgrades must be marked finished once format change thread exits"
    );
}

fn dump_column_family(db: &ZebraDb, cf_name: &str) -> BTreeMap<RawBytes, RawBytes> {
    let cf = db
        .cf_handle(cf_name)
        .unwrap_or_else(|| panic!("column family `{cf_name}` must exist"));
    db.zs_items_in_range_ordered(&cf, ..)
}

fn dump_all_column_families(db: &ZebraDb) -> BTreeMap<&'static str, BTreeMap<RawBytes, RawBytes>> {
    STATE_COLUMN_FAMILIES_IN_CODE
        .iter()
        .map(|&cf_name| (cf_name, dump_column_family(db, cf_name)))
        .collect()
}

/// A populated v29 cache is adopted without rewriting historical records.
#[test]
#[ignore = "upgrades a state format older than any Crosslink has run"]
fn fdldf_v29_cache_reuse() {
    let _guard = zebra_test::init();

    let cache = tempdir().unwrap();
    let config = Config {
        cache_dir: cache.path().to_owned(),
        ..Config::default()
    };
    let network = Network::Mainnet;
    let mut old = state_at_version(&config, &network, &Version::new(29, 0, 0));
    let mut historical_bytes = Vec::new();

    for height in 0..=1 {
        old.commit_finalized_direct(load_block(&network, height).into(), None, "v29 fixture")
            .unwrap();

        let info = old.db.block_info(Height(height).into()).unwrap();
        let pools = info.value_pools();
        let pool_bytes = [
            pools.transparent_amount(),
            pools.sprout_amount(),
            pools.sapling_amount(),
            pools.orchard_amount(),
            pools.deferred_amount(),
            pools.ironwood_amount(),
            pools.nsm_amount(),
        ]
        .map(|amount| amount.zatoshis().to_le_bytes())
        .concat();

        historical_bytes = [
            &pool_bytes[..48],
            &info.size().to_le_bytes(),
            &pool_bytes[48..],
        ]
        .concat();

        old.db
            .put_cf(
                &old.db.cf_handle(BLOCK_INFO).unwrap(),
                Height(height).as_bytes(),
                &historical_bytes,
            )
            .unwrap();
        old.db
            .put_cf(
                &old.db.cf_handle(CHAIN_VALUE_POOLS).unwrap(),
                [],
                pool_bytes,
            )
            .unwrap();
    }

    let expected_tip = old.db.finalized_tip_hash();
    let expected_info = old.db.block_info(Height(1).into()).unwrap();

    old.db.shutdown(true);
    drop(old);

    let mut state = FinalizedState::new(&config, &network).unwrap();

    wait_for_format_change_exit(&mut state.db);

    assert_eq!(
        state.db.format_version_on_disk().unwrap().unwrap().major,
        30
    );
    assert!(!config.db_path(STATE_DATABASE_KIND, 29, &network).exists());
    assert_eq!(state.db.finalized_tip_hash(), expected_tip);
    assert_eq!(
        state.db.finalized_value_pool(),
        *expected_info.value_pools()
    );
    assert!(state.db.finalized_value_pool().fdldf_amount().is_zero());
    assert_eq!(
        state.db.block_info(Height(1).into()).unwrap(),
        expected_info
    );
    assert_eq!(
        state
            .db
            .get_pinned_cf(
                &state.db.cf_handle(BLOCK_INFO).unwrap(),
                Height(1).as_bytes()
            )
            .unwrap()
            .unwrap()
            .as_ref(),
        historical_bytes
    );

    let next = load_block(&network, 2);
    let next_hash = next.hash();

    state
        .commit_finalized_direct(next.into(), None, "post-upgrade block")
        .unwrap();

    let next_info = state.db.block_info(Height(2).into()).unwrap();
    let pools = next_info.value_pools().to_bytes();
    let info_bytes = [next_info.size().to_le_bytes().as_slice(), &pools].concat();

    assert_eq!(
        state
            .db
            .get_pinned_cf(
                &state.db.cf_handle(BLOCK_INFO).unwrap(),
                Height(2).as_bytes()
            )
            .unwrap()
            .unwrap()
            .as_ref(),
        info_bytes
    );
    assert_eq!(
        state
            .db
            .get_pinned_cf(&state.db.cf_handle(CHAIN_VALUE_POOLS).unwrap(), [])
            .unwrap()
            .unwrap()
            .as_ref(),
        pools
    );

    state.db.shutdown(true);
    drop(state);

    let mut state = FinalizedState::new(&config, &network).unwrap();

    wait_for_format_change_exit(&mut state.db);

    assert_eq!(state.db.finalized_tip_hash(), next_hash);
    assert_eq!(state.db.finalized_value_pool(), *next_info.value_pools());
    assert_eq!(
        state.db.block_info(Height(1).into()).unwrap(),
        expected_info
    );
    assert_eq!(state.db.block_info(Height(2).into()).unwrap(), next_info);

    state.db.shutdown(true);
}

/// Opens the requested format for a historical fixture or an intermediate upgrade.
fn state_at_version(config: &Config, network: &Network, version: &Version) -> FinalizedState {
    let mut db = ZebraDb::new(
        config,
        STATE_DATABASE_KIND,
        version,
        network,
        false,
        STATE_COLUMN_FAMILIES_IN_CODE
            .iter()
            .map(ToString::to_string),
        false,
    )
    .expect("fixture database opens at the requested version");

    wait_for_format_change_exit(&mut db);

    FinalizedState {
        db,
        debug_stop_at_height: None,
    }
}

fn encode_v27_block_info(info: &BlockInfo) -> [u8; 44] {
    let mut bytes = [0; 44];
    bytes[..40].copy_from_slice(&info.value_pools().to_bytes()[..40]);
    bytes[40..44].copy_from_slice(&info.size().to_le_bytes());
    bytes
}

fn encode_v27_value_pools(pools: &ValueBalance<NonNegative>) -> [u8; 40] {
    pools.to_bytes()[..40]
        .try_into()
        .expect("v27 value pools prefix must be 40 bytes")
}

fn load_block(network: &Network, height: u32) -> Arc<Block> {
    network
        .blockchain_map()
        .get(&height)
        .unwrap_or_else(|| panic!("missing test vector block {height} for {network}"))
        .zcash_deserialize_into()
        .expect("test vector block should deserialize")
}

/// Builds a populated closed v27 fixture at `state/v27/<network>` without `ironwood_*` CFs.
fn build_v27_fixture(config: &Config, network: &Network, v27_version: &Version) -> PathBuf {
    let v27_path = config.db_path(STATE_DATABASE_KIND, 27, network);

    let mut v27_state = FinalizedState {
        db: ZebraDb::new(
            config,
            STATE_DATABASE_KIND,
            v27_version,
            network,
            true,
            STATE_COLUMN_FAMILIES_IN_CODE
                .iter()
                .map(ToString::to_string),
            false,
        )
        .expect("opening v27 db should succeed"),
        debug_stop_at_height: None,
    };
    v27_state
        .db
        .update_format_version_on_disk(v27_version)
        .expect("writing v27 version file should succeed");
    v27_state.db.mark_finished_format_upgrades();

    for height in 0..=1 {
        let block = load_block(network, height);
        v27_state
            .commit_finalized_direct(block.into(), None, "v27 migration fixture")
            .expect("committing v27 fixture block should succeed");
    }

    rewrite_v27_records(&v27_state.db);

    v27_state
        .db
        .update_format_version_on_disk(v27_version)
        .expect("writing v27 version file should succeed");
    v27_state.db.shutdown(true);
    drop(v27_state);
    assert!(
        v27_path.exists(),
        "v27 cache directory must exist ({network})"
    );

    remove_ironwood_column_families(&v27_path, network);
    v27_path
}

fn rewrite_v27_records(db: &ZebraDb) {
    let block_info_cf = db.cf_handle(BLOCK_INFO).expect("block_info CF must exist");
    for height in 0..=1 {
        let height = Height(height);
        let info = db
            .block_info(height.into())
            .expect("committed block must have block_info");
        db.put_cf(
            &block_info_cf,
            height.as_bytes(),
            encode_v27_block_info(&info),
        )
        .expect("rewriting v27 block_info should succeed");
    }

    let expected_pools = db.finalized_value_pool();
    let pools_cf = db
        .cf_handle(CHAIN_VALUE_POOLS)
        .expect("tip_chain_value_pool CF must exist");
    db.put_cf(&pools_cf, [], encode_v27_value_pools(&expected_pools))
        .expect("rewriting v27 tip_chain_value_pool should succeed");
}

fn remove_ironwood_column_families(v27_path: &Path, network: &Network) {
    let rocksdb_opts = DiskDb::options();
    let v27_cfs =
        rocksdb::DB::list_cf(&rocksdb_opts, v27_path).expect("listing v27 CFs should succeed");
    let mut raw_v27_db = rocksdb::DB::open_cf(&rocksdb_opts, v27_path, v27_cfs)
        .expect("opening closed v27 RocksDB to drop Ironwood CFs should succeed");
    for cf_name in IRONWOOD_CFS {
        raw_v27_db
            .drop_cf(cf_name)
            .unwrap_or_else(|e| panic!("dropping `{cf_name}` from v27 fixture failed: {e}"));
    }
    drop(raw_v27_db);

    let remaining_v27_cfs = rocksdb::DB::list_cf(&rocksdb_opts, v27_path)
        .expect("listing v27 CFs after dropping Ironwood CFs should succeed");
    assert!(
        IRONWOOD_CFS
            .iter()
            .all(|cf| !remaining_v27_cfs.iter().any(|existing| existing == cf)),
        "closed v27 fixture must have zero ironwood_* CFs ({network}): {remaining_v27_cfs:?}"
    );
}

/// Upgrading a v27 state cache through v28 and v29 to v30 must match a fresh v30 state across all
/// column families (except legacy v27 `block_info` record widths for pre-upgrade heights, which
/// must decode identically), and reopening the upgraded v30 cache must be idempotent.
#[test]
#[ignore = "upgrades a state format older than any Crosslink has run"]
fn v27_cache_upgrades_through_v28_to_match_fresh_v30_state() {
    let _init_guard = zebra_test::init();

    for network in [Network::Mainnet, Network::new_default_testnet()] {
        let fresh_cache = tempfile::tempdir().expect("tempdir creation should succeed");
        let fresh_config = Config {
            cache_dir: fresh_cache.path().to_path_buf(),
            ..Config::default()
        };
        let mut fresh = build_fresh_v30_state(&fresh_config, &network);

        let upgrade_cache = tempfile::tempdir().expect("tempdir creation should succeed");
        let upgrade_config = Config {
            cache_dir: upgrade_cache.path().to_path_buf(),
            delete_old_database: false,
            ..Config::default()
        };
        let v30_version = state_database_format_version_in_code();
        let build = v30_version.build.clone();
        let v27_version = Version {
            major: 27,
            minor: 0,
            patch: 0,
            pre: Prerelease::EMPTY,
            build: build.clone(),
        };
        let v28_version = Version {
            major: 28,
            minor: 0,
            patch: 0,
            pre: Prerelease::EMPTY,
            build,
        };

        let v29_version = Version {
            major: 29,
            ..v30_version.clone()
        };

        let v27_path = build_v27_fixture(&upgrade_config, &network, &v27_version);
        let v28_path = upgrade_v27_to_v28(&upgrade_config, &network, &v27_path, &v28_version);
        let v29_path = upgrade_v28_to_v29(&upgrade_config, &network, &v28_path, &v29_version);
        let upgraded = upgrade_v29_to_v30(&upgrade_config, &network, &v29_path, &v30_version);

        assert_migrated_column_families_match(&upgraded.db, &fresh.db, &network);
        assert_migrated_state_matches(&upgraded.db, &fresh.db, &network);
        assert_v30_reopen_is_idempotent(upgraded, &upgrade_config, &network, v30_version);
        fresh.db.shutdown(true);
    }
}

fn build_fresh_v30_state(config: &Config, network: &Network) -> FinalizedState {
    let mut fresh =
        FinalizedState::new(config, network).expect("opening fresh v30 state should succeed");
    wait_for_format_change_exit(&mut fresh.db);

    for height in 0..=2 {
        let block = load_block(network, height);
        fresh
            .commit_finalized_direct(block.into(), None, "fresh v30 reference")
            .expect("committing reference block should succeed");
    }
    fresh
}

fn upgrade_v27_to_v28(
    config: &Config,
    network: &Network,
    v27_path: &Path,
    v28_version: &Version,
) -> PathBuf {
    let v28_path = config.db_path(STATE_DATABASE_KIND, 28, network);
    let mut v28_db = ZebraDb::new(
        config,
        STATE_DATABASE_KIND,
        v28_version,
        network,
        false,
        STATE_COLUMN_FAMILIES_IN_CODE
            .iter()
            .map(ToString::to_string),
        false,
    )
    .expect("opening v28 db to upgrade from v27 should succeed");
    wait_for_format_change_exit(&mut v28_db);

    assert!(
        !v27_path.exists(),
        "v27 cache directory must be moved to v28 ({network})"
    );
    assert!(
        v28_path.exists(),
        "v28 cache directory must exist after v27 -> v28 upgrade ({network})"
    );
    assert_eq!(
        v28_db
            .format_version_on_disk()
            .expect("reading v28 version file should succeed"),
        Some(v28_version.clone()),
        "full disk version must match v28_version after v27 -> v28 upgrade ({network})"
    );

    let v28_ironwood_root = v28_db.ironwood_tree_for_tip().root();
    assert!(
        v28_db.contains_ironwood_anchor(&v28_ironwood_root),
        "v28 upgrade must backfill genesis Ironwood tree and anchor ({network})"
    );

    v28_db.shutdown(true);
    drop(v28_db);
    v28_path
}

/// Opens the v28 cache at v29 and returns its path after shutdown.
fn upgrade_v28_to_v29(
    config: &Config,
    network: &Network,
    v28_path: &Path,
    v29_version: &Version,
) -> PathBuf {
    let v29_path = config.db_path(STATE_DATABASE_KIND, 29, network);
    let mut v29 = state_at_version(config, network, v29_version);

    assert!(!v28_path.exists());
    assert!(v29_path.exists());
    assert_eq!(
        v29.db.format_version_on_disk().unwrap(),
        Some(v29_version.clone())
    );

    v29.db.shutdown(true);
    v29_path
}

fn upgrade_v29_to_v30(
    config: &Config,
    network: &Network,
    v29_path: &Path,
    v30_version: &Version,
) -> FinalizedState {
    let v30_path = config.db_path(STATE_DATABASE_KIND, 30, network);
    let mut upgraded = FinalizedState::new(config, network)
        .expect("opening v30 state to upgrade from v29 should succeed");
    wait_for_format_change_exit(&mut upgraded.db);

    assert!(
        !v29_path.exists(),
        "v29 cache directory must be moved to v30 ({network})"
    );
    assert!(
        v30_path.exists(),
        "v30 cache directory must exist after v29 -> v30 upgrade ({network})"
    );
    assert_eq!(
        upgraded
            .db
            .format_version_on_disk()
            .expect("reading v30 version file should succeed"),
        Some(v30_version.clone()),
        "full disk version must match v30_version after v29 -> v30 upgrade ({network})"
    );

    let block_2 = load_block(network, 2);
    upgraded
        .commit_finalized_direct(block_2.into(), None, "post-upgrade v30 block")
        .expect("committing block 2 on upgraded v30 state should succeed");
    upgraded
}

fn assert_migrated_column_families_match(upgraded: &ZebraDb, fresh: &ZebraDb, network: &Network) {
    let mut upgraded_cfs = upgraded
        .list_cf()
        .expect("listing upgraded CFs should succeed");
    let mut fresh_cfs = fresh.list_cf().expect("listing fresh CFs should succeed");
    upgraded_cfs.sort();
    fresh_cfs.sort();
    assert_eq!(
        upgraded_cfs, fresh_cfs,
        "upgraded and fresh v30 databases must have identical column family lists ({network})"
    );

    for &cf_name in STATE_COLUMN_FAMILIES_IN_CODE {
        if cf_name == BLOCK_INFO {
            assert_migrated_block_info_matches(upgraded, fresh, network);
        } else {
            let upgraded_cf = dump_column_family(upgraded, cf_name);
            let fresh_cf = dump_column_family(fresh, cf_name);
            assert_eq!(
                upgraded_cf, fresh_cf,
                "column family `{cf_name}` must match byte-for-byte between upgraded and fresh v30 ({network})"
            );
        }
    }
}

fn assert_migrated_block_info_matches(upgraded: &ZebraDb, fresh: &ZebraDb, network: &Network) {
    let upgraded_cf = dump_column_family(upgraded, BLOCK_INFO);
    let fresh_cf = dump_column_family(fresh, BLOCK_INFO);
    let upgraded_keys: Vec<_> = upgraded_cf.keys().cloned().collect();
    let fresh_keys: Vec<_> = fresh_cf.keys().cloned().collect();
    assert_eq!(
        upgraded_keys, fresh_keys,
        "block_info keys must match ({network})"
    );

    for height in 0..=1 {
        let h = Height(height);
        let key = RawBytes::new_raw_bytes(h.as_bytes().to_vec());
        assert_eq!(
            upgraded_cf[&key].raw_bytes().len(),
            44,
            "upgraded pre-v28 block_info at height {height} should remain 44 bytes ({network})"
        );
        assert_eq!(
            fresh_cf[&key].raw_bytes().len(),
            68,
            "fresh v30 block_info at height {height} should be 68 bytes ({network})"
        );
        assert_eq!(
            upgraded.block_info(h.into()),
            fresh.block_info(h.into()),
            "decoded block_info at height {height} must match ({network})"
        );
    }

    let key_2 = RawBytes::new_raw_bytes(Height(2).as_bytes().to_vec());
    assert_eq!(
        upgraded_cf[&key_2], fresh_cf[&key_2],
        "post-upgrade block_info at height 2 must match byte-for-byte ({network})"
    );
}

fn assert_migrated_state_matches(upgraded: &ZebraDb, fresh: &ZebraDb, network: &Network) {
    assert_eq!(
        upgraded.finalized_tip_height(),
        fresh.finalized_tip_height(),
        "finalized tip height must match ({network})"
    );
    assert_eq!(
        upgraded.finalized_tip_hash(),
        fresh.finalized_tip_hash(),
        "finalized tip hash must match ({network})"
    );
    assert_eq!(
        upgraded.finalized_value_pool(),
        fresh.finalized_value_pool(),
        "finalized value pool must match ({network})"
    );
    let upgraded_ironwood_root = upgraded.ironwood_tree_for_tip().root();
    let fresh_ironwood_root = fresh.ironwood_tree_for_tip().root();
    assert_eq!(
        upgraded_ironwood_root, fresh_ironwood_root,
        "Ironwood tip tree root must match ({network})"
    );
    assert!(
        upgraded.contains_ironwood_anchor(&upgraded_ironwood_root),
        "upgraded v30 db must contain the Ironwood tip anchor ({network})"
    );
}

fn assert_v30_reopen_is_idempotent(
    mut upgraded: FinalizedState,
    config: &Config,
    network: &Network,
    v30_version: Version,
) {
    let dump_before_reopen = dump_all_column_families(&upgraded.db);
    upgraded.db.shutdown(true);
    drop(upgraded);

    let mut reopened =
        FinalizedState::new(config, network).expect("reopening upgraded v30 state should succeed");
    wait_for_format_change_exit(&mut reopened.db);
    assert_eq!(
        reopened
            .db
            .format_version_on_disk()
            .expect("reading reopened v30 version file should succeed"),
        Some(v30_version),
        "full disk version must remain v30_version after reopen ({network})"
    );
    assert_eq!(
        dump_all_column_families(&reopened.db),
        dump_before_reopen,
        "reopening upgraded v30 state must be idempotent across all CFs ({network})"
    );

    reopened.db.shutdown(true);
}

/// Opening a populated v27 cache without `ironwood_*` CFs and running
/// [`DbFormatChange::format_validity_checks_detailed`] at v27 must skip v28+ validators and
/// succeed.
#[test]
#[ignore = "tests Zcash's public Testnet, and the default Testnet here is Crosslink's"]
fn v27_detailed_validation_skips_newer_upgrades() {
    let _init_guard = zebra_test::init();

    for network in [Network::Mainnet, Network::new_default_testnet()] {
        let cache = tempfile::tempdir().expect("tempdir creation should succeed");
        let config = Config {
            cache_dir: cache.path().to_path_buf(),
            delete_old_database: false,
            ..Config::default()
        };
        let build = state_database_format_version_in_code().build;
        let v27_version = Version {
            major: 27,
            minor: 0,
            patch: 0,
            pre: Prerelease::EMPTY,
            build,
        };

        let _v27_path = build_v27_fixture(&config, &network, &v27_version);

        // Open at v27 without debug_skip_format_upgrades so `CheckOpenCurrent` runs detailed
        // validation against the v27 database (which still has no ironwood_* CFs).
        let mut v27_db = ZebraDb::new(
            &config,
            STATE_DATABASE_KIND,
            &v27_version,
            &network,
            false,
            STATE_COLUMN_FAMILIES_IN_CODE
                .iter()
                .filter(|&&cf| !IRONWOOD_CFS.contains(&cf))
                .map(ToString::to_string),
            false,
        )
        .expect("opening populated v27 db for detailed validation should succeed");

        wait_for_format_change_exit(&mut v27_db);

        let (_cancel_tx, cancel_rx) = crossbeam_channel::bounded(1);
        let detailed_result = DbFormatChange::format_validity_checks_detailed(&v27_db, &cancel_rx)
            .expect("detailed validation should not be cancelled");
        assert_eq!(
            detailed_result,
            Ok(()),
            "detailed validation at v27 must ignore v28+ upgrade validators ({network})"
        );
        assert_eq!(
            v27_db
                .format_version_on_disk()
                .expect("reading v27 disk version should succeed"),
            Some(v27_version),
            "v27 disk version must remain unchanged ({network})"
        );

        v27_db.shutdown(true);
    }
}

/// Every column family in `STATE_COLUMN_FAMILIES_IN_CODE` must be unique, exclude `"default"`,
/// match RocksDB's registered CFs, and be either populated by genesis blocks `0..=2` or
/// explicitly exercised via typed production writers and readers in this coverage meta-test.
#[test]
#[ignore = "Crosslink registers column families it does not exercise; crosslink_column_families_are_registered_and_exercised covers them"]
fn state_column_families_are_unique_registered_and_exercised() {
    let _init_guard = zebra_test::init();
    let network = Network::Mainnet;

    let registered_in_code = assert_unique_column_families();
    let mut covered_cfs =
        column_families_populated_by_genesis_blocks(&network, &registered_in_code);

    let mut exercise_state = open_column_family_exercise_state(&network);
    let block_0 = load_block(&network, 0);
    let block_1 = load_block(&network, 1);
    exercise_state
        .commit_finalized_direct(block_0.clone().into(), None, "exercise fixture block 0")
        .expect("committing block 0 to exercise db should succeed");
    exercise_state
        .commit_finalized_direct(block_1.clone().into(), None, "exercise fixture block 1")
        .expect("committing block 1 to exercise db should succeed");

    let db = &exercise_state.db;
    exercise_history_tree(db, &network);
    exercise_nullifier_columns(db);
    exercise_note_commitment_subtree_columns(db);
    exercise_pq_key_balance_column(db);
    #[cfg(feature = "indexer")]
    exercise_spent_output_column(db, &network, &block_0, &block_1);
    #[cfg(not(feature = "indexer"))]
    exercise_spent_output_column(db);

    for &cf_name in EMPTY_AFTER_GENESIS_BLOCKS_CFS {
        assert!(
            !dump_column_family(db, cf_name).is_empty(),
            "CF `{cf_name}` must be non-empty after typed production write"
        );
        covered_cfs.insert(cf_name);
    }

    assert_eq!(
        covered_cfs, registered_in_code,
        "every CF in STATE_COLUMN_FAMILIES_IN_CODE must be populated by blocks 0..=2 or explicitly exercised"
    );

    exercise_state.db.shutdown(true);
}

/// Crosslink's column families, which `EMPTY_AFTER_GENESIS_BLOCKS_CFS` does not list: empty
/// after the genesis blocks, and written here through their production writers.
const CROSSLINK_EMPTY_AFTER_GENESIS_BLOCKS_CFS: &[&str] = &[
    BOND_BY_KEY,
    BOND_STATUS_BY_KEY,
    STAKING_POOL,
    STAKING_POOL_BOND_BY_KEY,
    STAKING_POOL_FIN_BY_KEY,
    FINALIZER_ADDRESS_BY_KEY,
    FINALIZER_HOT_KEY_BY_ID,
    FINALIZER_HOT_KEY_CERTIFICATE_BY_ID_VERSION,
    BFT_BLOCK_BY_HEIGHT,
    BFT_FAT_POINTER_BY_HEIGHT,
    CERTIFICATE_SIGNATURES,
    BFT_CONFLICTING_CERTIFICATES,
    CROSSLINK_BFT_DROPPED,
    CROSSLINK_FIN,
    FLYCLIENT_NODE_BY_END_HEIGHT,
    FINALIZER_LAST_CONVERSION_BY_KEY,
];

/// As `state_column_families_are_unique_registered_and_exercised`, with Crosslink's column
/// families too: every family in `STATE_COLUMN_FAMILIES_IN_CODE` is registered once, and is
/// either populated by the genesis blocks or written and read back through its production writer,
/// Crosslink's 14 among them.
#[test]
fn crosslink_column_families_are_registered_and_exercised() {
    let _init_guard = zebra_test::init();
    let network = Network::Mainnet;

    let registered_in_code = assert_unique_column_families();
    let mut covered_cfs =
        column_families_populated_by_genesis_blocks(&network, &registered_in_code);

    let mut exercise_state = open_column_family_exercise_state(&network);
    let block_0 = load_block(&network, 0);
    let block_1 = load_block(&network, 1);
    exercise_state
        .commit_finalized_direct(block_0.clone().into(), None, "exercise fixture block 0")
        .expect("committing block 0 to exercise db should succeed");
    exercise_state
        .commit_finalized_direct(block_1.clone().into(), None, "exercise fixture block 1")
        .expect("committing block 1 to exercise db should succeed");

    let db = &exercise_state.db;
    exercise_history_tree(db, &network);
    exercise_nullifier_columns(db);
    exercise_note_commitment_subtree_columns(db);
    exercise_pq_key_balance_column(db);
    exercise_bond_columns(db, &network, &block_1);
    exercise_bft_columns(db);
    exercise_fin_columns(db, &block_1);
    exercise_flyclient_column(db, &network);
    #[cfg(feature = "indexer")]
    exercise_spent_output_column(db, &network, &block_0, &block_1);
    #[cfg(not(feature = "indexer"))]
    exercise_spent_output_column(db);

    for &cf_name in EMPTY_AFTER_GENESIS_BLOCKS_CFS.iter().chain(CROSSLINK_EMPTY_AFTER_GENESIS_BLOCKS_CFS) {
        assert!(
            !dump_column_family(db, cf_name).is_empty(),
            "CF `{cf_name}` must be non-empty after typed production write"
        );
        covered_cfs.insert(cf_name);
    }

    assert_eq!(
        covered_cfs, registered_in_code,
        "every CF in STATE_COLUMN_FAMILIES_IN_CODE must be populated by blocks 0..=2 or explicitly exercised"
    );

    exercise_state.db.shutdown(true);
}

/// One block with a bond `Create` and a hot key publication, committed with a finalizer's
/// commission, through the writer a finalized block's staking actions go through.
fn exercise_bond_columns(db: &ZebraDb, network: &Network, block_1: &Block) {
    use crate::service::staking_pool::{apply_staking_action, new_staking_pool, FinalizedStaking};

    // The staking a chain computes for a block: its actions on the pool, and the rows they leave.
    let mut pool = new_staking_pool(network);
    let mut staking_of = |block: &Block, bank: Option<(PubKeyID, u64)>| {
        if pool.blocks_journaled() > 0 {
            pool.forget_oldest_block();
        }
        pool.begin_block(usize::MAX);
        for action in block.transactions.iter().filter_map(|transaction| transaction.staking_action()) {
            apply_staking_action(&mut pool, &network.genesis_hash().0, &action);
        }
        if let Some((finalizer, bank)) = bank {
            pool.seed_bank(finalizer, bank);
        }
        Some(FinalizedStaking {
            rows: pool.oldest_block_rows(),
            value_pools: Default::default(),
            aggregated_stakes: crate::service::finalized_state::disk_format::AggregatedStakes(Vec::new(), Vec::new()),
            bond_burns: Vec::new(),
        })
    };
    use zcash_primitives::{
        bft::{
            hot_key::{HotKeyCertificate, NODE_HOT_KEY_SCHEME},
            identity::grind_intent_secret,
            scheme::{ColdPublicKey, ColdSignature, SecretKey, BLINCS_PUBLIC_KEY_BYTES, BLINCS_SIGNATURE_BYTES},
            BondKey, BondSalt, FinalizerAddress, PubKeyID,
        },
        transaction::StakingAction,
    };
    use zebra_chain::{
        amount::DeferredPoolBalanceChange,
        parameters::NetworkUpgrade,
        transaction::{LockTime, Transaction},
    };

    let chain_id = network.genesis_hash().0;
    let (_, intent_secret) = grind_intent_secret(&[1; 32], &chain_id, &[1; 32]);
    let target_finalizer = FinalizerAddress { cold_key_hash: [1; 32], intent_secret };
    let finalizer = target_finalizer
        .checked_identity(&chain_id)
        .expect("a ground intent secret passes the stamp");
    let bond_key = BondKey::from_blincs([2; BondKey::BLINCS_KEY_BYTES]);
    let create = StakingAction::Create {
        amount_zats: 1000,
        unique_pubkey: bond_key,
        bond_salt: BondSalt([3; 32]), tag: zcash_primitives::bft::BondTag([0; 32]),
        target_finalizer,
        signature: None,
    };
    // The store reads no signature, so the cold key and its signature are stand-ins.
    let certificate = HotKeyCertificate {
        chain_id,
        key_version: 1,
        hot_key: SecretKey::derive(NODE_HOT_KEY_SCHEME, &[4; 32], 0)
            .expect("a 32-byte seed derives a hot key")
            .public_key(),
        cold_key: ColdPublicKey::Blincs([5; BLINCS_PUBLIC_KEY_BYTES]),
        intent_commitment: [6; 32],
        cold_signature: ColdSignature::Blincs(Box::new([7; BLINCS_SIGNATURE_BYTES])),
    };
    let identity = PubKeyID(certificate.identity());

    let mut block = block_1.clone();
    for action in [create, StakingAction::PublishHotKey(Arc::new(certificate.clone()))] {
        block.transactions.push(Arc::new(Transaction::test_v7_with_staking(
            NetworkUpgrade::Crosslink,
            Vec::new(),
            Vec::new(),
            LockTime::unlocked(),
            Height(0),
            Some(action),
        )));
    }
    let mut finalized = crate::FinalizedBlock::from_checkpoint_verified(
        crate::CheckpointVerifiedBlock::from(Arc::new(block.clone())),
        crate::Treestate::default(),
        DeferredPoolBalanceChange::zero(),
    );
    finalized.staking = staking_of(&block, Some((finalizer, 7)));

    let mut batch = DiskWriteBatch::new();
    batch
        .prepare_bonds_batch(db, &finalized, &Height(1))
        .expect("a new bond and a first hot key are valid bond operations");
    db.write_batch(batch)
        .expect("writing bond batch should succeed");

    let bond = db.bond(&bond_key).expect("bond_by_key must hold the created bond");
    assert_eq!(bond.target_finalizer, finalizer, "bond_by_key must keep the bond's finalizer");
    assert!(db.is_bond_active(&bond_key), "bond_status_by_key must hold the new bond as active");
    assert_eq!(db.finalizer_reward(&finalizer), 7, "staking_pool_fin_by_key must hold the commission");
    assert_eq!(
        db.finalizer_address(&finalizer),
        Some(target_finalizer),
        "finalizer_address_by_key must hold the created bond's target address"
    );
    assert_eq!(
        db.finalizer_hot_key(&identity),
        Some(certificate.published()),
        "finalizer_hot_key_by_id must hold the published hot key"
    );
    assert_eq!(
        db.finalizer_hot_key_certificate(identity, 1),
        Some(certificate),
        "finalizer_hot_key_certificate_by_id_version must hold the published certificate"
    );

    // A later block converts part of the commission, which a block's own commission cannot
    // cover: it is credited after the block's actions.
    let mut block = block_1.clone();
    block.transactions.push(Arc::new(Transaction::test_v7_with_staking(
        NetworkUpgrade::Crosslink,
        Vec::new(),
        Vec::new(),
        LockTime::unlocked(),
        Height(0),
        Some(StakingAction::ConvertFinalizerReward {
            unique_pubkey: BondKey::from_blincs([8; BondKey::BLINCS_KEY_BYTES]),
            signature: None,
            bond_salt: BondSalt([9; 32]), tag: zcash_primitives::bft::BondTag([0; 32]),
            this_finalizer: finalizer,
            amount_zats: 5,
            last_conversion: zcash_primitives::transaction::TxId::NULL,
            finalizer_signature: zcash_primitives::bft::scheme::TaggedSignature::ed25519([0; 64]),
        }),
    )));
    let converting = Arc::new(block);
    let conversion_txid = converting.transactions.last().expect("the conversion was pushed").hash();
    let mut finalized = crate::FinalizedBlock::from_checkpoint_verified(
        crate::CheckpointVerifiedBlock::from(converting.clone()),
        crate::Treestate::default(),
        DeferredPoolBalanceChange::zero(),
    );
    finalized.staking = staking_of(&converting, None);
    let mut batch = DiskWriteBatch::new();
    batch
        .prepare_bonds_batch(db, &finalized, &Height(2))
        .expect("a conversion the bank covers is a valid bond operation");
    db.write_batch(batch)
        .expect("writing conversion batch should succeed");
    assert_eq!(db.finalizer_reward(&finalizer), 2, "staking_pool_fin_by_key must hold what the conversion left");
    assert_eq!(
        zcash_primitives::transaction::TxId::from_bytes(conversion_txid.0),
        db.finalizer_last_conversion(&finalizer),
        "finalizer_last_conversion_by_key must hold the conversion's transaction"
    );
}

/// Two decided heights, one with its certificate's signatures and one without, and a
/// conflicting certificate.
fn exercise_bft_columns(db: &ZebraDb) {
    use zcash_primitives::{
        bft::{
            scheme::TaggedSignature, BftHeight, BftHeight64, BlockHeight64, Certificate,
            FatPointerToTFC, TFCHash, TFC,
        },
        block::{BlockHash, BlockHeaderData},
    };

    let header = BlockHeaderData {
        version: 4,
        prev_block: BlockHash([1; 32]),
        merkle_root: [2; 32],
        final_sapling_root: [3; 32],
        time: 4,
        bits: 5,
        nonce: [6; 32],
        solution: vec![7; 1344],
    };
    let block_at = |height: u32, previous_block_fat_ptr: FatPointerToTFC| TFC {
        version: 0,
        height: BftHeight(height),
        previous_block_fat_ptr,
        fat_pointer_history_root: [0; 32],
        headers: vec![header.clone(); 3],
        slashforks: Vec::new(),
        do_not_include_until_bc_height: BlockHeight64(0),
    };
    let signed = Certificate::from_signers([(0, TaggedSignature::ed25519([8; 64]))])
        .expect("one signer forms a certificate");

    let genesis_pointer =
        FatPointerToTFC::from_parts(TFCHash([7; 32]), BftHeight64(0), 0, Certificate::EMPTY);
    let with_signatures = block_at(1, genesis_pointer);
    let with_signatures_pointer =
        FatPointerToTFC::from_parts(with_signatures.blake3_hash(), BftHeight64(1), 0, signed.clone());
    db.write_bft_decision(BftHeight(1), &with_signatures, &with_signatures_pointer)
        .expect("writing a decision with signatures should succeed");

    let mut parent_without_signatures = with_signatures_pointer.clone();
    parent_without_signatures.certificate = signed.without_signatures();
    let without_signatures = block_at(2, parent_without_signatures);
    let without_signatures_pointer = FatPointerToTFC::from_parts(
        without_signatures.blake3_hash(),
        BftHeight64(2),
        0,
        signed.without_signatures(),
    );
    db.write_bft_decision(BftHeight(2), &without_signatures, &without_signatures_pointer)
        .expect("writing a decision without signatures should succeed");

    db.write_bft_conflicting_certificate(BftHeight(1), TFCHash([9; 32]), &with_signatures_pointer)
        .expect("writing a conflicting certificate should succeed");

    let decision = db.bft_decision(BftHeight(1)).expect("the decision with signatures reads back");
    assert!(decision.holds_signatures());
    assert_eq!(decision.block, with_signatures);
    let decision = db.bft_decision(BftHeight(2)).expect("the decision without signatures reads back");
    assert!(!decision.holds_signatures());
    assert_eq!(decision.block.blake3_hash(), without_signatures.blake3_hash());
    assert_eq!(decision.block.previous_block_fat_ptr, with_signatures_pointer, "the parent's signatures are stored");
    assert_eq!(
        db.bft_conflicting_certificates().len(),
        1,
        "bft_conflicting_certificates must hold the written certificate"
    );
}

fn exercise_fin_columns(db: &ZebraDb, block_1: &Block) {
    db.write_crosslink_fin(Height(1), block_1.hash())
        .expect("writing crosslink_fin should succeed");
    db.write_crosslink_bft_dropped(Height(1), block_1.hash())
        .expect("writing crosslink_bft_dropped should succeed");
    assert_eq!(db.crosslink_fin(), Some((Height(1), block_1.hash())));
    assert_eq!(db.crosslink_bft_dropped(), Some((Height(1), block_1.hash())));
}

/// The Heartwood activation block is the first leaf of its history tree, so it completes its
/// own leaf node and needs none to its left.
fn exercise_flyclient_column(db: &ZebraDb, network: &Network) {
    let heartwood_block: Arc<Block> = zebra_test::vectors::BLOCK_MAINNET_903000_BYTES
        .zcash_deserialize_into()
        .expect("Heartwood activation block should deserialize");
    let mut batch = DiskWriteBatch::new();
    batch.prepare_flyclient_nodes_batch(
        db,
        network,
        &heartwood_block,
        BlockCommitmentTreeRoots {
            sapling: &Default::default(),
            orchard: &Default::default(),
            ironwood: &Default::default(),
        },
        &HistoryTree::default(),
    );
    db.write_batch(batch)
        .expect("writing flyclient batch should succeed");
    assert!(
        db.flyclient_node(Height(903_000), 0).is_some(),
        "flyclient_node_by_end_height must hold the block's leaf"
    );
}

fn assert_unique_column_families() -> BTreeSet<&'static str> {
    let registered_in_code: BTreeSet<&str> =
        STATE_COLUMN_FAMILIES_IN_CODE.iter().copied().collect();
    assert_eq!(
        registered_in_code.len(),
        STATE_COLUMN_FAMILIES_IN_CODE.len(),
        "STATE_COLUMN_FAMILIES_IN_CODE must not contain duplicate names"
    );
    assert!(
        !registered_in_code.contains("default"),
        "STATE_COLUMN_FAMILIES_IN_CODE must exclude RocksDB's implicit \"default\" CF"
    );

    registered_in_code
}

fn column_families_populated_by_genesis_blocks(
    network: &Network,
    registered_in_code: &BTreeSet<&'static str>,
) -> BTreeSet<&'static str> {
    let mut state = FinalizedState::new(&Config::ephemeral(), network)
        .expect("opening ephemeral state should succeed");
    wait_for_format_change_exit(&mut state.db);

    let rocksdb_cfs: BTreeSet<String> = state
        .db
        .list_cf()
        .expect("listing CFs should succeed")
        .into_iter()
        .filter(|name| name != "default")
        .collect();
    let expected_cfs: BTreeSet<String> = registered_in_code
        .iter()
        .map(|&name| name.to_string())
        .collect();
    assert_eq!(
        rocksdb_cfs, expected_cfs,
        "RocksDB CFs (minus \"default\") must exactly match STATE_COLUMN_FAMILIES_IN_CODE"
    );

    for height in 0..=2 {
        let block = load_block(network, height);
        state
            .commit_finalized_direct(block.into(), None, "cf coverage test")
            .expect("committing block should succeed");
    }

    let mut covered_cfs: BTreeSet<&str> = BTreeSet::new();
    for &cf_name in STATE_COLUMN_FAMILIES_IN_CODE {
        if !dump_column_family(&state.db, cf_name).is_empty() {
            covered_cfs.insert(cf_name);
        }
    }

    for &cf_name in EMPTY_AFTER_GENESIS_BLOCKS_CFS {
        assert!(
            !covered_cfs.contains(cf_name),
            "CF `{cf_name}` was expected to be empty after blocks 0..=2, update EMPTY_AFTER_GENESIS_BLOCKS_CFS"
        );
    }

    state.db.shutdown(true);
    drop(state);
    covered_cfs
}

fn open_column_family_exercise_state(network: &Network) -> FinalizedState {
    let exercise_state = FinalizedState {
        db: ZebraDb::new(
            &Config::ephemeral(),
            STATE_DATABASE_KIND,
            &state_database_format_version_in_code(),
            network,
            true,
            STATE_COLUMN_FAMILIES_IN_CODE
                .iter()
                .map(ToString::to_string),
            false,
        )
        .expect("opening disposable exercise db should succeed"),
        debug_stop_at_height: None,
    };
    exercise_state.db.mark_finished_format_upgrades();

    exercise_state
}

fn exercise_history_tree(db: &ZebraDb, network: &Network) {
    let heartwood_block: Arc<Block> = zebra_test::vectors::BLOCK_MAINNET_903000_BYTES
        .zcash_deserialize_into()
        .expect("Heartwood activation block should deserialize");
    let history_tree = HistoryTree::from(
        NonEmptyHistoryTree::from_block(
            network,
            heartwood_block,
            BlockCommitmentTreeRoots {
                sapling: &Default::default(),
                orchard: &Default::default(),
                ironwood: &Default::default(),
            },
        )
        .expect("constructing Heartwood history tree should succeed"),
    );
    let mut batch = DiskWriteBatch::new();
    batch.update_history_tree(db, &history_tree);
    db.write_batch(batch)
        .expect("writing history_tree batch should succeed");
    assert_eq!(
        db.history_tree().hash(),
        history_tree.hash(),
        "reading back history_tree must match written root"
    );
}

fn exercise_nullifier_columns(db: &ZebraDb) {
    let sprout_nf = sprout::Nullifier::from([0x11; 32]);
    let sapling_nf = sapling::Nullifier::from([0x22; 32]);
    let mut orchard_nf_bytes = [0u8; 32];
    orchard_nf_bytes[0] = 1;
    let orchard_nf = orchard::Nullifier::try_from(orchard_nf_bytes)
        .expect("small canonical bytes must form a valid Orchard nullifier");
    let mut ironwood_nf_bytes = [0u8; 32];
    ironwood_nf_bytes[0] = 2;
    let ironwood_nf = ironwood::Nullifier::from(
        orchard::Nullifier::try_from(ironwood_nf_bytes)
            .expect("small canonical bytes must form a valid Ironwood nullifier"),
    );

    #[cfg(feature = "indexer")]
    let nullifier_value = TransactionLocation::from_usize(Height(1), 0);
    #[cfg(not(feature = "indexer"))]
    let nullifier_value = ();

    let mut batch = DiskWriteBatch::new();
    batch.zs_insert(
        &db.cf_handle("sprout_nullifiers")
            .expect("sprout_nullifiers CF must exist"),
        sprout_nf,
        nullifier_value,
    );
    batch.zs_insert(
        &db.cf_handle("sapling_nullifiers")
            .expect("sapling_nullifiers CF must exist"),
        sapling_nf,
        nullifier_value,
    );
    batch.zs_insert(
        &db.cf_handle("orchard_nullifiers")
            .expect("orchard_nullifiers CF must exist"),
        orchard_nf,
        nullifier_value,
    );
    batch.zs_insert(
        &db.cf_handle("ironwood_nullifiers")
            .expect("ironwood_nullifiers CF must exist"),
        ironwood_nf,
        nullifier_value,
    );
    db.write_batch(batch)
        .expect("writing nullifier batch should succeed");
    assert!(
        db.contains_sprout_nullifier(&sprout_nf),
        "sprout_nullifiers must contain written Sprout nullifier"
    );
    assert!(
        db.contains_sapling_nullifier(&sapling_nf),
        "sapling_nullifiers must contain written Sapling nullifier"
    );
    assert!(
        db.contains_orchard_nullifier(&orchard_nf),
        "orchard_nullifiers must contain written Orchard nullifier"
    );
    assert!(
        db.contains_ironwood_nullifier(&ironwood_nf),
        "ironwood_nullifiers must contain written Ironwood nullifier"
    );
}

fn exercise_note_commitment_subtree_columns(db: &ZebraDb) {
    let sapling_subtree = NoteCommitmentSubtree::new(
        0u16,
        Height(1),
        sapling_crypto::Node::from_bytes([0; 32])
            .expect("zero bytes must form a valid Sapling node"),
    );
    let orchard_subtree =
        NoteCommitmentSubtree::new(0u16, Height(1), orchard::tree::Node::default());
    let ironwood_subtree =
        NoteCommitmentSubtree::new(0u16, Height(1), orchard::tree::Node::default());

    let mut batch = DiskWriteBatch::new();
    batch.insert_sapling_subtree(db, &sapling_subtree);
    batch.insert_orchard_subtree(db, &orchard_subtree);
    batch.insert_ironwood_subtree(db, &ironwood_subtree);
    db.write_batch(batch)
        .expect("writing subtree batch should succeed");
    assert_eq!(
        db.sapling_subtree_list_by_index_range(..)
            .get(&sapling_subtree.index),
        Some(&sapling_subtree.into_data()),
        "reading back sapling_note_commitment_subtree must match written subtree"
    );
    assert_eq!(
        db.orchard_subtree_list_by_index_range(..)
            .get(&orchard_subtree.index),
        Some(&orchard_subtree.into_data()),
        "reading back orchard_note_commitment_subtree must match written subtree"
    );
    assert_eq!(
        db.ironwood_subtree_list_by_index_range(..)
            .get(&ironwood_subtree.index),
        Some(&ironwood_subtree.into_data()),
        "reading back ironwood_note_commitment_subtree must match written subtree"
    );
}

fn exercise_pq_key_balance_column(db: &ZebraDb) {
    let key = pq_lock(0x33);
    let mut balance = AddressBalanceLocation::new(OutputLocation::from_usize(Height(1), 0, 1));
    *balance.balance_mut() = 5_000.try_into().expect("valid amount");
    *balance.received_mut() = 5_000;

    let mut batch = DiskWriteBatch::new();
    batch.zs_insert(
        &db.cf_handle(BALANCE_BY_PQ_KEY)
            .expect("balance_by_pq_key CF must exist"),
        key,
        balance,
    );
    db.write_batch(batch)
        .expect("writing balance_by_pq_key batch should succeed");
    assert_eq!(
        db.pq_key_balance_location(&key),
        Some(balance),
        "typed read on balance_by_pq_key must return the written balance"
    );
}

#[cfg(feature = "indexer")]
fn exercise_spent_output_column(db: &ZebraDb, network: &Network, block_0: &Block, block_1: &Block) {
    let spent_out_loc = OutputLocation::from_usize(Height(0), 0, 0);
    let coinbase_tx = &block_0.transactions[0];
    let spent_outpoint = transparent::OutPoint {
        hash: coinbase_tx.hash(),
        index: 0,
    };
    let spent_utxo = transparent::Utxo::new(coinbase_tx.outputs()[0].clone(), Height(0), true);
    let finalized = finalized_spending_block(block_1, spent_outpoint);

    let new_outputs_by_out_loc = BTreeMap::new();
    let spent_utxos_by_outpoint = HashMap::from([(spent_outpoint, spent_utxo.clone())]);
    let spent_utxos_by_out_loc = BTreeMap::from([(spent_out_loc, spent_utxo.clone())]);
    let out_loc_by_outpoint = HashMap::from([(spent_outpoint, spent_out_loc)]);
    let mut address_balances = HashMap::new();
    if let Some(addr) = spent_utxo.output.address(network) {
        let bal_loc = db
            .address_balance_location(&addr)
            .expect("block 0 coinbase address must have a balance location");
        address_balances.insert(addr, bal_loc);
    }

    let mut batch = DiskWriteBatch::new();
    batch.prepare_transparent_transaction_batch(
        db,
        network,
        &finalized,
        &new_outputs_by_out_loc,
        &spent_utxos_by_outpoint,
        &spent_utxos_by_out_loc,
        &out_loc_by_outpoint,
        AddressBalanceLocationUpdates::Insert(address_balances),
        HashMap::new(),
    );
    db.write_batch(batch)
        .expect("writing transparent spend batch should succeed");

    assert_eq!(
        db.spending_transaction_hash(&spent_outpoint.into()),
        Some(block_1.transactions[0].hash()),
        "indexer spending_transaction_hash must resolve the spent output through tx_loc_by_spent_out_loc"
    );
}

#[cfg(feature = "indexer")]
fn finalized_spending_block(
    block_1: &Block,
    spent_outpoint: transparent::OutPoint,
) -> FinalizedBlock {
    let spending_tx = Arc::new(Transaction::test_v1(
        vec![transparent::Input::PrevOut {
            outpoint: spent_outpoint,
            unlock_script: transparent::Script::new(&[]),
            sequence: 0xffff_ffff,
        }],
        vec![],
        LockTime::unlocked(),
    ));
    let mut synthetic_block = block_1.clone();
    synthetic_block.transactions = vec![spending_tx];
    let synthetic_block = Arc::new(synthetic_block);
    let transaction_hashes: Arc<[_]> = synthetic_block
        .transactions
        .iter()
        .map(|tx| tx.hash())
        .collect();
    FinalizedBlock::from_checkpoint_verified(
        CheckpointVerifiedBlock(SemanticallyVerifiedBlock {
            block: synthetic_block,
            hash: block::Hash([0x00; 32]),
            height: Height(1),
            new_outputs: HashMap::new(),
            transaction_hashes,
            received_time: None,
        }),
        Treestate::default(),
        DeferredPoolBalanceChange::zero(),
    )
}

#[cfg(not(feature = "indexer"))]
fn exercise_spent_output_column(db: &ZebraDb) {
    let spent_out_loc = OutputLocation::from_usize(Height(0), 0, 0);
    let spending_tx_loc = TransactionLocation::from_usize(Height(1), 0);
    let mut batch = DiskWriteBatch::new();
    let _ = db
        .tx_loc_by_spent_output_loc_cf()
        .with_batch_for_writing(&mut batch)
        .zs_insert(&spent_out_loc, &spending_tx_loc);
    db.write_batch(batch)
        .expect("writing tx_loc_by_spent_out_loc batch should succeed");
    assert_eq!(
        db.tx_location_by_spent_output_location(&spent_out_loc),
        Some(spending_tx_loc),
        "typed read on tx_loc_by_spent_out_loc must return written TransactionLocation"
    );
}
