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
    let first = migrate(&config).unwrap();
    assert_eq!(first.seed_from, Some(legacy_path(&config)), "the first run reports the move");
    let destination = first.seed;
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    assert!(!legacy_path(&config).exists());
    assert_eq!(
        fs::read(config.state.cache_dir.join("chain-data")).unwrap(),
        b"keep me"
    );
    let again = migrate(&config).unwrap();
    assert_eq!(again.seed, destination, "migration is retryable");
    assert!(
        again.seed_from.is_none() && again.cache_from.is_none(),
        "a second run reports that nothing moved"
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
    assert!(copy_for_import(&config, &root.path().join("import/seed")).is_err());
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
fn seeds_are_owner_only_and_symlinks_are_refused() {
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
    let bytes = seed.bytes;
    drop(seed);
    fs::set_permissions(&destination, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(load(&config).unwrap().bytes, bytes);
    assert_eq!(
        fs::metadata(&destination).unwrap().permissions().mode() & 0o777,
        0o600,
        "a manually restored seed must also be protected"
    );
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
fn import_copies_only_an_existing_seed_to_an_unused_path() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    let destination = root.path().join("import/seed");
    assert!(copy_for_import(&config, &destination).is_err());
    assert!(!path(&config).unwrap().exists());
    let bytes = load(&config).unwrap().bytes;
    copy_for_import(&config, &destination).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    assert!(copy_for_import(&config, &destination).is_err());
    assert_eq!(fs::read(destination).unwrap(), bytes);
    legacy(&config, &bytes);
    let another = root.path().join("another-import/seed");
    assert!(copy_for_import(&config, &another).is_err());
    assert!(
        !another.exists(),
        "finish an interrupted migration before copying the identity"
    );
}

#[test]
fn a_seed_is_on_a_volume_only_under_a_deeper_mount_than_the_containers_root() {
    let mountinfo = "\
1012 905 0:211 / / rw,relatime master:375 - overlay overlay rw,lowerdir=/var/lib/docker/overlay2/l/A
1013 1012 0:213 / /proc rw,nosuid,nodev,noexec,relatime - proc proc rw
1022 1012 8:1 /var/lib/docker/volumes/zebrad-cache/_data /home/zebra/.cache/zebra rw,relatime - ext4 /dev/sda1 rw
1023 1012 8:1 /var/lib/docker/volumes/zebrad-seed/_data /home/zebra/.local/share/crosslink rw,relatime - ext4 /dev/sda1 rw
1024 1012 8:1 /srv/my\\040seeds /srv/my\\040seeds rw,relatime - ext4 /dev/sda1 rw
1025 1012 8:1 /var/lib/docker/volumes/x/_data /home/zebra/.local/share/crosslinked rw,relatime - ext4 /dev/sda1 rw
";
    let on = |p: &str| mount_point(mountinfo, Path::new(p)).unwrap();
    assert_eq!(on("/home/zebra/.local/share/crosslink/c/secret.seed"), Path::new("/home/zebra/.local/share/crosslink"));
    assert_eq!(on("/home/zebra/.cache/zebra/secret.seed"), Path::new("/home/zebra/.cache/zebra"));
    assert_eq!(on("/srv/my seeds/secret.seed"), Path::new("/srv/my seeds"));
    assert_eq!(on("/home/zebra/secret.seed"), Path::new("/"), "outside every volume");
    assert_eq!(on("/home/zebra/.local/share/crosslink2/secret.seed"), Path::new("/"), "a mount is matched by whole components");
}

/// Every file under `dir`, with its contents, and every directory, as `None`.
fn snapshot(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let p = entry.unwrap().path();
            let relative = p.strip_prefix(dir).unwrap().to_path_buf();
            if p.is_dir() {
                out.push((relative, None));
                stack.push(p);
            } else {
                out.push((relative, Some(fs::read(&p).unwrap())));
            }
        }
    }
    out.sort();
    out
}

fn contents_named(files: &[(PathBuf, Option<Vec<u8>>)], name: &str) -> Vec<Vec<u8>> {
    files
        .iter()
        .filter(|(p, _)| p.file_name().is_some_and(|n| n == name))
        .filter_map(|(_, c)| c.clone())
        .collect()
}

