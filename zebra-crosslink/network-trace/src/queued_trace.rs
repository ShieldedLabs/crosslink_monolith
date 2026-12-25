//! Assign local ordinals while admitting rows to a bounded trace writer.

use std::io;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

use crate::trace_writer::{Finish, MAX_ROW_BYTES, Writer};

struct Rows {
    writer: Writer,
    sequence: u64,
}

pub(crate) struct QueuedTrace {
    failure_message: &'static str,
    active: AtomicBool,
    trace: Mutex<Option<Rows>>,
}

impl QueuedTrace {
    pub(crate) fn new(writer: Writer, failure_message: &'static str) -> Self {
        let trace = Rows {
            writer,
            sequence: 0,
        };
        Self {
            failure_message,
            active: AtomicBool::new(true),
            trace: Mutex::new(Some(trace)),
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub(crate) fn record(&self, row: impl FnOnce() -> String) {
        if !self.active() {
            return;
        }
        // Never acquire application locks while holding the trace lock.
        let row = row();
        let mut guard = self.trace.lock().unwrap();
        let Some(trace) = guard.as_mut() else { return };
        trace.sequence += 1;
        let mut line = format!("{} ", trace.sequence);
        let result = if row.len() > MAX_ROW_BYTES - line.len() - 1 {
            Err(io::Error::other("trace row exceeds size limit"))
        } else {
            line.push_str(&row);
            line.push('\n');
            trace.writer.enqueue(line.into_bytes())
        };
        if let Err(error) = result {
            self.active.store(false, Ordering::Release);
            guard.take();
            drop(guard);
            tracing::warn!(%error, "{}", self.failure_message);
        }
    }

    pub(crate) fn seal(&self) -> Option<Finish> {
        let mut guard = self.trace.lock().unwrap();
        let trace = guard.take()?;
        self.active.store(false, Ordering::Release);
        drop(guard);
        trace.writer.seal()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trace_writer::Footer;

    #[test]
    fn closed_feedback_skips_payloads() -> io::Result<()> {
        for oversized in [false, true] {
            let capture = QueuedTrace::new(
                Writer::start(io::sink(), 1, Footer::Ordinal)?,
                "trace unavailable",
            );
            if oversized {
                capture.record(|| "x".repeat(MAX_ROW_BYTES));
                assert!(capture.seal().is_none());
            } else {
                capture.seal().expect("active feedback").wait()?;
            }
            capture.record(|| panic!("closed capture evaluated a payload"));
        }
        Ok(())
    }
}
