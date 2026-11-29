use super::*;

fn config(root: &Path) -> ZebradConfig {
    let mut config = ZebradConfig::default();
    config.state.cache_dir = root.join("cache");
    config.state.ephemeral = true; // The file tests do not open a database.
    config.crosslink.seed_file = Some(root.join("identity/secret.seed"));
    config
}

fn legacy(config: &ZebradConfig, bytes: &[u8]) {
    fs::create_dir_all(&config.state.cache_dir).unwrap();
    fs::write(legacy_path(config), bytes).unwrap();
}

#[test]
fn startup_requires_explicit_migration_and_preserves_the_seed() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    legacy(&config, &[0x43; SEED_LEN]);
    assert!(load(&config)
        .err()
        .unwrap()
        .to_string()
        .contains("migration required"));
    assert_eq!(fs::read(legacy_path(&config)).unwrap(), [0x43; SEED_LEN]);
    assert!(!path(&config).unwrap().exists());
}

#[test]
fn migration_preserves_identity_and_survives_deleting_only_the_cache() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    let bytes = std::array::from_fn::<_, SEED_LEN, _>(|i| u8::try_from(i).unwrap());
    legacy(&config, &bytes);
    fs::write(config.state.cache_dir.join("chain-data"), b"keep me").unwrap();
    let destination = migrate(&config).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    assert!(!legacy_path(&config).exists());
    assert_eq!(
        fs::read(config.state.cache_dir.join("chain-data")).unwrap(),
        b"keep me"
    );
    assert_eq!(
        migrate(&config).unwrap(),
        destination,
        "migration is retryable"
    );
    fs::remove_dir_all(&config.state.cache_dir).unwrap();
    assert_eq!(load(&config).unwrap().bytes, bytes);
}

#[test]
fn malformed_seeds_are_never_replaced() {
    for bytes in [vec![], vec![5; 7], vec![5; 33]] {
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        legacy(&config, &bytes);
        assert!(migrate(&config).is_err());
        assert_eq!(fs::read(legacy_path(&config)).unwrap(), bytes);
        let destination = path(&config).unwrap();
        assert!(!destination.exists());
        fs::remove_file(legacy_path(&config)).unwrap();
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::write(&destination, &bytes).unwrap();
        assert!(load(&config).is_err());
        assert_eq!(fs::read(destination).unwrap(), bytes);
    }
}

#[test]
fn missing_seed_with_existing_state_is_not_first_start() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    fs::create_dir_all(&config.state.cache_dir).unwrap();
    fs::write(config.state.cache_dir.join("chain-data"), b"existing state").unwrap();
    assert!(load(&config).is_err());
    assert!(migrate(&config).is_err());
    assert!(!path(&config).unwrap().exists());
}

#[test]
fn migration_refuses_conflicts_and_resumes_an_identical_copy() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    legacy(&config, &[3; SEED_LEN]);
    let destination = path(&config).unwrap();
    write_new(&destination, &[4; SEED_LEN]).unwrap();
    assert!(migrate(&config)
        .err()
        .unwrap()
        .to_string()
        .contains("conflict"));
    assert_eq!(fs::read(&destination).unwrap(), [4; SEED_LEN]);
    assert_eq!(fs::read(legacy_path(&config)).unwrap(), [3; SEED_LEN]);
    fs::remove_file(&destination).unwrap();
    write_new(&destination, &[3; SEED_LEN]).unwrap();
    migrate(&config).unwrap();
    assert!(!legacy_path(&config).exists());
    assert_eq!(fs::read(destination).unwrap(), [3; SEED_LEN]);
}

#[test]
fn failed_destination_write_preserves_the_original() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    legacy(&config, &[7; SEED_LEN]);
    fs::write(root.path().join("identity"), b"not a directory").unwrap();
    assert!(migrate(&config).is_err());
    assert_eq!(fs::read(legacy_path(&config)).unwrap(), [7; SEED_LEN]);
}

#[test]
fn node_holds_an_exclusive_seed_lock() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    let first = load(&config).unwrap();
    assert!(load(&config).is_err());
    let bytes = first.bytes;
    drop(first);
    assert_eq!(load(&config).unwrap().bytes, bytes);
}

