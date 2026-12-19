//! Observations of the newest held TFC and the two BFT snapshot readers.
//! Use a fresh path per database. Each restart appends a new section.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub enum Event {
    Applied,
    Restored,
    Dropped,
}

pub struct SnapshotTrace(File);

impl SnapshotTrace {
    pub fn from_env() -> io::Result<Option<Self>> {
        std::env::var_os("BFT_SNAPSHOT_TRACE")
            .map(|path| Self::open(Path::new(&path)))
            .transpose()
    }

    fn open(path: &Path) -> io::Result<Self> {
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        file.write_all(b"BftSnapshot 1\n")?;
        Ok(Self(file))
    }

    pub fn observe<T: std::fmt::Display, H: std::fmt::Display>(
        &mut self,
        event: Event,
        height: u32,
        tfc: T,
        first_parent: H,
        chain: Option<H>,
        published: Option<(T, Option<H>)>,
    ) -> io::Result<()> {
        let hash = |h: Option<H>| h.map_or_else(|| "-".to_owned(), |id| id.to_string());
        let (tip, snapshot) = match published {
            Some((tip, snapshot)) => (tip.to_string(), hash(snapshot)),
            None => ("-".to_owned(), "-".to_owned()),
        };
        let row = format!(
            "{event:?} {height} {tfc} {first_parent} {} {tip} {snapshot}\n",
            hash(chain)
        );
        self.0.write_all(row.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_trace_preserves_distinct_hashes_and_restarts() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("bft-snapshot-{}.txt", std::process::id()));
        SnapshotTrace::open(&path)?.observe(
            Event::Applied,
            0,
            "T",
            'P',
            Some('C'),
            Some(("U", Some('W'))),
        )?;
        let mut trace = SnapshotTrace::open(&path)?;
        trace.observe(Event::Restored, 0, "T", 'P', None, None)?;
        trace.observe(Event::Dropped, 1, "V", 'Q', Some('C'), Some(("V", None)))?;
        drop(trace);
        let rows = std::fs::read_to_string(&path)?;
        std::fs::remove_file(path)?;
        assert_eq!(rows, "BftSnapshot 1\nApplied 0 T P C U W\nBftSnapshot 1\nRestored 0 T P - - -\nDropped 1 V Q C V -\n");
        Ok(())
    }
}
