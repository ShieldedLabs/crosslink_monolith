//! Opt-in observations of the stake source used after a BFT decision.
//! Block rows capture active bonds and finalizer rewards before aggregation. Decision rows
//! capture the lookup, VR1 stakes, slash-fork schedule and the ranked and active rosters.
//! Live rows record Tenderlink's installed members after attachment.
//! Member identities are one-way digests of public keys, never the keys themselves.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::{LazyLock, Mutex};

struct Trace {
    file: File,
    live: Option<(u64, u64, [u8; 32])>,
}

static TRACE: LazyLock<Option<Mutex<Trace>>> = LazyLock::new(|| {
    let path = std::env::var_os("BFT_ROSTER_TRACE")?;
    match OpenOptions::new().create(true).append(true).open(path).and_then(|mut file| {
        writeln!(file, "BftRoster 4")?;
        Ok(file)
    }) {
        Ok(file) => Some(Mutex::new(Trace { file, live: None })),
        Err(error) => {
            tracing::error!(%error, "cannot open BFT roster trace");
            None
        }
    }
});

pub fn enabled() -> bool {
    TRACE.is_some()
}

pub fn record(row: impl FnOnce() -> String) {
    write(None, row);
}

/// Sample every change of height, round or engine configuration, plus the first
/// observation after a block or decision. Idle status polling adds no duplicate rows.
pub fn live(height: u64, round: u64, config: [u8; 32], members: impl FnOnce() -> String) {
    write(Some((height, round, config)), || format!("Live {height} {round} {}", members()));
}

fn write(live: Option<(u64, u64, [u8; 32])>, row: impl FnOnce() -> String) {
    if let Some(trace) = TRACE.as_ref() {
        let mut trace = trace.lock().unwrap();
        if live.is_some() && trace.live == live {
            return;
        }
        if let Err(error) = writeln!(trace.file, "{}", row()) {
            tracing::error!(%error, "cannot write BFT roster trace");
        } else {
            trace.live = live;
        }
    }
}
