//! Tests and test methods for low-level RocksDB access.

#![allow(clippy::unwrap_in_result)]
#![allow(dead_code)]

use std::ops::Deref;

use crate::service::finalized_state::disk_db::{DiskDb, DB};

// Enable older test code to automatically access the inner database via Deref coercion.
impl Deref for DiskDb {
    type Target = DB;

    fn deref(&self) -> &Self::Target {
        &self.db
    }
}

impl DiskDb {
    /// Returns a list of column family names in this database.
    pub fn list_cf(&self) -> Result<Vec<String>, rocksdb::Error> {
        let opts = DiskDb::options();
        let path = self.path();

        rocksdb::DB::list_cf(&opts, path)
    }
}

/// Old databases may retain the BB5 column after its conversion gate is retired.
/// The obsolete row has no effect on current reads, while ordinary columns survive.
#[test]
fn retired_termination_column_is_preserved_on_reopen() {
    use crate::{
        constants::{state_database_format_version_in_code, STATE_DATABASE_KIND},
        service::finalized_state::STATE_COLUMN_FAMILIES_IN_CODE,
        Config,
    };
    use zebra_chain::parameters::Network;

    let _init_guard = zebra_test::init();
    const OLD: &str = "terminated_finalizer_by_key";
    assert!(!STATE_COLUMN_FAMILIES_IN_CODE.contains(&OLD));
    let temp = tempfile::tempdir().unwrap();
    let config = Config { cache_dir: temp.path().to_owned(), ..Config::default() };
    let version = state_database_format_version_in_code();
    let network = Network::Mainnet;
    {
        let db = DiskDb::new(
            &config,
            STATE_DATABASE_KIND,
            &version,
            &network,
            STATE_COLUMN_FAMILIES_IN_CODE.iter().copied().chain([OLD]).map(str::to_owned),
            false,
        ).unwrap();
        db.put_cf(db.cf_handle(OLD).unwrap(), b"old-key", b"terminated").unwrap();
        db.put_cf(db.cf_handle("finalizer_reward_by_key").unwrap(), b"reward-key", b"credit").unwrap();
    }
    let reopened = DiskDb::new(
        &config,
        STATE_DATABASE_KIND,
        &version,
        &network,
        STATE_COLUMN_FAMILIES_IN_CODE.iter().map(ToString::to_string),
        false,
    ).unwrap();
    assert_eq!(reopened.get_cf(reopened.cf_handle(OLD).unwrap(), b"old-key").unwrap().as_deref(), Some(&b"terminated"[..]));
    assert_eq!(reopened.get_cf(reopened.cf_handle("finalizer_reward_by_key").unwrap(), b"reward-key").unwrap().as_deref(), Some(&b"credit"[..]));
}

/// Check that zs_iter_opts returns an upper bound one greater than provided inclusive end bounds.
#[test]
fn zs_iter_opts_increments_key_by_one() {
    let _init_guard = zebra_test::init();

    // TODO: add an empty key (`()` type or `[]` when serialized) test case
    let keys: [u32; 14] = [
        0,
        1,
        200,
        255,
        256,
        257,
        65535,
        65536,
        65537,
        16777215,
        16777216,
        16777217,
        16777218,
        u32::MAX,
    ];

    for key in keys {
        let (_, bytes) = DiskDb::zs_iter_bounds(&..=key.to_be_bytes().to_vec());
        let mut extra_bytes = bytes.expect("there should be an upper bound");
        let bytes = extra_bytes.split_off(extra_bytes.len() - 4);
        let upper_bound = u32::from_be_bytes(bytes.clone().try_into().expect("should be 4 bytes"));
        let expected_upper_bound = key.wrapping_add(1);

        assert_eq!(
            expected_upper_bound, upper_bound,
            "the upper bound should be 1 greater than the original key"
        );

        if expected_upper_bound == 0 {
            assert_eq!(
                extra_bytes,
                vec![1],
                "there should be an extra byte with a value of 1"
            );
        } else {
            assert_eq!(extra_bytes.len(), 0, "there should be no extra bytes");
        }
    }
}

#[cfg(test)]
mod wal_fuzz {
    use std::{
        path::Path,
        time::{Duration, Instant},
    };

    use rand::{seq::{IndexedRandom, SliceRandom}, Rng, RngExt, SeedableRng};
    use rand_chacha::ChaCha20Rng;
    use zebra_chain::parameters::Network;

