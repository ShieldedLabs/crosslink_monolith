//! One ordered PoW/BFT history. Each process appends its own header and Boot row.
//! Bond locations are (height, transaction index) on the observed snapshot branch.

use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};

pub type Locations = Vec<(u32, usize)>;

pub enum Event<H> {
    Boot,
    Commit(H, H, Option<H>, Locations),
    Decision,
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
    pub task: bool,
    pub record: Option<H>,
}

pub struct FinalityTrace(File);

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
        let Some(path) = std::env::var_os("BFT_FINALITY_TRACE") else {
            return Ok(None);
        };
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        writeln!(file, "BftFinality 1 {limit} {sigma}")?;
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
            Event::Need(id) => format!("Need {id}"),
            Event::Conflict(id) => format!("Conflict {id}"),
        };
        let row = format!(
            "{input} | {} {} {} {} {} {} {} {} {} {}\n",
            state.best,
            hash(state.fin),
            hash(state.snapshot),
            state.held,
            state.aggregate,
            locations(state.bonds),
            state.queued,
            state.dropped,
            state.task,
            hash(state.record)
        );
        self.0.write_all(row.as_bytes())
    }
}
