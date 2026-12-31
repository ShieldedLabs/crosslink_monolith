//! Byte-bounded cache of PoW block payloads for peer responses.

use std::{
    borrow::Cow,
    collections::{HashMap, VecDeque},
};

#[cfg(test)]
use zebra_chain::block::Hash;

struct Entry {
    bytes: Vec<u8>,
    reused: bool,
}

/// Second-chance eviction gives reused blocks one extra turn through the queue. New entries
/// start cold, so a one-off historical scan does not immediately displace every reused block.
/// The budget counts payload lengths only, not metadata, spare capacity, or response copies.
pub(super) struct SerializedBlocks<K> {
    entries: HashMap<K, Entry>,
    order: VecDeque<K>,
    bytes: usize,
    budget: usize,
}

impl<K: Copy + Eq + std::hash::Hash> SerializedBlocks<K> {
    pub(super) fn new(budget: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
            budget,
        }
    }

    /// Inspect the length for send admission without treating a deferred request as reuse.
    pub(super) fn peek(&self, hash: &K) -> Option<&[u8]> {
        self.entries.get(hash).map(|entry| entry.bytes.as_slice())
    }

    /// Load only on a miss. A disabled cache or an oversized block returns owned bytes so the
    /// caller can still serve the response without retaining it or evicting useful entries.
    pub(super) fn get_or_insert_with(
        &mut self,
        hash: K,
        load: impl FnOnce() -> Option<Vec<u8>>,
    ) -> Option<Cow<'_, [u8]>> {
        if self.entries.contains_key(&hash) {
            let entry = self.entries.get_mut(&hash).expect("entry was found above");
            entry.reused = true;
            return Some(Cow::Borrowed(&entry.bytes));
        }

        let bytes = load()?;
        if self.budget == 0 || bytes.len() > self.budget {
            return Some(Cow::Owned(bytes));
        }

        while bytes.len() > self.budget - self.bytes {
            let oldest = self
                .order
                .pop_front()
                .expect("over budget with cached entries");
            let entry = self.entries.get_mut(&oldest).expect("queued key is cached");
            if entry.reused {
                entry.reused = false;
                self.order.push_back(oldest);
            } else {
                self.bytes -= entry.bytes.len();
                self.entries.remove(&oldest);
            }
        }

        self.bytes += bytes.len();
        self.order.push_back(hash);
        self.entries.insert(
            hash,
            Entry {
                bytes,
                reused: false,
            },
        );
        Some(Cow::Borrowed(&self.entries[&hash].bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reused_blocks_get_a_second_chance_before_cold_scan_entries() {
        let mut cache = SerializedBlocks::new(100);
        let (a, b, c, d) = (Hash([1; 32]), Hash([2; 32]), Hash([3; 32]), Hash([4; 32]));
        for (hash, size) in [(a, 30), (b, 40), (c, 30)] {
            assert_eq!(
                cache
                    .get_or_insert_with(hash, || Some(vec![hash.0[0]; size]))
                    .unwrap()
                    .len(),
                size
            );
        }
        assert_eq!(
            cache.bytes, 100,
            "an exactly full cache retains all three blocks"
        );
        assert_eq!(&*cache.get_or_insert_with(a, || None).unwrap(), &[1; 30]);
        assert_eq!(
            cache.peek(&b),
            Some([2; 40].as_slice()),
            "admission peeks do not grant a second chance"
        );

        cache.get_or_insert_with(d, || Some(vec![4; 50])).unwrap();
        assert!(cache.peek(&a).is_some());
        assert!(cache.peek(&b).is_none());
        assert!(
            cache.peek(&c).is_none(),
            "must evict more than one entry to make room"
        );
        assert_eq!(cache.peek(&d), Some([4; 50].as_slice()));
        assert_eq!(cache.bytes, 80);

        // Reuse grants a chance, not permanent pinning: a full-budget block still fits.
        cache.get_or_insert_with(a, || None).unwrap();
        cache.get_or_insert_with(d, || None).unwrap();
        cache.get_or_insert_with(b, || Some(vec![2; 100])).unwrap();
        assert!(cache.peek(&a).is_none());
        assert!(cache.peek(&d).is_none());
        assert_eq!(cache.peek(&b), Some([2; 100].as_slice()));
        assert_eq!(cache.bytes, 100);
    }

    #[test]
    fn scans_remain_bounded_and_evicted_blocks_can_be_loaded_again() {
        let mut cache = SerializedBlocks::new(100);
        for id in 1..=200u8 {
            let bytes = vec![id; 1 + usize::from(id) % 73];
            assert_eq!(
                &*cache
                    .get_or_insert_with(Hash([id; 32]), || Some(bytes.clone()))
                    .unwrap(),
                bytes
            );
            let retained: usize = (1..=id)
                .filter_map(|key| cache.peek(&Hash([key; 32])))
                .map(<[u8]>::len)
                .sum();
            assert!(retained <= 100);
            assert_eq!(cache.bytes, retained);
            assert_eq!(
                cache.order.len(),
                cache.entries.len(),
                "eviction also bounds bookkeeping"
            );
        }
        assert!(cache.peek(&Hash([1; 32])).is_none());
        assert_eq!(
            &*cache
                .get_or_insert_with(Hash([1; 32]), || Some(vec![1; 2]))
                .unwrap(),
            &[1; 2]
        );
        let before = cache.bytes;
        assert!(cache.get_or_insert_with(Hash([0; 32]), || None).is_none());
        assert_eq!(
            cache.bytes, before,
            "a missing block must not evict anything"
        );
    }

    #[test]
    fn disabled_and_oversized_entries_are_served_without_retention() {
        for budget in [0, 1, 100] {
            let mut cache = SerializedBlocks::new(budget);
            cache
                .get_or_insert_with(Hash([1; 32]), || Some(vec![1; budget]))
                .unwrap();
            let before = cache.bytes;
            let bytes = vec![2; budget + 1];
            let result = cache
                .get_or_insert_with(Hash([2; 32]), || Some(bytes.clone()))
                .unwrap();
            assert!(matches!(result, Cow::Owned(_)));
            assert_eq!(&*result, bytes);
            assert_eq!(cache.bytes, before);
            assert!(cache.peek(&Hash([2; 32])).is_none());
            if budget == 0 {
                assert!(cache.entries.is_empty());
                assert!(cache.order.is_empty());
            } else {
                assert_eq!(cache.peek(&Hash([1; 32])).unwrap().len(), budget);
            }
        }
    }
}
