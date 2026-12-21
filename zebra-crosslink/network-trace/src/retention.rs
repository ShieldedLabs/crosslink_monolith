//! Opt-in Tenderlink allocations, physical slots and live references.
//! Record metadata and verification results without block or signature bytes.
use super::lines::Lines;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    LazyLock,
};

static TRACE: LazyLock<Lines> = LazyLock::new(|| Lines::open("RETENTION_TRACE", "Retention 3"));

/// Capture one serial engine at a time. A gap invalidates the replay.
pub fn record(row: impl FnOnce() -> String) {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    TRACE.record(|| format!("{} {}", SEQUENCE.fetch_add(1, Ordering::Relaxed), row()));
}