    use crate::{
        constants::{state_database_format_version_in_code, STATE_DATABASE_KIND},
        service::finalized_state::{disk_db::DiskDb, STATE_COLUMN_FAMILIES_IN_CODE},
        Config,
    };

    const MIB: u64 = 1 << 20;

    /// The write-ahead log files in `path`, oldest first, with the total of their sizes.
    fn write_ahead_logs(path: &Path) -> (Vec<u64>, u64) {
        let mut numbers = Vec::new();
        let mut total = 0;
        for entry in std::fs::read_dir(path).expect("database directory is readable").flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(number) = name.strip_suffix(".log").and_then(|stem| stem.parse::<u64>().ok()) else { continue };
            // A log deleted since the directory was read is no longer there to count.
            let Ok(metadata) = entry.metadata() else { continue };
            numbers.push(number);
            total += metadata.len();
        }
        numbers.sort_unstable();
        (numbers, total)
    }

    fn put_random(db: &DiskDb, cf_name: &str, len: usize, rng: &mut ChaCha20Rng) {
        let cf = db.cf_handle(cf_name).expect("column family is open");
        let mut key = [0u8; 16];
        rng.fill_bytes(&mut key);
        // Runs of one random byte: the logs keep values as written, so they grow at full size,
        // while flushed tables compress them away and the disk does not fill with them.
        let value = vec![rng.random::<u8>(); len];
        db.put_cf(&cf, key, value).expect("write succeeds");
    }

    /// A write-ahead log file is deleted only once every column family with data in it has
    /// flushed, and a family that gets only a few small writes never fills its write buffer. So
    /// without a cap the logs that the busy families write grow until the disk fills, and the
    /// oldest is never deleted while the node runs.
    ///
    /// Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay one): which families are
    /// busy, which quiet ones hold data in the first log, which get small writes later and when,
    /// and every key, value size and value.
    #[test]
    fn write_ahead_logs_stay_bounded_however_writes_fall_across_column_families() {
        let _init_guard = zebra_test::init();
        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);

        let db = DiskDb::new(
            &Config::ephemeral(),
            STATE_DATABASE_KIND,
            &state_database_format_version_in_code(),
            &Network::Mainnet,
            STATE_COLUMN_FAMILIES_IN_CODE.iter().map(ToString::to_string),
            false,
        )
        .expect("an ephemeral database opens");

        let mut families: Vec<&str> = STATE_COLUMN_FAMILIES_IN_CODE.to_vec();
        families.shuffle(&mut rng);
        let busy_n = rng.random_range(1..=3);
        let (busy, quiet) = families.split_at(busy_n);
        let mut pinning: Vec<&str> = quiet.iter().copied().filter(|_| rng.random_bool(0.3)).collect();
        if pinning.is_empty() {
            pinning.push(quiet[rng.random_range(0..quiet.len())]);
        }
        for cf_name in &pinning {
            let len = rng.random_range(1..=4096);
            put_random(&db, cf_name, len, &mut rng);
        }
        let (first_logs, _) = write_ahead_logs(db.path());
        // The quiet writes went to the log being written, the newest; any older one may be empty.
        let pinned = *first_logs.last().expect("the quiet writes are in a log");

        let cap = DiskDb::MAX_TOTAL_WAL_BYTES;
        let target = cap + rng.random_range(256..=512) * MIB;
        let quiet_every = rng.random_range(16..=1024);
        let (mut written, mut puts, mut peak) = (0, 0u64, 0);
        while written < target {
            let len = rng.random_range(1024..=256 * 1024);
            put_random(&db, busy[rng.random_range(0..busy.len())], len, &mut rng);
            written += len as u64;
            puts += 1;
            if rng.random_range(0..quiet_every) == 0 {
                let len = rng.random_range(1..=4096);
                put_random(&db, quiet[rng.random_range(0..quiet.len())], len, &mut rng);
            }
            if puts % 64 == 0 {
                peak = peak.max(write_ahead_logs(db.path()).1);
            }
        }

        // Flushes and log deletions run in the background, so give them time to finish.
        let deadline = Instant::now() + Duration::from_secs(60);
        let (logs, total) = loop {
            let (logs, total) = write_ahead_logs(db.path());
            if (!logs.contains(&pinned) && total <= cap + 256 * MIB) || Instant::now() > deadline {
                break (logs, total);
            }
            std::thread::sleep(Duration::from_millis(100));
        };

        let case = format!(
            "seed {seed}: busy {busy:?}, {} quiet families in the first log, a quiet write every ~{quiet_every} puts, \
             {} MiB written in {puts} puts",
            pinning.len(),
            written / MIB,
        );
        assert!(!logs.contains(&pinned), "log {pinned}, holding the quiet writes, outlived {} MiB of writes; {case}", written / MIB);
        assert!(total <= cap + 256 * MIB, "{} MiB of logs left after the writes; {case}", total / MIB);
        assert!(peak <= cap + 512 * MIB, "{} MiB of logs at the peak; {case}", peak / MIB);
    }
}

