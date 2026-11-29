use super::*;
use crate::FinalizedState;
use zebra_chain::block::{Hash, Height};

#[test]
fn accepted_bft_history_and_conflict_evidence_survive_cache_deletion() {
    use zcash_primitives::bft::{BftBlock, FatPointerToBftBlock};
    let _init = zebra_test::init();
    let root = tempfile::tempdir().unwrap();
    let config = settings(root.path());
    let block = BftBlock {
        version: 2,
        height: 0,
        previous_block_fat_ptr: FatPointerToBftBlock::null(),
        headers: vec![],
        slashforks: vec![],
        do_not_include_until_bc_height: 0,
    };
    let certificate = FatPointerToBftBlock::from_parts(block.blake3_hash(), 0, 0, &[]);
    {
        let state = state(&Config {
            data_dir: None,
            ..config.clone()
        });
        state
            .db
            .write_bft_decision(0, &block, &certificate, &[])
            .unwrap();
        state
            .db
            .write_bft_conflicting_certificate(0, [42; 32], &certificate)
            .unwrap();
    }
    prepare(&config, &Network::Mainnet, [3; 32], true, false).unwrap();
    fs::remove_dir_all(&config.cache_dir).unwrap();
    let restored = state(&config);
    assert_eq!(
        restored.db.bft_decision(0).unwrap().fat_pointer,
        certificate
    );
    assert_eq!(
        restored.db.bft_conflicting_certificates(),
        vec![(0, [42; 32], certificate.clone())]
    );
    assert!(!restored.db.signing_history_ready(0));
    assert!(restored.db.signing_history_ready(1));
    let another_certificate = FatPointerToBftBlock::from_parts(block.blake3_hash(), 0, 1, &[]);
    restored
        .db
        .write_bft_decision(0, &block, &another_certificate, &[])
        .unwrap();
    assert_eq!(
        restored.db.bft_decision(0).unwrap().fat_pointer,
        certificate
    );
    let different = BftBlock {
        do_not_include_until_bc_height: 1,
        ..block
    };
    assert!(restored
        .db
        .write_bft_decision(0, &different, &another_certificate, &[])
        .is_err());
}

#[test]
fn committed_cache_floor_is_preserved_by_migration_and_new_writes() {
    use std::sync::Arc;
    use zebra_chain::{block::Block, serialization::ZcashDeserializeInto};
    let _init = zebra_test::init();
    let blocks: Vec<Arc<Block>> = [
        zebra_test::vectors::BLOCK_MAINNET_GENESIS_BYTES.as_slice(),
        zebra_test::vectors::BLOCK_MAINNET_1_BYTES.as_slice(),
    ]
    .into_iter()
    .map(|bytes| bytes.zcash_deserialize_into().unwrap())
    .collect();
    for migrate in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let config = settings(root.path());
        let initial = if migrate {
            Config {
                data_dir: None,
                ..config.clone()
            }
        } else {
            prepare(&config, &Network::Mainnet, [3; 32], false, true).unwrap();
            config.clone()
        };
        {
            let mut state = state(&initial);
            for block in &blocks {
                state
                    .commit_finalized_direct(
                        crate::CheckpointVerifiedBlock::from(block.clone()).into(),
                        None,
                        "fixture",
                    )
                    .unwrap();
            }
        }
        if migrate {
            prepare(&config, &Network::Mainnet, [3; 32], true, false).unwrap();
        }
        fs::remove_dir_all(&config.cache_dir).unwrap();
        let mut rebuilt = state(&config);
        assert_eq!(
            rebuilt.db.recovery_anchor(),
            Some((Height(1), blocks[1].hash()))
        );
        rebuilt
            .commit_finalized_direct(
                crate::CheckpointVerifiedBlock::from(blocks[0].clone()).into(),
                None,
                "replay genesis",
            )
            .unwrap();
        assert_eq!(
            rebuilt.db.recovery_anchor(),
            Some((Height(1), blocks[1].hash())),
            "replay cannot lower the durable floor"
        );
        assert!(rebuilt
            .db
            .check_durable_finality(Height(1), Hash([17; 32]))
            .is_err());
        rebuilt
            .commit_finalized_direct(
                crate::CheckpointVerifiedBlock::from(blocks[1].clone()).into(),
                None,
                "replay anchor",
            )
            .unwrap();
        assert_eq!(rebuilt.db.hash(Height(1)), Some(blocks[1].hash()));
    }
}

