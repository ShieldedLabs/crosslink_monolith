use super::*;

fn config(root: &Path) -> ZebradConfig {
    let mut config = ZebradConfig::default();
    config.state.cache_dir = root.join("cache");
    config.state.ephemeral = true; // The file tests do not open a database.
    config.state.seed_file = Some(root.join("identity/secret.seed"));
    config
}

#[test]
fn malformed_seeds_are_never_replaced() {
    for bytes in [vec![], vec![5; 7], vec![5; 33]] {
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let destination = path(&config).unwrap();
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
    assert!(!path(&config).unwrap().exists());
}

/// D28's signing image or journal beside a missing seed records what that seed's key signed: no
/// new key starts beside it, whichever of the two is left.
#[test]
fn missing_seed_beside_a_signing_image_is_not_first_start() {
    use zebra_state::new_network::d28_image::{IMAGE_FILE_NAME, JOURNAL_FILE_NAME};
    for name in [IMAGE_FILE_NAME, JOURNAL_FILE_NAME] {
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let seed = path(&config).unwrap();
        fs::create_dir_all(seed.parent().unwrap()).unwrap();
        fs::write(seed.with_file_name(name), b"signed").unwrap();
        let err = format!("{:#}", load(&config).err().expect("no new seed beside a signing image"));
        assert!(err.contains(IMAGE_FILE_NAME) && err.contains(JOURNAL_FILE_NAME), "{err}");
        assert!(!seed.exists());
    }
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
    config.state.seed_file = None;
    assert!(path(&config).is_err());
    config.state.seed_file = Some(PathBuf::from("relative.seed"));
    assert!(path(&config).is_err());
    config.state.seed_file = Some(config.state.cache_dir.join("keys/seed"));
    assert!(path(&config).is_err());
    #[cfg(windows)]
    {
        config.state.seed_file = Some(root.path().join("CACHE/keys/seed"));
        assert!(path(&config).is_err());
    }
    config.state.seed_file = Some(root.path().join("identity/../cache/seed"));
    assert!(path(&config).is_err());
    config.state.seed_file = Some(root.path().join("identity/seed"));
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
    config.state.seed_file = Some(link);
    assert!(load(&config).is_err());
    fs::create_dir_all(&config.state.cache_dir).unwrap();
    symlink(&config.state.cache_dir, root.path().join("cache-link")).unwrap();
    config.state.seed_file = Some(root.path().join("cache-link/new/seed"));
    assert!(path(&config).is_err());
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

/// Every arrangement of the cache directory and the durable seed: a node starts with its own seed,
/// makes one only when it has nothing at all, and otherwise refuses and changes no file.
#[test]
fn startup_makes_a_seed_only_for_an_empty_node_and_a_refusal_changes_nothing() {
    const A: [u8; SEED_LEN] = [0xA1; SEED_LEN];
    const B: [u8; SEED_LEN] = [0xB2; SEED_LEN];
    let caches: [Option<&[(&str, &[u8])]>; 5] = [
        None,
        Some(&[]),
        Some(&[("chain-data", &b"chain"[..])]),
        Some(&[(FILE_NAME, &B[..])]),
        Some(&[("chain-data", &b"chain"[..]), (FILE_NAME, &B[..])]),
    ];
    let durables: [Option<&[u8]>; 3] = [None, Some(&A), Some(&[5; 7])];
    for cache in caches {
        for durable in durables {
            let case = format!("cache {cache:?}, durable {durable:?}");
            let root = tempfile::tempdir().unwrap();
            let config = config(root.path());
            if let Some(files) = cache {
                fs::create_dir_all(&config.state.cache_dir).unwrap();
                for (name, bytes) in files {
                    fs::write(config.state.cache_dir.join(name), bytes).unwrap();
                }
            }
            let destination = path(&config).unwrap();
            if let Some(bytes) = durable {
                fs::create_dir_all(destination.parent().unwrap()).unwrap();
                fs::write(&destination, bytes).unwrap();
            }
            let before = snapshot(root.path());
            let result = load(&config).map(|seed| seed.bytes);
            if durable == Some(&A[..]) {
                assert_eq!(result.unwrap(), A, "{case}");
                assert_eq!(snapshot(root.path()), before, "{case}");
            } else if durable.is_none() && cache.map_or(true, |files| files.is_empty()) {
                assert_eq!(fs::read(&destination).unwrap(), result.unwrap(), "{case}");
            } else {
                assert!(result.is_err(), "{case}");
                assert_eq!(snapshot(root.path()), before, "{case}");
            }
        }
    }
}
