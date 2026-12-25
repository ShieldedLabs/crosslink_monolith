//! One ordered PoW/BFT history. Each process appends its own header and Boot row.
//! Bond locations are (height, transaction index) on the observed snapshot branch.

use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::sync::{
    LazyLock, Mutex,
    atomic::{AtomicBool, Ordering},
};

use crate::trace_writer::{Finish, Footer, MAX_ROW_BYTES, QUEUED_ROWS, Writer};

pub type Locations = Vec<(u32, usize)>;

pub enum Event<H> {
    Boot,
    Commit(H, H, Option<H>, Locations),
    Decision,
    /// After Boot, a missing snapshot became available for this stored TFC.
    Replay(H),
    /// Snapshot considered by the host and snapshot in its actual response.
    Proposal(Option<H>, Option<H>),
    Need(H),
    Conflict(H),
}

pub struct State<H> {
    pub best: H,
    pub fin: Option<H>,
    pub snapshot: Option<H>,
    pub held: bool,
    pub aggregate: bool,
    pub bonds: Locations,
    pub queued: bool,
    pub dropped: bool,
    pub suspended: bool,
    pub task: bool,
    pub record: Option<H>,
    /// TFC identity of the first unresolved decision during recovery.
    pub pending: Option<H>,
}

/// A single append stream orders the writer and the Tenderlink runtime. Restore
/// can close participation before the writer records the new process's Boot.
static CAPTURE: LazyLock<io::Result<Option<Mutex<File>>>> = LazyLock::new(|| {
    let Some(path) = std::env::var_os("BFT_FINALITY_TRACE") else {
        return Ok(None);
    };
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    Ok(Some(Mutex::new(file)))
});

// One sequence per node process. The ordinal orders local observations only.
// Cross-node causality must come from an actual shared decision or block.
struct Feedback {
    writer: Writer,
    sequence: u64,
}

impl Feedback {
    fn from_env() -> io::Result<Option<Self>> {
        let Some(path) = std::env::var_os("BFT_FEEDBACK_TRACE") else {
            return Ok(None);
        };
        let node = std::env::var("BFT_FEEDBACK_NODE").map_err(io::Error::other)?;
        if node.is_empty() || !node.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(io::Error::other("invalid feedback node label"));
        }
        let mut file = File::create_new(path)?;
        writeln!(file, "Feedback 1 {node}")?;
        Ok(Some(Self {
            writer: Writer::start(file, QUEUED_ROWS, Footer::Ordinal)?,
            sequence: 0,
        }))
    }
}

struct FeedbackCapture {
    active: AtomicBool,
    trace: Mutex<Option<Feedback>>,
}

impl FeedbackCapture {
    fn new(trace: Feedback) -> Self {
        Self {
            active: AtomicBool::new(true),
            trace: Mutex::new(Some(trace)),
        }
    }

    fn record(&self, row: impl FnOnce() -> String) {
        if !self.active.load(Ordering::Acquire) {
            return;
        }
        // Never acquire application locks while holding the trace lock.
        let row = row();
        let mut guard = self.trace.lock().unwrap();
        let Some(trace) = guard.as_mut() else { return };
        trace.sequence += 1;
        let mut line = format!("{} ", trace.sequence);
        let result = if row.len() > MAX_ROW_BYTES - line.len() - 1 {
            Err(io::Error::other("branch feedback row exceeds size limit"))
        } else {
            line.push_str(&row);
            line.push('\n');
            trace.writer.enqueue(line.into_bytes())
        };
        if let Err(error) = result {
            self.active.store(false, Ordering::Release);
            guard.take();
            drop(guard);
            tracing::warn!(%error, "incomplete branch feedback trace");
        }
    }

    fn seal(&self) -> Option<Finish> {
        let mut guard = self.trace.lock().unwrap();
        let trace = guard.take()?;
        self.active.store(false, Ordering::Release);
        drop(guard);
        trace.writer.seal()
    }
}

static FEEDBACK: LazyLock<Option<FeedbackCapture>> = LazyLock::new(|| match Feedback::from_env() {
    Ok(feedback) => feedback.map(FeedbackCapture::new),
    Err(error) => {
        tracing::warn!(%error, "cannot start branch feedback trace");
        None
    }
});

/// Whether this process has a writable branch feedback trace.
pub fn feedback_enabled() -> bool {
    FEEDBACK
        .as_ref()
        .is_some_and(|capture| capture.active.load(Ordering::Acquire))
}