#[cfg(test)]
mod reuse_fuzz {
    use std::path::{Path, PathBuf};

    use rand::{seq::{IndexedRandom, SliceRandom}, Rng, RngExt, SeedableRng};
    use rand_chacha::ChaCha20Rng;
    use semver::Version;
    use zebra_chain::parameters::Network;

    use crate::{
        constants::{state_database_format_version_in_code, STATE_DATABASE_KIND},
        service::finalized_state::disk_db::DiskDb,
        Config,
    };

    const FAMILY: &str = "reuse_fuzz_rows";

    fn open_options() -> rocksdb::Options {
        let mut opts = rocksdb::Options::default();
        opts.create_if_missing(true);
        opts.create_missing_column_families(true);
        opts
    }

    fn write_db(path: &Path, rows: &[(Vec<u8>, Vec<u8>)]) {
        std::fs::create_dir_all(path).unwrap();
        let db = rocksdb::DB::open_cf(&open_options(), path, [FAMILY]).unwrap();
        let cf = db.cf_handle(FAMILY).unwrap();
        for (key, value) in rows {
            db.put_cf(&cf, key, value).unwrap();
        }
    }

    fn read_db(path: &Path) -> Vec<(Vec<u8>, Vec<u8>)> {
        let db = rocksdb::DB::open_cf_for_read_only(&rocksdb::Options::default(), path, [FAMILY], false).unwrap();
        let cf = db.cf_handle(FAMILY).unwrap();
        db.iterator_cf(&cf, rocksdb::IteratorMode::Start)
            .map(|row| row.unwrap())
            .map(|(key, value)| (key.to_vec(), value.to_vec()))
            .collect()
    }

    /// A node's first start on a release whose format is a reusable major upgrade moves the
    /// previous format's database into the new format's directory, keeping every row. It moves
    /// nothing when there is no previous database or the new one already holds one.
    ///
    /// Every run draws a fresh seed (set `CROSSLINK_FUZZ_SEED` to replay one): whether each
    /// database is there, the old one's rows and version, and whether the configured cache
    /// directory has `.` and `..` components. Windows hands back a canonical path as `\\?\C:\...`,
    /// which the move once gave RocksDB, which cannot open it, so the move never happened there.
    #[test]
    fn a_previous_format_database_moves_to_the_current_format_whole() {
        let _init_guard = zebra_test::init();
        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);

        // The move as it runs when the format in code is a reusable major upgrade, whether or not
        // this release's is.
        let current = state_database_format_version_in_code();
        let reusable = [current.major];
        let network = Network::Mainnet;
        let mut moved_cases = 0;
        for case in 0..24 {
            let temp = tempfile::tempdir().unwrap();
            let base = temp.path().to_owned();
            let cache_dir: PathBuf = match rng.random_range(0..2) {
                0 => base.clone(),
                _ => {
                    std::fs::create_dir_all(base.join("sub")).unwrap();
                    base.join(".").join("sub").join("..")
                }
            };
            let config = Config { cache_dir: cache_dir.clone(), ..Config::default() };
            let old_path = config.db_path(STATE_DATABASE_KIND, current.major - 1, &network);
            let new_path = config.db_path(STATE_DATABASE_KIND, current.major, &network);

            let old_version = Version::new(current.major - 1, rng.random_range(0..8), rng.random_range(0..3));
            let mut old_rows: Vec<(Vec<u8>, Vec<u8>)> = (0..rng.random_range(0..64))
                .map(|_| {
                    let key: Vec<u8> = (0..rng.random_range(1..=16)).map(|_| rng.random::<u8>()).collect();
                    let value: Vec<u8> = (0..rng.random_range(0..=256)).map(|_| rng.random::<u8>()).collect();
                    (key, value)
                })
                .collect();
            old_rows.sort();
            old_rows.dedup_by(|a, b| a.0 == b.0);
            let old_there = rng.random_bool(0.75);
            if old_there {
                write_db(&old_path, &old_rows);
                let version_path = config.version_file_path(STATE_DATABASE_KIND, current.major - 1, &network);
                std::fs::write(version_path, old_version.to_string()).unwrap();
            }
            let new_state = *["absent", "empty directory", "database"].choose(&mut rng).unwrap();
            let new_rows = vec![(b"new".to_vec(), b"database".to_vec())];
            match new_state {
                "empty directory" => std::fs::create_dir_all(&new_path).unwrap(),
                "database" => write_db(&new_path, &new_rows),
                _ => {}
            }

            let result = DiskDb::try_reusing_previous_db_after_major_upgrade(
                &reusable,
                &current,
                &config,
                STATE_DATABASE_KIND,
                &network,
            );

            let what = format!(
                "seed {seed} case {case}: cache {cache_dir:?}, old there {old_there} with {} rows at {old_version}, new {new_state}",
                old_rows.len()
            );
            if old_there && new_state != "database" {
                moved_cases += 1;
                assert_eq!(result.as_ref(), Some(&old_version), "the old database was not moved; {what}");
                assert!(!old_path.exists(), "the old database is still there; {what}");
                assert_eq!(read_db(&new_path), old_rows, "the moved database lost rows; {what}");
            } else {
                assert_eq!(result, None, "{what}");
                if old_there {
                    assert_eq!(read_db(&old_path), old_rows, "the old database changed; {what}");
                }
                if new_state == "database" {
                    assert_eq!(read_db(&new_path), new_rows, "the new database changed; {what}");
                }
            }
        }
        assert!(moved_cases > 0, "seed {seed}: no case moved a database");
    }
}

