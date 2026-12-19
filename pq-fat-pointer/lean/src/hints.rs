use lean_vm_core::cpu::to_scalar;
use primitives::field::F192;
pub(crate) type SubHints = Vec<(&'static str, Vec<F192>)>;
#[cfg_attr(test, derive(Clone))]
#[derive(Default)]
pub(crate) struct Hints {
    pub streams: Vec<(String, Vec<Vec<F192>>)>,
    pub keccak: bool,
    pub calls: Vec<crate::calls::Call>,
    /// Flat proofs consume the encoded calls directly and have no guest lookup stream.
    pub flat_calls: Option<Vec<native_blake3::Call>>,
    #[cfg(test)]
    pub direct: bool,
}
impl Hints {
    pub fn push(&mut self, name: &str, vals: impl IntoIterator<Item = u64>) {
        self.cells(name, vals.into_iter().map(|x| F192::new(x, 0, 0)).collect());
    }
    pub fn cells(&mut self, name: &str, entry: Vec<F192>) {
        match self.streams.iter_mut().find(|(n, _)| n == name) {
            Some((_, entries)) => entries.push(entry),
            None => self.streams.push((name.to_string(), vec![entry])),
        }
    }
    pub(crate) fn extend(&mut self, entries: SubHints) {
        for (name, entry) in entries {
            self.cells(name, entry);
        }
    }
    pub fn witness(self) -> Vec<(String, Vec<Vec<verifier::E>>)> {
        self.streams
            .into_iter()
            .map(|(name, entries)| {
                (
                    name,
                    entries
                        .into_iter()
                        .map(|v| v.iter().map(to_scalar).collect())
                        .collect(),
                )
            })
            .collect()
    }
}
