//! Ordered validation verdicts and publications for one node lifetime.
//! The caller supplies public block identities only. Never reuse a capture.

use std::fs::File;
use std::io::Write;
use std::sync::{LazyLock, Mutex};

static TRACE: LazyLock<Option<Mutex<File>>> = LazyLock::new(|| {
    let path = std::env::var_os("ANCESTRY_TRACE")?;
    match File::create_new(path).and_then(|mut file| {
        writeln!(file, "Ancestry 1")?;
        Ok(file)
    }) {
        Ok(file) => Some(Mutex::new(file)),
        Err(error) => {
            tracing::error!(%error, "cannot open ancestry trace");
            None
        }
    }
});

pub fn enabled() -> bool {
    TRACE.is_some()
}

pub fn record(row: impl FnOnce() -> String) {
    if let Some(file) = TRACE.as_ref() {
        let line = row();
        if let Err(error) = writeln!(file.lock().unwrap(), "{line}") {
            tracing::error!(%error, "cannot write ancestry trace");
        }
    }
}
