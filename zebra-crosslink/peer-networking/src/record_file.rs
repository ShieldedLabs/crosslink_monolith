//! Single-writer local checkpoint for the experimental record policy.
//! The operator supplies a private directory and current seed configuration.
//! Loading a checkpoint grants no live authentication or seed authority.
use crate::records::{Config, Identity, Record, Records, Snapshot};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn check_endpoint(record: &Record) -> io::Result<()> {
    let ip = match record.endpoint.ip() {
        std::net::IpAddr::V4(a) => a.to_ipv6_mapped(),
        std::net::IpAddr::V6(a) => a,
    };
    let group = tenderlink::transport::address_group(ip).map(|g| g as u64);
    if record.public_address_group != group || record.endpoint.port() == 0 {
        return Err(invalid("endpoint and address group disagree"));
    }
    Ok(())
}

/// Write in the destination directory and atomically replace only after sync.
/// No live session, seed list or interval of good behavior is saved.
pub fn save(path: &Path, records: &Records, now: u64) -> io::Result<()> {
    let snapshot = records.snapshot(now);
    let mut file = tempfile::NamedTempFile::new_in(parent(path))?;
    writeln!(file, "peer-records-v1 {}", snapshot.records.len())?;
    for mut record in snapshot.records {
        check_endpoint(&record)?;
        record.last_success = record.last_success.min(now);
        serde_json::to_writer(&mut file, &record)?;
        file.write_all(b"\n")?;
    }
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    #[cfg(unix)]
    File::open(parent(path))?.sync_all()?;
    Ok(())
}

