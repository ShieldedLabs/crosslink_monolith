//! Opt-in observations of the stake source used after a BFT decision.
//! Block rows capture active bonds and lockboxes before aggregation. Decision rows
//! capture the lookup, VR1 stakes, slash-fork schedule and eligible members before the cap.
//! Member identities are one-way digests of public keys, never the keys themselves.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::{LazyLock, Mutex};

static TRACE: LazyLock<Option<Mutex<File>>> = LazyLock::new(|| {
    let path = std::env::var_os("BFT_ROSTER_TRACE")?;
    match OpenOptions::new().create(true).append(true).open(path).and_then(|mut file| {
        writeln!(file, "BftRoster 3")?;
        Ok(file)
    }) {
        Ok(file) => Some(Mutex::new(file)),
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
    if let Some(file) = TRACE.as_ref() {
        if let Err(error) = writeln!(file.lock().unwrap(), "{}", row()) {
            tracing::error!(%error, "cannot write BFT roster trace");
        }
    }
}
