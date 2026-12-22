//! Public block identities and certificate commitments. A fresh capture
//! may span process restarts. Neither signatures nor keys are logged.

use super::lines::Lines;
use std::sync::LazyLock;

static TRACE: LazyLock<Lines> = LazyLock::new(|| Lines::append("CITATION_TRACE", "Citation 1"));

static HISTORY: LazyLock<Lines> =
    LazyLock::new(|| Lines::append("FP_HISTORY_TRACE", "PointerHistory 1"));

/// Record an accepted opening, a decided TFC, or a restored frontier (#418).
/// Formatting the row and hashing signers are both gated by the environment.
pub fn history(row: impl FnOnce() -> String) {
    HISTORY.record(row);
}

/// The subsystem that requested an exact citation.
#[derive(Debug)]
pub enum Lookup {
    /// Choosing a candidate for the local finalized tip.
    Finality,
    /// Checking a withdrawal against its own parent.
    Withdrawal,
}

/// Whether the block-citation trace is active.
pub fn enabled() -> bool {
    TRACE.enabled()
}

/// Record one observation if the citation trace is active.
pub fn record(row: impl FnOnce() -> String) {
    TRACE.record(row);
}