/// Check that held locks are told apart from other I/O errors, using the messages
/// RocksDB writes on each platform.
#[test]
fn lock_holder_matches_rocksdb_lock_messages() {
    use super::LockHolder;

    let _init_guard = zebra_test::init();

    let cases = [
        (
            "IO error: While lock file: /state/LOCK: Resource temporarily unavailable",
            Some(LockHolder::OtherProcess),
        ),
        (
            "IO error: While lock file: /state/LOCK: Permission denied",
            Some(LockHolder::OtherProcess),
        ),
        (
            "IO error: Failed to create lock file: C:\\state\\LOCK: The process cannot access \
             the file because it is being used by another process.\r\n",
            Some(LockHolder::OtherProcess),
        ),
        (
            "IO error: lock hold by current process, acquire time 1761209419 acquiring thread \
             139890000000000: /state/LOCK: No locks available",
            Some(LockHolder::ThisProcess),
        ),
        (
            "IO error: While lock file: /state/LOCK: No locks available",
            None,
        ),
        (
            "IO error: Failed to create lock file: C:\\state\\LOCK: Access is denied.\r\n",
            None,
        ),
        (
            "IO error: while open a file for lock: /state/LOCK: Is a directory",
            None,
        ),
        (
            "IO error: No space left on device: While appending to file: /state/000001.log",
            None,
        ),
    ];

    for (message, expected) in cases {
        assert_eq!(DiskDb::lock_holder(message), expected, "{message}");
    }
}

/// Check that real RocksDB open errors are classified by who holds the lock.
#[test]
fn open_errors_distinguish_lock_holders_from_io_errors() {
    use super::LockHolder;

    let _init_guard = zebra_test::init();

    let dir = tempfile::tempdir().expect("temporary directory is writable");
    let mut opts = rocksdb::Options::default();
    opts.create_if_missing(true);

    let db_path = dir.path().join("db");
    let _db = DB::open(&opts, &db_path).expect("new database opens in an empty directory");
    let lock_error = DB::open(&opts, &db_path)
        .expect_err("second open fails because the first instance holds the lock");
    let holder = DiskDb::lock_holder(lock_error.as_ref());

    if cfg!(windows) {
        // RocksDB on Windows has no per-process lock table, so a second open in this
        // process fails like an open in another process. The system message is
        // localized, so only English installations are classified as a held lock.
        assert!(
            lock_error.as_ref().contains("Failed to create lock file"),
            "{lock_error}"
        );
        assert!(
            matches!(holder, Some(LockHolder::OtherProcess) | None),
            "{lock_error}"
        );
    } else {
        assert_eq!(holder, Some(LockHolder::ThisProcess), "{lock_error}");
    }

    let blocked_path = dir.path().join("blocked");
    std::fs::create_dir_all(blocked_path.join("LOCK")).expect("temporary directory is writable");
    let io_error = DB::open(&opts, &blocked_path)
        .expect_err("open fails because the lock file path is a directory");
    assert_eq!(io_error.kind(), rocksdb::ErrorKind::IOError, "{io_error}");
    assert_eq!(DiskDb::lock_holder(io_error.as_ref()), None, "{io_error}");
}

