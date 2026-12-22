//! A failed observation cannot fail a node operation.

use std::fs::File;
use std::io::Write;
use std::sync::Mutex;

pub(crate) struct Lines(Option<Mutex<File>>);

impl Lines {
    pub(crate) fn open(key: &str, header: &str) -> Self {
        Self::open_with(key, header, std::fs::OpenOptions::new().write(true).create_new(true))
    }

    /// A capture with one header per process, in restart order.
    pub(crate) fn append(key: &str, header: &str) -> Self {
        Self::open_with(key, header, std::fs::OpenOptions::new().append(true).create(true))
    }

    fn open_with(key: &str, header: &str, options: &std::fs::OpenOptions) -> Self {
        let Some(path) = std::env::var_os(key) else {
            return Self(None);
        };
        match options.open(path).and_then(|mut file| {
            writeln!(file, "{header}")?;
            Ok(file)
        }) {
            Ok(file) => Self(Some(Mutex::new(file))),
            Err(error) => {
                tracing::warn!(key, %error, "cannot open trace");
                Self(None)
            }
        }
    }

    pub(crate) fn enabled(&self) -> bool {
        self.0.is_some()
    }

    pub(crate) fn record(&self, row: impl FnOnce() -> String) {
        if let Some(file) = &self.0 {
            let row = row();
            if let Err(error) = writeln!(file.lock().unwrap(), "{row}") {
                tracing::warn!(%error, "cannot record observation");
            }
        }
    }
}