/// Every arrangement of the cache under its earlier name, the cache under its current name and
/// the durable seed, run through startup, migration twice and startup again. At every step no
/// seed and no chain data is lost, a refusal changes nothing, a node starts only with a seed it
/// already had unless it had nothing at all, and a finished migration leaves a node that starts.
#[test]
fn renaming_the_cache_keeps_every_seed_and_all_chain_data() {
    let Some(old_name) = OLD_CHAIN_DIRECTORY else {
        return;
    };
    const A: [u8; SEED_LEN] = [0xA1; SEED_LEN];
    const B: [u8; SEED_LEN] = [0xB2; SEED_LEN];
    #[derive(Clone, Copy, Debug)]
    enum Cache {
        Absent,
        Empty,
        Data,
        DataSeed(&'static [u8]),
    }
    let caches = [
        Cache::Absent,
        Cache::Empty,
        Cache::Data,
        Cache::DataSeed(&A),
        Cache::DataSeed(&B),
        Cache::DataSeed(&[5; 7]),
    ];
    let durables: [Option<&[u8]>; 3] = [None, Some(&A), Some(&B)];
    let mut renamed = 0;
    for old_state in caches {
        for new_state in caches {
            for durable in durables {
                let case = format!("old {old_state:?}, new {new_state:?}, durable {durable:?}");
                let root = tempfile::tempdir().unwrap();
                let mut config = config(root.path());
                config.state.cache_dir = root.path().join("cache").join(CHAIN_DIRECTORY);
                let old = root.path().join("cache").join(old_name);
                for (dir, state, marker) in [
                    (&old, old_state, "old chain"),
                    (&config.state.cache_dir, new_state, "new chain"),
                ] {
                    match state {
                        Cache::Absent => {}
                        Cache::Empty => fs::create_dir_all(dir).unwrap(),
                        Cache::Data | Cache::DataSeed(_) => {
                            fs::create_dir_all(dir).unwrap();
                            fs::write(dir.join("chain-data"), marker).unwrap();
                        }
                    }
                    if let Cache::DataSeed(bytes) = state {
                        fs::write(dir.join(FILE_NAME), bytes).unwrap();
                    }
                }
                let destination = path(&config).unwrap();
                if let Some(bytes) = durable {
                    fs::create_dir_all(destination.parent().unwrap()).unwrap();
                    fs::write(&destination, bytes).unwrap();
                }

                let mut migrated = false;
                for step in ["start", "migrate", "migrate again", "start again"] {
                    let before = snapshot(root.path());
                    let seeds = contents_named(&before, FILE_NAME);
                    let chains = contents_named(&before, "chain-data");
                    let fresh = before.iter().all(|(_, c)| c.is_none());
                    assert_eq!(is_new(&config).unwrap(), fresh, "{case}, {step}: is_new");
                    let old_relative = Path::new("cache").join(old_name);
                    let old_held = before.iter().any(|(p, _)| p.starts_with(&old_relative) && *p != old_relative);
                    let legacy_held = before.iter().any(|(p, _)| {
                        *p == old_relative.join(FILE_NAME)
                            || *p == Path::new("cache").join(CHAIN_DIRECTORY).join(FILE_NAME)
                    });
                    let mut report = None;
                    let result = match step {
                        "start" | "start again" => load(&config).map(|seed| Some(seed.bytes)),
                        _ => migrate(&config).map(|done| {
                            report = Some(done);
                            None
                        }),
                    };
                    let after = snapshot(root.path());
                    let still = contents_named(&after, FILE_NAME);
                    for seed in &seeds {
                        assert!(still.contains(seed), "{case}, {step}: lost a seed");
                    }
                    let still = contents_named(&after, "chain-data");
                    for chain in &chains {
                        assert!(still.contains(chain), "{case}, {step}: lost chain data");
                    }
                    match &result {
                        Err(_) => assert_eq!(after, before, "{case}, {step}: a refusal changed files"),
                        Ok(Some(bytes)) => {
                            assert!(
                                fresh || seeds.contains(&bytes.to_vec()),
                                "{case}, {step}: started with a seed it did not have"
                            );
                            assert!(old_cache(&config).unwrap().is_none(), "{case}, {step}");
                            assert!(!legacy_path(&config).exists(), "{case}, {step}");
                        }
                        Ok(None) => {
                            if migrated {
                                assert_eq!(after, before, "{case}, {step}: a second migration changed files");
                            }
                            migrated = true;
                            assert!(old_cache(&config).unwrap().is_none(), "{case}, {step}");
                            assert!(!legacy_path(&config).exists(), "{case}, {step}");
                            let done = report.as_ref().unwrap();
                            assert_eq!(done.seed, destination, "{case}, {step}");
                            assert_eq!(done.cache_from.is_some(), old_held, "{case}, {step}: reports the rename it did");
                            assert_eq!(done.seed_from.is_some(), legacy_held, "{case}, {step}: reports the seed it moved");
                            if let Some(from) = &done.seed_from {
                                assert!(
                                    before.iter().any(|(p, _)| root.path().join(p) == *from),
                                    "{case}, {step}: reports where the seed was"
                                );
                            }
                        }
                    }
                    if step == "start again" && migrated {
                        let bytes = result.expect("a migrated node starts").unwrap();
                        assert_eq!(fs::read(&destination).unwrap(), bytes, "{case}");
                    }
                }
                if matches!(old_state, Cache::DataSeed(bytes) if bytes == &A[..])
                    && matches!(new_state, Cache::Absent | Cache::Empty)
                    && durable != Some(&B[..])
                {
                    assert_eq!(fs::read(&destination).unwrap(), A, "{case}");
                    assert_eq!(
                        fs::read(config.state.cache_dir.join("chain-data")).unwrap(),
                        b"old chain",
                        "{case}"
                    );
                    renamed += 1;
                }
            }
        }
    }
    assert_eq!(renamed, 4, "the ordinary upgrades were all exercised");
}
