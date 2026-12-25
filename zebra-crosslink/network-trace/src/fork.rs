//! Ordered, node-local fork-choice observations. No verdicts are recorded.

pub use crate::trace_writer::Finish;
use crate::trace_writer::{Footer, QUEUED_ROWS, Writer};
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

/// A hash in the node's display order and its chain height.
#[derive(Clone, Copy)]
pub struct Block<H>(pub u32, pub H);

/// Inputs of a successful admission, independent of which chain was selected.
#[derive(Clone, Copy)]
pub struct Admission<H> {
    pub child: Block<H>,
    pub parent: H,
    pub work: u128,
    pub limit: u32,
    pub sigma: u64,
    pub snapshot: Snapshot<H>,
}

/// A missing TFC lookup must not masquerade as a null pointer.
#[derive(Clone, Copy)]
pub enum Snapshot<H> {
    Null,
    Unresolved,
    Hash(H),
}

/// One file per state writer. A complete line records one completed observation.
pub struct ForkTrace<H> {
    writer: Writer,
    sequence: u64,
    decisions: bool,
    previous: Option<Block<H>>,
    floor: Option<u32>,
}

impl<H: Copy + Eq + std::fmt::Display> ForkTrace<H> {
    /// Never append another node's observations to an existing capture.
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::create(path, false)
    }

    fn create(path: &Path, decisions: bool) -> io::Result<Self> {
        let mut file = File::create_new(path)?;
        writeln!(file, "ForkChoice {}", if decisions { 5 } else { 4 })?;
        Ok(Self {
            writer: Writer::start(file, QUEUED_ROWS, Footer::Count)?,
            sequence: 0,
            decisions,
            previous: None,
            floor: None,
        })
    }

    /// Enable recording only when a path was explicitly requested.
    pub fn from_env() -> io::Result<Option<Self>> {
        std::env::var_os("FORK_TRACE")
            .map(|p| {
                Self::create(
                    Path::new(&p),
                    std::env::var_os("FORK_TRACE_DECISIONS").as_deref() == Some("1".as_ref()),
                )
            })
            .transpose()
    }

    /// Whether newly applied BFT decisions are interleaved with block admissions.
    pub fn records_decisions(&self) -> bool {
        self.decisions
    }

    /// Close the run after the final intended observation. Dropping an unsealed
    /// capture leaves a prefix that replay must reject.
    pub fn seal(self) -> Option<Finish> {
        self.writer.seal()
    }

    /// Keep the previous admission for ancestry compression. Decision rows
    /// record both sides of the call even if their hashes happen to agree.
    pub fn decision(
        &mut self,
        certificate: impl std::fmt::Display,
        snapshot: H,
        before: (H, Option<H>),
        after: (H, Option<H>),
    ) -> io::Result<()> {
        if !self.decisions {
            self.writer.cancel();
            return Err(io::Error::other("decision recording is disabled"));
        }
        let marker = |m: Option<H>| m.map_or_else(|| "-".to_owned(), |hash| hash.to_string());
        self.sequence += 1;
        let line = format!(
            "{} Decision {certificate} {snapshot} {} {} {} {}\n",
            self.sequence,
            before.0,
            marker(before.1),
            after.0,
            marker(after.1)
        );
        self.writer.enqueue(line.into_bytes())
    }

    /// Include the admitted edge even if it lost. On a reorg, walk the selected
    /// tip's actual parents down to the marker height, without comparing hashes
    /// to fin. A simple extension can reuse the previous observation's links.
    pub fn observe(
        &mut self,
        admitted: Option<Admission<H>>,
        best: Block<H>,
        fin: Option<Block<H>>,
        mut parent: impl FnMut(H) -> Option<H>,
    ) -> io::Result<()> {
        let mut line = Vec::new();
        self.sequence += 1;
        write!(line, "{}", self.sequence)?;
        match admitted {
            Some(input) => {
                let Block(height, hash) = input.child;
                write!(line, " Commit {height} {hash} {}", input.parent)?;
            }
            None => write!(line, " Initial")?,
        }
        write!(line, " {} {}", best.0, best.1)?;
        if let Some(Block(height, hash)) = fin {
            write!(line, " {height} {hash}")?;
            let mut cursor = best;
            while cursor.0 > height {
                if self
                    .previous
                    .is_some_and(|b| b.1 == cursor.1 && b.0 == cursor.0)
                    && self.floor.is_some_and(|old| old <= height)
                {
                    break;
                }
                let prev = match admitted {
                    Some(input) if input.child.1 == cursor.1 => input.parent,
                    _ => {
                        let Some(previous) = parent(cursor.1) else {
                            self.writer.cancel();
                            return Err(io::Error::other("missing tip ancestry"));
                        };
                        previous
                    }
                };
                write!(line, " {prev}")?;
                cursor = Block(cursor.0 - 1, prev);
            }
        } else {
            write!(line, " -")?;
        }
        if let Some(input) = admitted {
            write!(line, " | {} {} {} ", input.work, input.limit, input.sigma)?;
            match input.snapshot {
                Snapshot::Null => write!(line, "-")?,
                Snapshot::Unresolved => write!(line, "?")?,
                Snapshot::Hash(hash) => write!(line, "{hash}")?,
            }
        }
        line.push(b'\n');
        self.writer.enqueue(line)?;
        self.previous = Some(best);
        self.floor = fin.map(|block| block.0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_rows_keep_distinct_observations_in_writer_order() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("decision-trace-{}.txt", std::process::id()));
        let mut trace = ForkTrace::create(&path, true)?;
        trace.observe(None, Block(0, 'G'), None, |_| unreachable!())?;
        trace.decision("T0", 'G', ('G', None), ('B', Some('A')))?;
        trace.decision("T1", 'C', ('B', Some('A')), ('D', None))?;
        trace.seal().expect("active writer").wait()?;
        let rows = std::fs::read_to_string(&path)?;
        std::fs::remove_file(path)?;
        assert_eq!(
            rows,
            "ForkChoice 5\n1 Initial 0 G -\n2 Decision T0 G G - B A\n3 Decision T1 C B A D -\nEnd 3\n"
        );
        Ok(())
    }

    #[test]
    fn fork_trace_keeps_raw_edges_and_distinguishes_losing_commits() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("fork-trace-{}.txt", std::process::id()));
        let mut trace = ForkTrace::open(&path)?;
        assert!(ForkTrace::<char>::open(&path).is_err());
        let a = Block(1, 'A');
        let b = Block(2, 'B');
        let c = Block(3, 'C');
        let x = Block(2, 'X');
        let y = Block(3, 'Y');
        let admit = |child, parent| {
            Some(Admission {
                child,
                parent,
                work: 42,
                limit: 7,
                sigma: 2,
                snapshot: Snapshot::Hash('A'),
            })
        };
        let unexpected = |_| panic!("ancestry was already recorded");

        trace.observe(None, b, Some(a), |hash| {
            assert_eq!(hash, 'B');
            Some('A')
        })?;
        trace.observe(admit(c, 'B'), c, Some(a), unexpected)?;
        trace.observe(admit(x, 'A'), c, Some(a), unexpected)?;
        trace.observe(admit(y, 'X'), y, Some(a), |hash| {
            assert_eq!(hash, 'X');
            Some('A')
        })?;
        // Even an inconsistent marker must reach the checker unmodified.
        trace.observe(
            admit(Block(4, 'Z'), 'Y'),
            Block(4, 'Z'),
            Some(b),
            unexpected,
        )?;
        trace.seal().expect("active writer").wait()?;
        let text = std::fs::read_to_string(&path)?;
        std::fs::remove_file(path)?;
        assert_eq!(
            text,
            "ForkChoice 4\n1 Initial 2 B 1 A A\n2 Commit 3 C B 3 C 1 A B | 42 7 2 A\n\
             3 Commit 2 X A 3 C 1 A | 42 7 2 A\n4 Commit 3 Y X 3 Y 1 A X A | 42 7 2 A\n5 Commit 4 Z Y 4 Z 2 B Y | 42 7 2 A\nEnd 5\n"
        );
        Ok(())
    }
}