fn settings(root: &std::path::Path) -> Config {
    Config {
        cache_dir: root.join("cache"),
        data_dir: Some(root.join("data")),
        delete_old_database: false,
        ..Config::default()
    }
}

fn state(config: &Config) -> FinalizedState {
    FinalizedState::new_with_debug(
        config,
        &Network::Mainnet,
        true,
        #[cfg(feature = "elasticsearch")]
        false,
        false,
    )
    .unwrap()
}

fn legacy(config: &Config) {
    let legacy = Config {
        data_dir: None,
        ..config.clone()
    };
    let state = state(&legacy);
    state.db.write_tenderlink_wal(80, vec![1, 2, 3]).unwrap();
    state.db.write_tenderlink_wal(150, vec![7, 8, 9]).unwrap();
    state
        .db
        .write_crosslink_fin(Height(12), Hash([9; 32]))
        .unwrap();
    state
        .db
        .write_crosslink_bft_dropped(Height(15), Hash([8; 32]))
        .unwrap();
}

#[test]
fn migration_and_cache_deletion_preserve_signing_and_finality() {
    let _init = zebra_test::init();
    let root = tempfile::tempdir().unwrap();
    let config = settings(root.path());
    legacy(&config);
    fs::write(config.cache_dir.join("operator-marker"), b"keep").unwrap();
    assert!(prepare(&config, &Network::Mainnet, [3; 32], false, false).is_err());
    prepare(&config, &Network::Mainnet, [3; 32], true, false).unwrap();
    prepare(&config, &Network::Mainnet, [3; 32], true, false).unwrap();
    assert_eq!(
        fs::read(config.cache_dir.join("operator-marker")).unwrap(),
        b"keep"
    );
    {
        let migrated = state(&config);
        assert_eq!(migrated.db.tenderlink_wal(0), vec![(150, vec![7, 8, 9])]);
        migrated.db.write_tenderlink_wal(151, vec![10, 11]).unwrap();
    }
    fs::remove_dir_all(&config.cache_dir).unwrap();
    prepare(&config, &Network::Mainnet, [3; 32], false, false).unwrap();
    let rebuilt = state(&config);
    assert_eq!(
        rebuilt.db.tenderlink_wal(0),
        vec![(150, vec![7, 8, 9]), (151, vec![10, 11])]
    );
    assert_eq!(
        rebuilt.db.crosslink_fin(),
        Some((Height(12), Hash([9; 32])))
    );
    assert_eq!(
        rebuilt.db.crosslink_bft_dropped(),
        Some((Height(15), Hash([8; 32])))
    );
    assert!(
        !rebuilt.db.signing_history_ready(80),
        "pruned heights must not be signed again"
    );
    assert!(!rebuilt.db.signing_history_ready(150));
    assert!(rebuilt.db.signing_history_ready(151));
    assert!(rebuilt.db.write_tenderlink_wal(80, vec![4]).is_err());
    assert!(rebuilt
        .db
        .check_durable_finality(Height(12), Hash([7; 32]))
        .is_err());
    assert!(rebuilt
        .db
        .check_durable_finality(Height(12), Hash([9; 32]))
        .is_ok());
}

#[test]
fn missing_or_corrupt_durable_store_never_reimports_stale_cache_records() {
    let _init = zebra_test::init();
    let root = tempfile::tempdir().unwrap();
    let config = settings(root.path());
    legacy(&config);
    prepare(&config, &Network::Mainnet, [3; 32], true, false).unwrap();
    {
        let migrated = state(&config);
        migrated.db.write_tenderlink_wal(180, vec![42]).unwrap();
    }
    let path = path(&config, &Network::Mainnet).unwrap();
    {
        let raw = open(&path, false).unwrap();
        raw.delete_cf(raw.cf_handle(META).unwrap(), MANIFEST)
            .unwrap();
    }
    assert!(prepare(&config, &Network::Mainnet, [3; 32], true, false).is_err());
    {
        let mut raw = open(&path, false).unwrap();
        raw.drop_cf("tenderlink_wal_by_height").unwrap();
    }
    assert!(prepare(&config, &Network::Mainnet, [3; 32], true, false).is_err());
    assert!(!DB::list_cf(&Options::default(), &path)
        .unwrap()
        .iter()
        .any(|name| name == "tenderlink_wal_by_height"));
    fs::remove_dir_all(path).unwrap();
    assert!(prepare(&config, &Network::Mainnet, [3; 32], false, false).is_err());
    assert!(prepare(&config, &Network::Mainnet, [3; 32], true, true).is_err());
}

