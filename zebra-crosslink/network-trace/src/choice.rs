//! Runtime-gated Tenderlink decisions, voting intents and host authorizations.
//! Encode public value hashes and signer positions. No keys, signatures or bodies.

use super::{lines::Lines, tally::Ballot};
use std::{fmt::Write, sync::LazyLock};

static TRACE: LazyLock<Lines> = LazyLock::new(|| Lines::open("CHOICE_TRACE", "Choice 2"));

/// Avoid copying consensus state when no trace has been requested.
pub fn enabled() -> bool {
    TRACE.enabled()
}

/// Materialize the row only for an active recorder.
pub fn record(row: impl FnOnce() -> String) {
    TRACE.record(row);
}

/// A dash denotes absence. Zero is a real height, round or signer index.
pub fn number<T: ToString>(n: Option<T>) -> String {
    n.map_or_else(|| "-".into(), |n| n.to_string())
}

/// Public value IDs retain equality across different heights, steps and processes.
pub fn value(id: Option<[u8; 32]>) -> String {
    let Some(id) = id else { return "-".into() };
    let mut s = String::with_capacity(64);
    for b in id {
        write!(s, "{b:02x}").expect("writing to a string");
    }
    s
}

/// An absent vote and a vote for nil have different encodings.
pub fn vote((h, r, phase, i, v): Ballot) -> String {
    format!("{h}:{r}:{phase}:{i}:{}", value(v))
}

/// Sequence of counted or certified votes in storage order.
pub fn votes(rows: impl Iterator<Item = Ballot>) -> String {
    let items = rows.map(vote).collect::<Vec<_>>();
    if items.is_empty() {
        "-".into()
    } else {
        items.join(",")
    }
}
