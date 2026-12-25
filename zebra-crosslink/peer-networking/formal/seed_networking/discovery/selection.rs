//! Public discovery after expiry. Each index denotes a distinct connection
//! key in exactly one table. Bucket membership and live groups are inputs.
//! The relation admits every bucket order and one representative per bucket.
//! It says nothing about the distribution of the random choices.

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub recent: bool,
    pub bucket: usize,
    pub live: bool,
    pub held_group: bool,
}

pub fn permits(entries: &[Entry], output: &[usize], owed: bool, next: bool) -> bool {
    if output.len() > 2 || output.iter().any(|&i| i >= entries.len()) {
        return false;
    }
    // Existential witness: a subset containing exactly one key per
    // nonempty (table, bucket). A live representative consumes its draw.
    (0..1usize << entries.len()).any(|mask| {
        let sampled = |i: usize| mask & (1 << i) != 0;
        let indices = || 0..entries.len();
        let bucket = |i: usize| (entries[i].recent, entries[i].bucket);
        if !indices().all(|i| {
            indices()
                .filter(|&j| sampled(j) && bucket(j) == bucket(i))
                .count()
                == 1
        }) {
            return false;
        }
        let eligible = |i: usize| sampled(i) && !entries[i].live;
        if output.len() != indices().filter(|&i| eligible(i)).count().min(2) {
            return false;
        }
        // Enumerate the admissible table sequence after live filtering.
        // A noncontest preserves the outstanding obligation.
        let recent = indices()
            .filter(|&i| eligible(i) && entries[i].recent)
            .count();
        let gossip = indices().any(|i| eligible(i) && !entries[i].recent);
        let (prefix, expected) = match (recent, gossip, owed) {
            (0, _, _) => (0, owed),
            (1, _, _) => (1, owed),
            (_, false, _) => (2, owed),
            (_, true, false) => (2, true),
            (_, true, true) => (1, false),
        };
        if next != expected
            || output
                .iter()
                .enumerate()
                .any(|(pos, &i)| entries[i].recent != (pos < prefix))
        {
            return false;
        }
        output.iter().enumerate().all(|(pos, &i)| {
            let before = &output[..pos];
            let first = !before
                .iter()
                .any(|&j| entries[j].recent == entries[i].recent);
            eligible(i)
                && !before.contains(&i)
                && !indices().any(|j| {
                    eligible(j)
                        && !before.contains(&j)
                        && first
                        && entries[i].recent == entries[j].recent
                        && entries[i].held_group
                        && !entries[j].held_group
                })
        })
    })
}

/// One address before and after a Zebra expiry pass. The recent table
/// keeps the exact ten-minute boundary. Alleged entries have no local TTL.
pub fn retained(seed: bool, recent_age_ns: Option<u64>, alleged: bool) -> (bool, bool) {
    let recent = !seed && recent_age_ns.is_some_and(|age| age <= 600_000_000_000);
    (recent, !seed && !recent && alleged)
}

/// Ordered subsequence, preserving even repeated configured entries.
/// This is a request list. No local scheduling fairness follows.
pub fn requests(configured: &[usize], live_mask: usize) -> Vec<usize> {
    configured
        .iter()
        .copied()
        .filter(|i| live_mask & (1 << i) == 0)
        .collect()
}

/// A key's observation is absent (0) or one of two handshake labels.
/// A response may inherit earlier state only for the same observed session.
/// A first connection may still have an unconsumed local dial selection.
pub fn retire(previous: u8, current: u8) -> bool {
    matches!((previous, current), (1, 0 | 2) | (2, 0 | 1))
}
