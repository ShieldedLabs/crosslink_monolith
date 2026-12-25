//! Public discovery after expiry. Each index denotes a distinct connection
//! key in exactly one table. Bucket membership and live groups are inputs.
//! The relation admits every bucket order and one non-live representative per
//! bucket that remains nonempty AFTER live exclusion. It says nothing about
//! random-choice distributions or temporal fairness for any individual key.
//!
//! `permits` covers volatile bucket selection. `durable_permits` separately
//! covers retained identities after live/local eligibility filtering, per-tier
//! source scarcity and age/group ordering. Its normalized state is compared
//! with actual records and disk restart. Alternate endpoints, volatile gossip
//! combined with durable hints, churn and temporal fairness remain outside it.

/// A retained successful identity with one stored endpoint. Ages and verified
/// penalties are inputs; neither a record nor a source label authenticates it.
/// This projection excludes volatile gossip, alternate endpoints and churn.
#[derive(Clone, Copy, Debug)]
pub struct DurableEntry {
    pub source: usize,
    pub fresh: bool,
    pub retained: bool,
    pub penalized: bool,
    pub live: bool,
    pub available: bool,
    pub held_group: bool,
}

/// Declarative selection relation, independent of production records/maps.
/// Apply source scarcity separately within each age tier, after excluding
/// live and unavailable identities. Then take up to two best-ranked hints.
/// Random choices within one rank are unconstrained. No temporal bound follows.
pub fn durable_permits(
    entries: &[DurableEntry],
    outbound_sources: &[usize],
    ordinary_target: usize,
    recovery: bool,
    output: &[usize],
) -> bool {
    let eligible = |i: usize| {
        let e = entries[i];
        e.retained && !e.penalized && !e.live && e.available && (e.fresh || recovery)
    };
    let under_cap = |i: usize| {
        outbound_sources.iter().filter(|&&s| s == entries[i].source).count()
            < ordinary_target.div_ceil(4)
    };
    let allowed: Vec<_> = (0..entries.len()).filter(|&i| {
        eligible(i) && (under_cap(i) || !(0..entries.len()).any(|j| {
            eligible(j) && entries[j].fresh == entries[i].fresh && under_cap(j)
        }))
    }).collect();
    let rank = |i: usize| (!entries[i].fresh, entries[i].held_group);
    output.len() == allowed.len().min(2)
        && output.iter().enumerate().all(|(n, &i)| {
            allowed.contains(&i) && !output[..n].contains(&i)
                && allowed.iter().all(|&j| output.contains(&j) || rank(i) <= rank(j))
        })
        && output.windows(2).all(|pair| rank(pair[0]) <= rank(pair[1]))
}

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub recent: bool,
    pub bucket: usize,
    pub live: bool,
    pub held_group: bool,
}

pub fn permits(entries: &[Entry], output: &[usize], owed: bool, next: bool) -> bool {
    if entries.len() >= usize::BITS as usize
        || output.len() > 2
        || output.iter().any(|&i| i >= entries.len())
    {
        return false;
    }
    // Existential witness after live exclusion: one non-live key per remaining
    // nonempty (table, bucket), and none from buckets containing only live keys.
    // Choosing a live representative and then filtering it out is not allowed.
    (0..1usize << entries.len()).any(|mask| {
        let sampled = |i: usize| mask & (1 << i) != 0;
        let indices = || 0..entries.len();
        let bucket = |i: usize| (entries[i].recent, entries[i].bucket);
        if indices().any(|i| sampled(i) && entries[i].live)
            || !indices().all(|i| {
                let nonempty = indices().any(|j| bucket(j) == bucket(i) && !entries[j].live);
                indices()
                    .filter(|&j| sampled(j) && bucket(j) == bucket(i))
                    .count()
                    == usize::from(nonempty)
            })
        {
            return false;
        }
        let eligible = |i: usize| sampled(i) && !entries[i].live;
        if output.len() != indices().filter(|&i| eligible(i)).count().min(2) {
            return false;
        }
        // Enumerate the admissible table sequence after eligible-bucket draws.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_draw_cannot_erase_an_eligible_bucket_opportunity() {
        for recent in [false, true] {
            let entries = [
                Entry {
                    recent,
                    bucket: 0,
                    live: true,
                    held_group: true,
                },
                Entry {
                    recent,
                    bucket: 0,
                    live: false,
                    held_group: true,
                },
            ];
            for owed in [false, true] {
                assert!(permits(&entries, &[1], owed, owed));
                // Old choose-then-filter behavior could draw entry zero and
                // produce nothing. The independent relation must reject it.
                assert!(!permits(&entries, &[], owed, owed));
                assert!(!permits(&entries, &[0], owed, owed));
            }
        }
    }

    #[test]
    fn all_live_buckets_supply_no_artificial_opportunity() {
        let entries = [
            Entry {
                recent: true,
                bucket: 0,
                live: true,
                held_group: true,
            },
            Entry {
                recent: false,
                bucket: 1,
                live: true,
                held_group: true,
            },
        ];
        for owed in [false, true] {
            assert!(permits(&entries, &[], owed, owed));
            assert!(!permits(&entries, &[0], owed, owed));
            assert!(!permits(&entries, &[1], owed, owed));
        }
    }

    #[test]
    fn eligible_bucket_choice_does_not_claim_per_key_temporal_fairness() {
        let entries = [
            Entry {
                recent: true,
                bucket: 0,
                live: false,
                held_group: false,
            },
            Entry {
                recent: true,
                bucket: 0,
                live: false,
                held_group: false,
            },
        ];
        assert!(permits(&entries, &[0], false, false));
        assert!(permits(&entries, &[1], false, false));
        for _ in 0..32 {
            assert!(permits(&entries, &[0], false, false));
        }
    }
}
