//! A single bounded host-local snapshot. A slow filesystem can skip reports
//! without blocking service. No listener, telemetry labels or per-peer logs.
use std::{
    io::{self, Write},
    sync::mpsc::{sync_channel, SyncSender},
    thread::JoinHandle,
};

pub(super) struct Writer {
    tx: Option<SyncSender<String>>,
    worker: Option<JoinHandle<()>>,
    directory: tempfile::TempDir,
}

impl Writer {
    pub(super) fn start(enabled: bool) -> io::Result<Option<Self>> {
        if !enabled {
            return Ok(None);
        }
        let directory = tempfile::Builder::new()
            .prefix("zebra-public-peers-")
            .tempdir()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700))?;
        }
        let path = directory.path().to_owned();
        let (tx, rx) = sync_channel::<String>(1);
        let worker = std::thread::Builder::new()
            .name("local-peer-report".into())
            .spawn(move || {
                while let Ok(report) = rx.recv() {
                    let result = (|| -> io::Result<()> {
                        let mut file = tempfile::NamedTempFile::new_in(&path)?;
                        file.write_all(report.as_bytes())?;
                        file.persist(path.join("sessions.txt"))?;
                        Ok(())
                    })();
                    if let Err(error) = result {
                        tracing::warn!(%error, "Local peer snapshot unavailable");
                    }
                }
            })?;
        let writer = Self {
            tx: Some(tx),
            worker: Some(worker),
            directory,
        };
        tracing::info!(directory = %writer.directory.path().display(), "Private peer snapshots enabled");
        Ok(Some(writer))
    }

    pub(super) fn submit(&self, report: String) {
        let _ = self.tx.as_ref().expect("active writer").try_send(report);
    }

    fn drain(&mut self) {
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.drain();
    }
}

#[test]
fn opt_in_snapshot_is_local_private_and_removed_at_shutdown() {
    assert!(Writer::start(false).unwrap().is_none());
    let mut writer = Writer::start(true).unwrap().unwrap();
    let path = writer.directory.path().join("sessions.txt");
    writer.submit("one snapshot".into());
    writer.drain();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one snapshot");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
        assert_eq!(
            writer
                .directory
                .path()
                .metadata()
                .unwrap()
                .permissions()
                .mode()
                & 0o077,
            0
        );
    }
    drop(writer);
    assert!(!path.exists());
}
