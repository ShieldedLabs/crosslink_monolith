//! Opt-in observations of transaction inclusion, status reads and test RPC results.
//! This file reveals which block and transaction hashes the client requested.

use super::lines::Lines;
use std::fmt::Display;
use std::sync::LazyLock;

static TRACE: LazyLock<Lines> = LazyLock::new(|| Lines::open("WALLET_TRACE", "Wallet 1"));

/// Keep transaction IDs for a commit only while capturing the wallet trace.
pub fn enabled() -> bool {
    TRACE.enabled()
}

/// Record one publication, service read or in-process wallet RPC result.
pub fn record(row: impl FnOnce() -> String) {
    TRACE.record(row);
}

/// Use the exact hash and height that the reader sampled.
pub fn point(value: Option<(u32, impl Display)>) -> String {
    value.map_or_else(|| "-".into(), |(height, hash)| format!("{height}:{hash}"))
}
