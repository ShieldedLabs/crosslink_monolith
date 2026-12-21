//! Runtime-gated Tenderlink height, round and online timer observations.

use super::lines::Lines;
use std::sync::LazyLock;

static TRACE: LazyLock<Lines> = LazyLock::new(|| Lines::open("ROUND_TRACE", "Round 1"));

/// Skip snapshots unless the process has an active recorder.
pub fn enabled() -> bool {
    TRACE.enabled()
}

/// Build the record on demand without retaining a reference to the engine.
pub fn record(row: impl FnOnce() -> String) {
    TRACE.record(row);
}
