//! One ordered PoW/BFT history. Each process appends its own header and Boot row.
//! Bond locations are (height, transaction index) on the observed snapshot branch.

use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::sync::{LazyLock, Mutex};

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

pub struct FinalityTrace(&'static Mutex<File>);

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
    pub fn from_env(limit: u32, sigma: u64) -> io::Result<Option<Self>> {
        let Some(file) = CAPTURE.as_ref().map_err(io::Error::other)? else {
            return Ok(None);
        };
        // Version 4 opens the lifetime before the runner can emit any output.
        writeln!(file.lock().unwrap(), "BftFinality 4 {limit} {sigma}")?;
        Ok(Some(Self(file)))
    }

    pub fn observe<H: Display>(&mut self, event: Event<H>, state: State<H>) -> io::Result<()> {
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
        self.0.lock().unwrap().write_all(row.as_bytes())
    }
}