/// Check that a read-only secondary removes its temporary directory once its last clone is
/// dropped, and leaves the primary database in place.
#[test]
fn read_only_secondary_removes_its_directory_on_drop() {
    use zebra_chain::parameters::Network;

    use crate::{
        constants::{state_database_format_version_in_code, STATE_DATABASE_KIND},
        Config,
    };

    let _init_guard = zebra_test::init();

    let cache_dir = tempfile::tempdir().expect("temporary directory is writable");
    let config = Config {
        cache_dir: cache_dir.path().to_path_buf(),
        ephemeral: false,
        ..Config::default()
    };
    let network = Network::Mainnet;
    let version = state_database_format_version_in_code();
    let open = |read_only| {
        DiskDb::new(
            &config,
            STATE_DATABASE_KIND,
            &version,
            &network,
            [],
            read_only,
        )
        .expect("database opens in a fresh cache directory")
    };

    let primary = open(false);
    let secondary = open(true);
    let secondary_path = secondary
        .secondary_dir
        .as_ref()
        .expect("read-only instances have a secondary directory")
        .path()
        .to_path_buf();
    assert!(secondary_path.exists());

    drop(secondary.clone());
    assert!(
        secondary_path.exists(),
        "dropping a clone must keep the secondary directory"
    );

    drop(secondary);
    assert!(
        !secondary_path.exists(),
        "secondary directory {secondary_path:?} was not removed"
    );
    assert!(
        primary.path().exists(),
        "dropping a secondary must keep the primary database"
    );
}

/// Check that `get_db_open_file_limit` splits the descriptors remaining after
/// `RESERVED_FILE_COUNT` and saturates safely on small or very large inputs.
#[test]
fn get_db_open_file_limit_handles_bounds_and_saturation() {
    let _init_guard = zebra_test::init();

    assert_eq!(DiskDb::get_db_open_file_limit(0), 0);
    assert_eq!(
        DiskDb::get_db_open_file_limit(DiskDb::RESERVED_FILE_COUNT - 1),
        0
    );
    assert_eq!(
        DiskDb::get_db_open_file_limit(DiskDb::RESERVED_FILE_COUNT),
        0
    );
    assert_eq!(
        DiskDb::get_db_open_file_limit(DiskDb::MIN_OPEN_FILE_LIMIT),
        (DiskDb::MIN_OPEN_FILE_LIMIT - DiskDb::RESERVED_FILE_COUNT) / 2
    );
    assert_eq!(
        DiskDb::get_db_open_file_limit(DiskDb::IDEAL_OPEN_FILE_LIMIT),
        8_168
    );
    assert_eq!(DiskDb::get_db_open_file_limit(65_536), 32_744);
    assert_eq!(
        DiskDb::get_db_open_file_limit(u64::MAX),
        (u64::MAX - DiskDb::RESERVED_FILE_COUNT) / 2
    );
}

/// Check that `IDEAL_OPEN_FILE_LIMIT` fits in `c_int`, leaves ample headroom for
/// RocksDB and network/RPC sockets, and serves as the overflow fallback for huge OS limits.
#[test]
fn ideal_open_file_limit_fits_c_int_with_headroom() {
    let _init_guard = zebra_test::init();

    const {
        assert!(DiskDb::IDEAL_OPEN_FILE_LIMIT >= 16_384);
        assert!(DiskDb::IDEAL_OPEN_FILE_LIMIT > DiskDb::MIN_OPEN_FILE_LIMIT);
    }

    let db_share = DiskDb::get_db_open_file_limit(DiskDb::IDEAL_OPEN_FILE_LIMIT);
    let socket_share = DiskDb::IDEAL_OPEN_FILE_LIMIT - DiskDb::RESERVED_FILE_COUNT - db_share;

    assert!(db_share >= 8_000);
    assert!(socket_share >= 8_000);

    let ideal_c_int: std::ffi::c_int = db_share
        .try_into()
        .expect("ideal DB open file limit fits in a c_int");
    let huge_db_limit: std::ffi::c_int = DiskDb::get_db_open_file_limit(u64::MAX)
        .try_into()
        .unwrap_or(ideal_c_int);

    assert_eq!(huge_db_limit, ideal_c_int);
}
