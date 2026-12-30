//! The guest's private input: named streams of entries, each read in order.

use super::cells::count;
use lean_vm_core::cpu::to_scalar;
use primitives::field::F192;

pub(crate) type SubHints = Vec<(&'static str, Vec<F192>)>;

#[derive(Clone, Default)]
pub(crate) struct Hints {
    pub streams: Vec<(String, Vec<Vec<F192>>)>,
}

impl Hints {
    pub fn push(&mut self, name: &str, vals: impl IntoIterator<Item = u64>) {
        self.cells(name, vals.into_iter().map(|x| F192::new(x, 0, 0)).collect());
    }

    /// Bytes as the powers `g^byte` the guest looks up.
    pub fn digits(&mut self, name: &str, bytes: &[u8]) {
        self.cells(name, bytes.iter().map(|&b| count(b.into())).collect());
    }

    pub fn cells(&mut self, name: &str, entry: Vec<F192>) {
        match self.streams.iter_mut().find(|(n, _)| n == name) {
            Some((_, entries)) => entries.push(entry),
            None => self.streams.push((name.to_string(), vec![entry])),
        }
    }

    /// Every entry of one stream, in order.
    pub fn stream(&self, name: &str) -> &[Vec<F192>] {
        let found = self.streams.iter().find(|(n, _)| n == name);
        found.map_or(&[], |(_, entries)| entries)
    }

    pub fn extend(&mut self, entries: SubHints) {
        for (name, entry) in entries {
            self.cells(name, entry);
        }
    }

    pub fn witness(self) -> Vec<(String, Vec<Vec<verifier::E>>)> {
        self.streams
            .into_iter()
            .map(|(name, entries)| {
                let scalars = |entry: Vec<F192>| entry.iter().map(to_scalar).collect();
                (name, entries.into_iter().map(scalars).collect())
            })
            .collect()
    }
}