/// Reject truncated, oversized or malformed files as a unit. Counts are
/// checked before allocation. The file is local trusted state, not wire input.
/// A success after `now` counts as one at `now`: a connected peer's is seconds old when the node
/// stops, so a clock a little behind at the next start must not cost the node every record. Nor must
/// a penalty at its cap, which then ends later than a penalty given at `now` can.
pub fn load(path: &Path, config: Config, seeds: &[Identity], now: u64) -> io::Result<Records> {
    config.validate().map_err(invalid)?;
    let mut file = BufReader::new(File::open(path)?);
    let mut line = String::new();
    file.by_ref().take(64).read_line(&mut line)?;
    let count: usize = line
        .strip_prefix("peer-records-v1 ")
        .and_then(|s| s.strip_suffix('\n'))
        .and_then(|s| s.parse().ok())
        .filter(|&n| n <= config.max_records)
        .ok_or_else(|| invalid("invalid checkpoint header"))?;
    // A JSON source is 32 byte values with punctuation. Bound each line
    // independently so a bogus vector cannot consume the entire file budget.
    let bound = (config.max_sources as u64)
        .checked_mul(132)
        .and_then(|n| n.checked_add(1024))
        .ok_or_else(|| invalid("source limit"))?;
    let mut records = Vec::new();
    for _ in 0..count {
        line.clear();
        file.by_ref().take(bound).read_line(&mut line)?;
        if !line.ends_with('\n') {
            return Err(invalid("incomplete or oversized record"));
        }
        let mut record: Record = serde_json::from_str(&line)?;
        check_endpoint(&record)?;
        record.last_success = record.last_success.min(now);
        record.penalty_until = record.penalty_until.min(now.saturating_add(config.penalty_cap));
        if record.recent_sources.len() > config.max_sources {
            return Err(invalid("too many discovery sources"));
        }
        records.push(record);
    }
    if !file.fill_buf()?.is_empty() {
        return Err(invalid("trailing checkpoint data"));
    }
    let mut state = Records::restore(
        config,
        Snapshot {
            version: 1,
            records,
            seeds: vec![],
        },
        now,
    )
    .map_err(invalid)?;
    state.set_seeds(seeds.iter().copied()).map_err(invalid)?;
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_capacity_empty_seed_restart_retains_bounded_history_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("peers");
        let config = Config::default();
        assert_eq!(config.max_records, 4096);
        let mut peers = Records::new(config.clone()).unwrap();
        peers.set_seeds([]).unwrap();
        let endpoint = "45.1.1.1:1729".parse().unwrap();
        let group = tenderlink::transport::address_group("::ffff:45.1.1.1".parse().unwrap())
            .map(|g| g as u64);
        for n in 0u32..4097 {
            let mut key = [0; 32];
            key[..4].copy_from_slice(&n.to_le_bytes());
            peers.authenticated_success(key, [7; 32], endpoint, group, 10);
        }
        let snapshot = peers.snapshot(10);
        assert_eq!(snapshot.records.len(), 4096);
        assert!(snapshot.seeds.is_empty());
        save(&path, &peers, 10).unwrap();
        let restored = load(&path, config.clone(), &[], 11).unwrap();
        assert_eq!(restored.snapshot(11).records.len(), 4096);
        assert!(restored.snapshot(11).records.iter().all(|r| r.good_since.is_none()));
        assert!(load(&path, config.clone(), &[], 10 + config.retention)
            .unwrap().snapshot(10 + config.retention).records.is_empty());
    }

    /// The last success of a peer seen at second 100, after a save at second `saved` and a load at
    /// second `loaded`.
    fn last_success_after_a_restart(saved: u64, loaded: u64) -> u64 {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("peers");
        let mut peers = Records::new(Config::default()).unwrap();
        let group = tenderlink::transport::address_group("::ffff:45.1.1.1".parse().unwrap()).map(|g| g as u64);
        peers.authenticated_success([1; 32], [7; 32], "45.1.1.1:1729".parse().unwrap(), group, 100);
        save(&path, &peers, saved).unwrap();
        load(&path, Config::default(), &[], loaded).unwrap().get(&[1; 32]).unwrap().last_success
    }

    #[test]
    fn a_clock_that_is_behind_keeps_the_records() {
        assert_eq!(last_success_after_a_restart(100, 95), 95);
        assert_eq!(last_success_after_a_restart(95, 100), 95);
    }

    #[test]
    fn a_clock_that_is_behind_keeps_the_records_control() {
        assert_eq!(last_success_after_a_restart(100, 105), 100);
    }

    /// When the penalty of a peer that misbehaved `times` times at second 100 ends, after a restart
    /// at second `loaded`.
    fn penalty_after_a_restart(times: u32, loaded: u64) -> u64 {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("peers");
        let mut peers = Records::new(Config::default()).unwrap();
        let group = tenderlink::transport::address_group("::ffff:45.1.1.1".parse().unwrap()).map(|g| g as u64);
        peers.authenticated_success([1; 32], [7; 32], "45.1.1.1:1729".parse().unwrap(), group, 50);
        for _ in 0..times {
            assert!(peers.verified_authenticated_misconduct(&[1; 32], 100));
        }
        save(&path, &peers, 100).unwrap();
        load(&path, Config::default(), &[], loaded).unwrap().get(&[1; 32]).unwrap().penalty_until
    }

    #[test]
    fn a_clock_that_is_behind_keeps_a_capped_penalty() {
        let cap = Config::default().penalty_cap;
        assert_eq!(penalty_after_a_restart(20, 95), 95 + cap);
    }

    #[test]
    fn a_clock_that_is_behind_keeps_a_capped_penalty_control() {
        let cap = Config::default().penalty_cap;
        assert_eq!(penalty_after_a_restart(20, 105), 100 + cap);
        assert_eq!(penalty_after_a_restart(1, 95), penalty_after_a_restart(1, 105));
    }

    #[test]
    fn restart_preserves_provenance_without_authorizing_a_session() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("peers");
        let mut peers = Records::new(Config::default()).unwrap();
        let addr = "45.7.2.1:1729".parse().unwrap();
        let group = tenderlink::transport::address_group("::ffff:45.7.2.1".parse().unwrap())
            .map(|g| g as u64);
        peers.set_seeds([[9; 32]]).unwrap();
        peers.authenticated_success([1; 32], [2; 32], addr, group, 10);
        peers.gossip_source(&[1; 32], [3; 32]);
        assert!(peers.verified_authenticated_misconduct(&[1; 32], 11));
        save(&path, &peers, 11).unwrap();
        // Reject an inconsistent replacement without losing the previous checkpoint.
        let mut invalid = peers.clone();
        invalid.authenticated_success([1; 32], [2; 32], addr, None, 12);
        assert!(save(&path, &invalid, 12).is_err());
        let recovered = load(&path, Config::default(), &[[8; 32]], 12).unwrap();
        assert_eq!(recovered.get(&[1; 32]), peers.get(&[1; 32]));
        assert!(recovered.candidates(610, true).is_empty());
        assert_eq!(recovered.candidates(611, false), vec![[1; 32]]);
        assert_eq!(recovered.snapshot(12).seeds, vec![[8; 32]]);
        let now_seed = load(&path, Config::default(), &[[1; 32]], 12).unwrap();
        assert!(now_seed.get(&[1; 32]).is_none());
        save(&path, &recovered, 10 + 30 * 86400).unwrap();
        let empty = load(&path, Config::default(), &[], 10 + 30 * 86400).unwrap();
        assert!(empty.snapshot(10 + 30 * 86400).records.is_empty());
    }

    #[test]
    fn incomplete_overlong_and_trailing_files_never_restore() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("peers");
        for bad in [
            "",
            "peer-records-v1 1\n",
            "peer-records-v1 4097\n",
            "peer-records-v1 0\nextra",
            "peer-records-v1 1\n{}",
            "peer-records-v2 0\n",
            &format!("peer-records-v1 1\n{}\n", " ".repeat(4096)),
        ] {
            std::fs::write(&path, bad).unwrap();
            assert!(load(&path, Config::default(), &[], 3).is_err());
        }
    }
}

