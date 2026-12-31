//! Configured-key membership and the next position in a shared dial rotation.
use super::{ConnectionKey, HashMap, STPAddress};

#[derive(Default)]
pub(super) struct ConfiguredPeers {
    positions: HashMap<ConnectionKey, usize>,
    next: usize,
}

impl FromIterator<ConnectionKey> for ConfiguredPeers {
    fn from_iter<T: IntoIterator<Item = ConnectionKey>>(keys: T) -> Self {
        let mut peers = Self::default();
        for key in keys {
            peers.insert(key);
        }
        peers
    }
}

impl ConfiguredPeers {
    pub(super) fn insert(&mut self, key: ConnectionKey) {
        let index = self.positions.len();
        self.positions.entry(key).or_insert(index);
    }

    #[cfg(test)]
    pub(super) fn clear(&mut self) {
        self.positions.clear();
        self.next = 0;
    }

    pub(super) fn len(&self) -> usize {
        self.positions.len()
    }

    pub(super) fn contains(&self, key: &ConnectionKey) -> bool {
        self.positions.contains_key(key)
    }

    pub(super) fn granted(&mut self, key: &ConnectionKey) {
        if let Some(&i) = self.positions.get(key) {
            self.next = (i + 1) % self.positions.len();
        }
    }

    fn rank(&self, address: &STPAddress) -> Option<(bool, usize)> {
        if address.key.len() < 2 {
            return None;
        }
        let &i = self.positions.get(&address.connection_key())?;
        Some((i < self.next, i))
    }

    /// Keep ordinary requests in place. Only permute configured addresses
    /// present in this call, after the hub has applied its dial filters.
    pub(super) fn order(&self, requests: Vec<STPAddress>) -> Vec<STPAddress> {
        if self.positions.len() < 2
            || requests.len() < 2
            || requests.iter().filter_map(|a| self.rank(a)).is_sorted()
        {
            return requests;
        }
        let mut seeds = Vec::new();
        let slots: Vec<_> = requests
            .into_iter()
            .map(|address| {
                if let Some(rank) = self.rank(&address) {
                    seeds.push((rank, address));
                    None
                } else {
                    Some(address)
                }
            })
            .collect();
        // Stable for repeated keys. The first reservation coalesces all
        // further requests for that key, including from the other consumer.
        seeds.sort_by_key(|(rank, _)| *rank);
        let mut ordered = seeds.into_iter();
        slots
            .into_iter()
            .map(|slot| {
                slot.unwrap_or_else(|| ordered.next().expect("one address per configured slot").1)
            })
            .collect()
    }
}