#[test]
fn migration_refuses_a_running_node_or_a_different_identity() {
    let _init = zebra_test::init();
    let root = tempfile::tempdir().unwrap();
    let config = settings(root.path());
    let legacy_config = Config {
        data_dir: None,
        ..config.clone()
    };
    let running = state(&legacy_config);
    assert!(prepare(&config, &Network::Mainnet, [3; 32], true, false).is_err());
    drop(running);
    prepare(&config, &Network::Mainnet, [3; 32], true, false).unwrap();
    assert!(prepare(&config, &Network::Mainnet, [4; 32], false, false).is_err());
    prepare(&config, &Network::Mainnet, [3; 32], false, false).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let data = config.data_dir.as_ref().unwrap();
        fs::set_permissions(data, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(prepare(&config, &Network::Mainnet, [3; 32], false, false).is_err());
        fs::set_permissions(data, fs::Permissions::from_mode(0o700)).unwrap();
        fs::rename(data.join("consensus"), data.join("moved-consensus")).unwrap();
        symlink(data.join("moved-consensus"), data.join("consensus")).unwrap();
        assert!(prepare(&config, &Network::Mainnet, [3; 32], false, false).is_err());
    }
}

#[test]
fn interrupted_copies_resume_but_conflicting_records_are_not_overwritten() {
    let _init = zebra_test::init();
    for conflict in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let config = settings(root.path());
        legacy(&config);
        let destination = path(&config, &Network::Mainnet).unwrap();
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        let value: &[u8] = if conflict { &[99] } else { &[7, 8, 9] };
        {
            // A crash after one copied row but before the ready manifest was committed.
            let raw = open(&destination, true).unwrap();
            raw.put_cf(
                raw.cf_handle("tenderlink_wal_by_height").unwrap(),
                150u32.to_be_bytes(),
                value,
            )
            .unwrap();
        }
        assert!(prepare(&config, &Network::Mainnet, [3; 32], false, false).is_err());
        let result = prepare(&config, &Network::Mainnet, [3; 32], true, false);
        assert_eq!(result.is_err(), conflict, "{result:?}");
        let raw = open(&destination, false).unwrap();
        assert_eq!(
            raw.get_cf(
                raw.cf_handle("tenderlink_wal_by_height").unwrap(),
                150u32.to_be_bytes()
            )
            .unwrap()
            .unwrap(),
            value
        );
        drop(raw);
        if !conflict {
            let cache = config.db_path(
                STATE_DATABASE_KIND,
                state_database_format_version_in_code().major,
                &Network::Mainnet,
            );
            {
                // The ready destination exists, but one source row was not retired yet.
                let raw = open(&cache, false).unwrap();
                raw.put_cf(
                    raw.cf_handle("tenderlink_wal_by_height").unwrap(),
                    150u32.to_be_bytes(),
                    value,
                )
                .unwrap();
                raw.delete_cf(raw.cf_handle(META).unwrap(), RETIRED)
                    .unwrap();
            }
            assert!(prepare(&config, &Network::Mainnet, [3; 32], false, false).is_err());
            prepare(&config, &Network::Mainnet, [3; 32], true, false).unwrap();
            {
                let raw = open(&cache, false).unwrap();
                // An older binary writing after completed migration is not cleanup to retry.
                raw.put_cf(
                    raw.cf_handle("tenderlink_wal_by_height").unwrap(),
                    151u32.to_be_bytes(),
                    [42],
                )
                .unwrap();
            }
            assert!(prepare(&config, &Network::Mainnet, [3; 32], true, false).is_err());
        }
    }
}