/// A single disk worker with at most one owned checkpoint in flight.
/// Scheduling checks occupancy before cloning and never waits for disk I/O.
pub struct CheckpointWriter {
    sender: Option<std::sync::mpsc::SyncSender<(Records, u64)>>,
    busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    error: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl CheckpointWriter {
    /// Start a worker for one operator-controlled local checkpoint path.
    pub fn new(path: std::path::PathBuf) -> io::Result<Self> {
        let (sender, receiver) = std::sync::mpsc::sync_channel::<(Records, u64)>(1);
        let busy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let error = std::sync::Arc::new(std::sync::Mutex::new(None));
        let worker_busy = busy.clone();
        let worker_error = error.clone();
        let worker = std::thread::Builder::new()
            .name("peer-record-checkpoint".into())
            .spawn(move || {
                while let Ok((records, now)) = receiver.recv() {
                    if let Err(failure) = save(&path, &records, now) {
                        *worker_error.lock().unwrap() = Some(failure.to_string());
                    }
                    worker_busy.store(false, std::sync::atomic::Ordering::Release);
                }
            })?;
        Ok(Self {
            sender: Some(sender),
            busy,
            error,
            worker: Some(worker),
        })
    }

    /// Submit one bounded snapshot, returning false while occupied or disabled.
    /// The caller keeps its dirty flag when false so the newest state is retried.
    pub fn schedule(&self, manager: &crate::PeerManager, now: u64) -> io::Result<bool> {
        if let Some(error) = self.error.lock().unwrap().take() {
            return Err(io::Error::other(error));
        }
        if self
            .busy
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            )
            .is_err()
        {
            return Ok(false);
        }
        let Some(records) = manager.checkpoint_records() else {
            self.busy.store(false, std::sync::atomic::Ordering::Release);
            return Ok(false);
        };
        match self
            .sender
            .as_ref()
            .expect("writer is alive")
            .try_send((records, now))
        {
            Ok(()) => Ok(true),
            Err(error) => {
                self.busy.store(false, std::sync::atomic::Ordering::Release);
                Err(io::Error::other(error.to_string()))
            }
        }
    }
}

impl Drop for CheckpointWriter {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod writer_tests {
    use super::*;
    use tenderlink::stp::STPAddress;

    fn manager() -> crate::PeerManager {
        let address = STPAddress {
            ip: std::net::Ipv6Addr::LOCALHOST,
            port: 1234,
            magic1: crate::CRYPTO_MAGIC,
            key: vec![1; 32],
        };
        crate::PeerManager::new(address, vec![], 1)
    }

    #[test]
    fn writer_drains_on_drop_and_does_not_clone_when_busy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("peers");
        let writer = CheckpointWriter::new(path.clone()).unwrap();
        let mut manager = manager();
        assert!(!writer.schedule(&manager, 10).unwrap());
        manager
            .enable_memory_records(Config::default(), 10)
            .unwrap();
        writer
            .busy
            .store(true, std::sync::atomic::Ordering::Release);
        assert!(!writer.schedule(&manager, 10).unwrap());
        writer
            .busy
            .store(false, std::sync::atomic::Ordering::Release);
        assert!(writer.schedule(&manager, 10).unwrap());
        drop(writer);
        assert!(load(&path, Config::default(), &[], 10)
            .unwrap()
            .candidates(10, true)
            .is_empty());
    }
}
