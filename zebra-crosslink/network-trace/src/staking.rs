//! Opt-in observations of contextual staking validation and issuance, keyed by PoW block.
//! The file includes transaction hashes and balances. Identities are digests, never keys.

use super::lines::Lines;
use std::sync::LazyLock;

static TRACE: LazyLock<Lines> = LazyLock::new(|| Lines::open("STAKING_TRACE", "Staking 1"));

/// Build an observation only while tracing is enabled.
pub fn record(row: impl FnOnce() -> String) {
    TRACE.record(row);
}
