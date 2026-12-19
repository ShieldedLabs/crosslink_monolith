//! Opt-in block status reads. Pair with FORK_TRACE from the same node lifetime.
//! The query hashes reveal which blocks clients asked about.

use std::fs::File;
use std::io::Write;
use std::sync::{LazyLock, Mutex};

struct Recorder {
    file: File,
    sequence: u64,
}

static TRACE: LazyLock<Option<Mutex<Recorder>>> = LazyLock::new(|| {
    let path = std::env::var_os("BLOCK_STATUS_TRACE")?;
    match File::create_new(path).and_then(|mut file| {
        writeln!(file, "BlockStatus 1")?;
        Ok(file)
    }) {
        Ok(file) => Some(Mutex::new(Recorder { file, sequence: 0 })),
        Err(error) => {
            tracing::warn!(%error, "cannot open block status trace");
            None
        }
    }
});

pub fn enabled() -> bool {
    TRACE.is_some()
}

/// Record the actual answer and the marker used for that read.
pub fn observe<H: std::fmt::Display>(query: H, marker: Option<H>, answer: &impl std::fmt::Debug) {
    if let Some(trace) = TRACE.as_ref() {
        let marker = marker.map_or_else(|| "-".to_owned(), |hash| hash.to_string());
        let mut trace = trace.lock().unwrap();
        trace.sequence += 1;
        let sequence = trace.sequence;
        if let Err(error) = writeln!(trace.file, "{sequence} {query} {marker} {answer:?}") {
            tracing::warn!(%error, "cannot record block status");
        }
    }
}
