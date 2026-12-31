//! Opt-in block status reads. Pair with FORK_TRACE from the same node lifetime.
//! The query hashes reveal which blocks clients asked about.

use std::fs::File;
use std::io::{self, Write};
use std::sync::LazyLock;

use crate::queued_trace::QueuedTrace;
use crate::trace_writer::{Finish, Footer, QUEUED_ROWS, Writer};

fn open() -> io::Result<Option<QueuedTrace>> {
    let Some(path) = std::env::var_os("BLOCK_STATUS_TRACE") else {
        return Ok(None);
    };
    let mut file = File::create_new(path)?;
    writeln!(file, "BlockStatus 2")?;
    Ok(Some(QueuedTrace::new(
        Writer::start(file, QUEUED_ROWS, Footer::Count)?,
        "incomplete block status trace",
    )))
}

static TRACE: LazyLock<Option<QueuedTrace>> = LazyLock::new(|| match open() {
    Ok(trace) => trace,
    Err(error) => {
        tracing::warn!(%error, "cannot open block status trace");
        None
    }
});

/// Set up recording during node startup.
pub fn start() {
    LazyLock::force(&TRACE);
}

pub fn enabled() -> bool {
    TRACE.as_ref().is_some_and(QueuedTrace::active)
}

/// Record the actual answer and the marker used for that read.
pub fn observe<H: std::fmt::Display>(query: H, marker: Option<H>, answer: &impl std::fmt::Debug) {
    if let Some(trace) = TRACE.as_ref() {
        trace.record(|| {
            let marker = marker.map_or_else(|| "-".to_owned(), |hash| hash.to_string());
            format!("{query} {marker} {answer:?}")
        });
    }
}

/// Cut off status observations and drain the admitted rows before replay.
pub fn seal() -> Option<Finish> {
    TRACE.as_ref()?.seal()
}
