//! Opt-in observations of one node's finality marker across successive processes.
//! Use a fresh FIN_TRACE path for each database. A Load starts a new process.

use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    sync::{LazyLock, Mutex},
};

/// Boundary that the writer just crossed.
#[derive(Clone, Copy, Debug)]
pub enum Event {
    /// Database read at startup, including an empty row.
    Load,
    /// RocksDB completed a synchronous marker write.
    Synced,
    /// RocksDB returned an error.
    Failed,
    /// The marker available to synchronous readers.
    Cache,
    /// The marker available to watch subscribers.
    Notify,
}

struct Recorder {
    file: File,
    sequence: u64,
}

impl Recorder {
    fn record(
        &mut self,
        event: Event,
        marker: Option<(u32, impl std::fmt::Display)>,
    ) -> io::Result<()> {
        self.sequence += 1;
        let value = match marker {
            Some((height, hash)) => format!("{height}:{hash}"),
            None => "-".to_owned(),
        };
        let row = format!("{} {event:?} {value}\n", self.sequence);
        self.file.write_all(row.as_bytes())
    }
}

static TRACE: LazyLock<Option<Mutex<Recorder>>> = LazyLock::new(|| {
    let path = std::env::var_os("FIN_TRACE")?;
    match OpenOptions::new().create(true).append(true).open(path) {
        Ok(file) => Some(Mutex::new(Recorder { file, sequence: 0 })),
        Err(error) => {
            tracing::warn!(%error, "cannot open finality trace");
            None
        }
    }
});

/// Sample the actual marker only when tracing is enabled. Trace I/O cannot fail a state write.
pub fn observe<H: std::fmt::Display>(event: Event, read: impl FnOnce() -> Option<(u32, H)>) {
    if let Some(trace) = TRACE.as_ref() {
        if let Err(error) = trace.lock().unwrap().record(event, read()) {
            tracing::warn!(%error, "cannot record finality marker");
        }
    }
}