/// Append one local observation, evaluating its payload only for an active capture.
pub fn feedback(row: impl FnOnce() -> String) {
    if let Some(capture) = &*FEEDBACK {
        capture.record(row);
    }
}

/// Cut off branch feedback and let its file writer finish the admitted rows.
pub fn seal_feedback() -> Option<Finish> {
    FEEDBACK.as_ref()?.seal()
}

#[cfg(test)]
mod feedback_tests {
    use super::*;

    #[test]
    fn closed_feedback_skips_payloads() -> io::Result<()> {
        for oversized in [false, true] {
            let capture = FeedbackCapture::new(Feedback {
                writer: Writer::start(io::sink(), 1, Footer::Ordinal)?,
                sequence: 0,
            });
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

pub struct FinalityTrace(Option<&'static Mutex<File>>);

#[derive(Debug)]
pub enum Output {
    Enter,
    Prevote,
    Precommit,
    Proposal,
    Handoff,
    Stop,
}

/// Record successful local signatures, the last boundary before transport
/// ownership, and the moment the node closes both paths.
pub fn record_output(event: Output) {
    append(format_args!("Output {event:?}"));
}

/// An error can leave the record either present or absent. Observe it separately
/// in the writer's state and during recovery.
pub fn record_stop_write_failure(hash: impl Display) {
    append(format_args!("StopWriteFailed {hash}"));
}

fn append(row: std::fmt::Arguments<'_>) {
    if let Ok(Some(file)) = &*CAPTURE {
        if let Err(error) = writeln!(file.lock().unwrap(), "{row}") {
            tracing::error!(%error, "cannot record BFT event");
        }
    }
}

fn locations(mut bonds: Locations) -> String {
    if bonds.is_empty() {
        return "-".to_owned();
    }
    bonds.sort_unstable();
    bonds
        .into_iter()
        .map(|(h, i)| format!("{h}:{i}"))
        .collect::<Vec<_>>()
        .join(",")
}

impl FinalityTrace {
    pub fn from_env(limit: u32, sigma: u64) -> Option<Self> {
        // Version 4 opens the lifetime before the runner can emit any output.
        feedback(|| format!("Begin {limit} {sigma}"));
        let file = match CAPTURE.as_ref() {
            Ok(Some(file)) => match writeln!(file.lock().unwrap(), "BftFinality 4 {limit} {sigma}")
            {
                Ok(()) => Some(file),
                Err(error) => {
                    tracing::error!(%error, "cannot start BFT finality trace");
                    None
                }
            },
            Ok(None) => None,
            Err(error) => {
                tracing::error!(%error, "cannot start BFT finality trace");
                None
            }
        };
        (file.is_some() || feedback_enabled()).then_some(Self(file))
    }

    /// Return whether a remaining recorder needs writer observations.
    pub fn observe<H: Display>(&mut self, event: Event<H>, state: State<H>) -> bool {
        let hash = |h: Option<H>| h.map_or_else(|| "-".to_owned(), |v| v.to_string());
        let input = match event {
            Event::Boot => "Boot".to_owned(),
            Event::Commit(child, parent, cited, created) => {
                format!(
                    "Commit {child} {parent} {} {}",
                    hash(cited),
                    locations(created)
                )
            }
            Event::Decision => "Decision".to_owned(),
            Event::Replay(tfc) => format!("Replay {tfc}"),
            Event::Proposal(candidate, offered) => {
                format!("Proposal {} {}", hash(candidate), hash(offered))
            }
            Event::Need(id) => format!("Need {id}"),
            Event::Conflict(id) => format!("Conflict {id}"),
        };
        let row = format!(
            "{input} | {} {} {} {} {} {} {} {} {} {} {} {}\n",
            state.best,
            hash(state.fin),
            hash(state.snapshot),
            state.held,
            state.aggregate,
            locations(state.bonds),
            state.queued,
            state.dropped,
            state.suspended,
            state.task,
            hash(state.record),
            hash(state.pending)
        );
        feedback(|| format!("Writer {}", row.trim_end()));
        if let Some(file) = self.0 {
            if let Err(error) = file.lock().unwrap().write_all(row.as_bytes()) {
                tracing::error!(%error, "BFT finality trace stopped");
                self.0 = None;
            }
        }
        self.0.is_some() || feedback_enabled()
    }
}
