//! Opt-in observations for one Tenderlink signer. Never include keys or signature bytes.
use super::lines::Lines;
use std::sync::LazyLock;

static TRACE: LazyLock<Lines> = LazyLock::new(|| Lines::open("SIGNING_TRACE", "Signing 3"));

/// Record a checkpoint or signer boundary only when a trace was requested.
pub fn record(row: impl FnOnce() -> String) {
    TRACE.record(row);
}