#[test]
fn concurrent_creation_publishes_one_complete_seed() {
    let root = tempfile::tempdir().unwrap();
    let destination = root.path().join("identity/secret.seed");
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
    let writers: Vec<_> = (0..8u8)
        .map(|n| {
            let (path, barrier) = (destination.clone(), barrier.clone());
            std::thread::spawn(move || {
                barrier.wait();
                (n, write_new(&path, &[n; SEED_LEN]))
            })
        })
        .collect();
    let mut winner = None;
    for writer in writers {
        let (n, result) = writer.join().unwrap();
        match result {
            Ok(()) => assert!(winner.replace(n).is_none()),
            Err(err) => assert_eq!(err.kind(), io::ErrorKind::AlreadyExists),
        }
    }
    assert_eq!(fs::read(destination).unwrap(), [winner.unwrap(); SEED_LEN]);
    assert_eq!(
        fs::read_dir(root.path().join("identity")).unwrap().count(),
        1
    );
}

#[test]
fn custom_nodes_need_distinct_explicit_paths_outside_the_cache() {
    let root = tempfile::tempdir().unwrap();
    let mut config = config(root.path());
    config.crosslink.seed_file = None;
    assert!(path(&config).is_err());
    config.crosslink.seed_file = Some(PathBuf::from("relative.seed"));
    assert!(path(&config).is_err());
    config.crosslink.seed_file = Some(config.state.cache_dir.join("keys/seed"));
    assert!(path(&config).is_err());
    #[cfg(windows)]
    {
        config.crosslink.seed_file = Some(root.path().join("CACHE/keys/seed"));
        assert!(path(&config).is_err());
    }
    config.crosslink.seed_file = Some(root.path().join("identity/../cache/seed"));
    assert!(path(&config).is_err());
    config.crosslink.seed_file = Some(root.path().join("identity/seed"));
    assert!(path(&config).is_ok());
}

#[cfg(unix)]
#[test]
fn creation_is_owner_only_and_symlinks_are_refused() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let root = tempfile::tempdir().unwrap();
    let mut config = config(root.path());
    let seed = load(&config).unwrap();
    let destination = path(&config).unwrap();
    assert_eq!(
        fs::metadata(&destination).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(destination.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    drop(seed);
    let link = root.path().join("linked.seed");
    symlink(&destination, &link).unwrap();
    config.crosslink.seed_file = Some(link);
    assert!(load(&config).is_err());
    fs::create_dir_all(&config.state.cache_dir).unwrap();
    symlink(&config.state.cache_dir, root.path().join("cache-link")).unwrap();
    config.crosslink.seed_file = Some(root.path().join("cache-link/new/seed"));
    assert!(path(&config).is_err());
}

#[test]
fn durable_paths_are_disjoint_and_missing_seeds_do_not_reset_consensus() {
    let root = tempfile::tempdir().unwrap();
    let mut config = config(root.path());
    configure(&mut config).unwrap();
    assert_eq!(config.state.data_dir, Some(root.path().join("identity")));
    // A config from the seed-only release must resolve its durable root through normal
    // application config loading, not only when this module is called directly.
    let config_file = root.path().join("node.toml");
    fs::write(
        &config_file,
        format!(
            "[state]\ncache_dir = {:?}\n[crosslink]\nseed_file = {:?}\n",
            root.path().join("cache"),
            root.path().join("identity/secret.seed"),
        ),
    )
    .unwrap();
    let loaded =
        ZebradConfig::load_with_env(Some(config_file), "CROSSLINK_STORAGE_CONFIG_TEST").unwrap();
    assert_eq!(loaded.state.data_dir, config.state.data_dir);
    fs::create_dir_all(root.path().join("identity/consensus")).unwrap();
    assert!(load(&config).is_err());
    assert!(!path(&config).unwrap().exists());
    config.state.data_dir = Some(root.path().join("cache/private"));
    assert!(configure(&mut config).is_err());
    config.state.data_dir = Some(root.path().to_owned());
    assert!(configure(&mut config).is_err());
}

#[test]
fn zcashd_wallet_must_not_be_nested_in_chain_cache() {
    let root = tempfile::tempdir().unwrap();
    let mut config = config(root.path());
    config.zcashd_compat.enabled = true;
    config.zcashd_compat.manage_zcashd = true;
    assert!(validate_zcashd(&config).is_err());
    config.zcashd_compat.zcashd_datadir = Some(root.path().join("zcashd-data"));
    assert!(validate_zcashd(&config).is_ok());
    config.zcashd_compat.zcashd_extra_args = vec![format!(
        "-datadir={}",
        root.path().join("cache/hidden-wallet").display()
    )];
    assert!(validate_zcashd(&config).is_err());
}
