//! User-led slashfork rules.
//!
//! Crosslink supports user-led slashforks: rules, supplied in the node config,
//! that activate at a given PoW block height (and BFT certificate height) and
//! terminate a set of finalizers. Over time, user-led slashforks become assumed
//! by the software, so the config rules are merged with a set of rules shipped
//! in the executable (see [`shipped_slashforks`]).
//!
//! The canonical, merged-and-validated set is represented by [`SlashForkSchedule`],
//! which is built once at config load and then shared (read-only) with everything
//! that needs it — zebra-state, zebra-consensus and zebra-crosslink.

// The per-rule type is defined in `zcash_primitives::bft` so that `TFC` can
// embed an entry (zebra-chain depends on zcash_primitives, not the reverse). Its
// `terminated_finalizers` are `PubKeyID` finalizer identities, which already
// round-trip in the Bitcoin-style byte order used everywhere else. Config-load
// validation (staking-aligned heights, unique and non-empty finalizers) lives on
// the type in `bft.rs` via serde `deserialize_with`. The scheduling and merge
// logic below stays here, where node config lives.
pub use zcash_primitives::bft::SlashForkConfig;
use zcash_primitives::bft::BlockHeight64;

/// Slashfork rules shipped in the executable.
///
/// User-led slashforks (from the config file) are merged with these, since over
/// time user-led slashforks become assumed by the software. A rule added here needs a certificate
/// height above the BFT tip: earlier certificates are signed without it.
pub fn shipped_slashforks() -> Vec<SlashForkConfig> {
    Vec::new()
}

/// The canonical, ordered set of slashfork rules in effect for a node.
///
/// Built once via [`SlashForkSchedule::new`] from the user-configured rules merged
/// with [`shipped_slashforks`], or via [`SlashForkSchedule::new_without_shipped`] from
/// the user-configured rules alone. The contained rules are sorted by
/// `pow_activation_height` and each rule's `terminated_finalizers` list is sorted,
/// so the schedule is canonical and ready to be committed to by hash. Because the
/// rules are height-sorted, lookups binary-search.
///
/// Share a single `Arc<SlashForkSchedule>` with everything that needs it rather
/// than copying the `Vec` around.
#[derive(Clone, Debug, Eq, PartialEq, Default)]
pub struct SlashForkSchedule {
    /// Slashfork rules, sorted ascending by `pow_activation_height`.
    rules: Vec<SlashForkConfig>,
}

/// A merged slashfork rule, tagged with the source list(s) it came from.
struct TaggedSlashFork {
    rule: SlashForkConfig,
    from_user: bool,
    from_shipped: bool,
}

/// Asserts that the rules matching `pred` occupy a contiguous run of `tagged`.
///
/// User and shipped rules may only overlap as a shared, exactly-matching block;
/// if one source's rules were interleaved with the other's, that source's rules
/// would not form a contiguous run, which we reject.
fn assert_contiguous(tagged: &[TaggedSlashFork], pred: impl Fn(&TaggedSlashFork) -> bool, name: &str) {
    let indices: Vec<usize> = tagged
        .iter()
        .enumerate()
        .filter(|(_, t)| pred(t))
        .map(|(i, _)| i)
        .collect();
    if let (Some(&first), Some(&last)) = (indices.first(), indices.last()) {
        assert!(
            last - first + 1 == indices.len(),
            "{name} slashfork rules interleave with the other source's rules; \
             user-led and shipped slashforks may only overlap as an exactly-matching block",
        );
    }
}

/// Iterates through `rules` and locates the first instance where one `bft_certificate_height` is
/// followed by a smaller `bft_certificate_height`.
///
/// Importantly, it ignores heights set to `SlashForkConfig::NEVER`.
///
/// Examples:
///
/// 5000, 4000        -> returns (5000, 4000)
/// 5000, NEVER, 4000 -> returns (5000, 4000)
/// 1000, NEVER, 4000 -> returns None
fn bft_height_inversion<'a>(
    rules: impl IntoIterator<Item = &'a SlashForkConfig>,
) -> Option<(&'a SlashForkConfig, &'a SlashForkConfig)> {
    let mut last_real: Option<&SlashForkConfig> = None;
    for rule in rules {
        if rule.bft_certificate_height == SlashForkConfig::NEVER {
            continue;
        }
        if let Some(prev) = last_real {
            if prev.bft_certificate_height > rule.bft_certificate_height {
                return Some((prev, rule));
            }
        }
        last_real = Some(rule);
    }
    None
}

impl SlashForkSchedule {
    /// Build the canonical schedule by merging `user_slashforks` (typically from
    /// the node config) with the slashfork rules shipped in the executable
    /// ([`shipped_slashforks`]), then canonicalizing ordering: each
    /// `terminated_finalizers` list is sorted, and the combined list is sorted by
    /// `pow_activation_height`.
    ///
    /// Rules that are identical in every field and appear in both sources are
    /// deduplicated. This **panics** if the two sources conflict, i.e. if they
    /// cannot be combined into a single increasing chain:
    ///
    /// - Two *different* rules at the same `pow_activation_height`, or
    /// - `bft_certificate_height` decreasing in pow-sorted order (an inversion
    ///   relative to `pow_activation_height`; duplicates are allowed — several
    ///   rules may share one BFT certificate height). PoW-only rules
    ///   ([`SlashForkConfig::NEVER`]) are skipped: each real height is compared
    ///   with the previous real height, or
    /// - The two sources interleaving by height. They may only overlap as a
    ///   shared, exactly-matching block (the shipped rules are the assumed past,
    ///   which the user rules may restate exactly and then extend).
    pub fn new(user_slashforks: Vec<SlashForkConfig>) -> Self {
        Self::merge(user_slashforks, shipped_slashforks())
    }

    /// Like [`SlashForkSchedule::new`], but ignores the rules shipped in the executable: the
    /// schedule is built from `user_slashforks` alone, with the same validation. For operators who
    /// set `state.disable_shipped_slashforks`.
    pub fn new_without_shipped(user_slashforks: Vec<SlashForkConfig>) -> Self {
        Self::merge(user_slashforks, Vec::new())
    }

    fn merge(user_slashforks: Vec<SlashForkConfig>, shipped: Vec<SlashForkConfig>) -> Self {
        let mut user_slashforks = user_slashforks;
        let mut shipped = shipped;

        // Canonicalize each rule's finalizer list so that equality (and thus
        // exact-duplicate detection) is independent of the order finalizers were
        // listed in.
        for slashfork in user_slashforks.iter_mut().chain(shipped.iter_mut()) {
            slashfork.terminated_finalizers.sort();
        }

        // Tag every rule with the source(s) it came from, merging exact
        // duplicates (within a list or across the two lists) as we go.
        let mut tagged: Vec<TaggedSlashFork> = Vec::new();
        for (rule, from_user) in user_slashforks
            .iter()
            .map(|rule| (rule, true))
            .chain(shipped.iter().map(|rule| (rule, false)))
        {
            match tagged.iter_mut().find(|t| &t.rule == rule) {
                Some(existing) => {
                    existing.from_user |= from_user;
                    existing.from_shipped |= !from_user;
                }
                None => tagged.push(TaggedSlashFork {
                    rule: rule.clone(),
                    from_user,
                    from_shipped: !from_user,
                }),
            }
        }

        // Sort by activation height. Exact duplicates are already merged above.
        tagged.sort_by_key(|t| t.rule.pow_activation_height);

        // Two *different* rules at the same pow height are a conflicting overlap.
        for pair in tagged.windows(2) {
            assert!(
                pair[0].rule.pow_activation_height != pair[1].rule.pow_activation_height,
                "conflicting slashfork rules at pow_activation_height {}: {:?} vs {:?}",
                pair[0].rule.pow_activation_height,
                pair[0].rule,
                pair[1].rule,
            );
        }

        // bft_certificate_height must be non-decreasing in this pow-sorted order, so
        // the two heights share one coherent order. Unlike pow_activation_height,
        // duplicates are allowed: several rules may be certified at the same BFT
        // height (the TFC then carries them all, in this canonical order).
        // PoW-only rules (NEVER) are skipped; see bft_height_inversion.
        if let Some((prev, next)) = bft_height_inversion(tagged.iter().map(|t| &t.rule)) {
            panic!(
                "incoherently ordered slashfork rules: the rule at pow_activation_height {} \
                 has bft_certificate_height {}, but a later rule (pow_activation_height {}) \
                 has bft_certificate_height {}; bft_certificate_height must be non-decreasing \
                 with pow_activation_height",
                prev.pow_activation_height,
                prev.bft_certificate_height,
                next.pow_activation_height,
                next.bft_certificate_height,
            );
        }

        // Neither source's rules may interleave with the other's.
        assert_contiguous(&tagged, |t| t.from_user, "user");
        assert_contiguous(&tagged, |t| t.from_shipped, "shipped");

        Self {
            rules: tagged.into_iter().map(|t| t.rule).collect(),
        }
    }

    /// wrap a list that is already canonical; no merging with [`shipped_slashforks`] and no validation
    pub fn from_canonical(rules: Vec<SlashForkConfig>) -> Self {
        debug_assert!(
            rules.windows(2).all(|pair| pair[0].pow_activation_height < pair[1].pow_activation_height),
            "from_canonical: pow_activation_height must be strictly increasing",
        );
        debug_assert!(
            bft_height_inversion(&rules).is_none(),
            "from_canonical: bft_certificate_height must be non-decreasing",
        );
        Self { rules }
    }

    /// The slashfork rules, sorted ascending by `pow_activation_height`.
    pub fn rules(&self) -> &[SlashForkConfig] {
        &self.rules
    }

    /// The most recent slashfork rule active at `pow_height`, i.e. the rule with
    /// the greatest `pow_activation_height` that is `<= pow_height`, or `None` if
    /// no slashfork has activated by that height.
    pub fn rule_active_at(&self, pow_height: BlockHeight64) -> Option<&SlashForkConfig> {
        // partition_point gives the count of rules with activation <= pow_height.
        let idx = self
            .rules
            .partition_point(|rule| rule.pow_activation_height <= pow_height);
        idx.checked_sub(1).map(|i| &self.rules[i])
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{catch_unwind, AssertUnwindSafe};

    use rand::{seq::{IndexedMutRandom, IndexedRandom, SliceRandom}, Rng, RngExt, SeedableRng};
    use rand_chacha::ChaCha20Rng;
    use zcash_primitives::bft::{BftHeight64, PubKeyID};

    use super::*;

    /// `rules` as one source of a merge might list them: in a random order, some of them twice.
    fn listed(rules: &[SlashForkConfig], rng: &mut ChaCha20Rng) -> Vec<SlashForkConfig> {
        let mut source = rules.to_vec();
        if !source.is_empty() && rng.random_bool(0.2) {
            source.push(source.choose(rng).unwrap().clone());
        }
        source.shuffle(rng);
        source.iter_mut().for_each(|rule| rule.terminated_finalizers.shuffle(rng));
        source
    }

    /// Random user and shipped rules, some of them conflicting, out of order by certificate height
    /// or interleaved. A merge gives every distinct rule once, by activation height, or panics
    /// exactly when a comparison of every pair and triple of rules finds one of those faults.
    #[test]
    fn a_merge_is_the_ordered_union_or_refuses() {
        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|seed| seed.parse().ok())
            .unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        let (mut merged, mut overlapping, mut conflicts, mut inversions, mut interleavings) = (0, 0, 0, 0, 0);

        for case in 0..3_000 {
            let (mut pow_height, mut bft_height) = (0u64, 0u64);
            let mut rules: Vec<SlashForkConfig> = (0..rng.random_range(0..10))
                .map(|_| {
                    pow_height += rng.random_range(1..5u64);
                    bft_height += rng.random_range(0..3u64);
                    let mut keys: Vec<PubKeyID> = (0..rng.random_range(1..4)).map(|_| PubKeyID(rng.random())).collect();
                    keys.sort();
                    SlashForkConfig {
                        pow_activation_height: BlockHeight64(pow_height),
                        bft_certificate_height: if rng.random_bool(0.25) { SlashForkConfig::NEVER } else { BftHeight64(bft_height) },
                        terminated_finalizers: keys,
                    }
                })
                .collect();
            if rules.len() > 1 && rng.random_bool(0.2) {
                let (a, b) = (rng.random_range(0..rules.len()), rng.random_range(0..rules.len()));
                let height = rules[a].bft_certificate_height;
                rules[a].bft_certificate_height = rules[b].bft_certificate_height;
                rules[b].bft_certificate_height = height;
            }

            let mut cuts: Vec<usize> = (0..4).map(|_| rng.random_range(0..=rules.len())).collect();
            cuts.sort();
            // The two sources overlap, one holds the other, they are apart, or each rule goes to
            // either or both by chance.
            let (user, shipped) = match rng.random_range(0..5) {
                0 => (rules[cuts[1]..cuts[3]].to_vec(), rules[cuts[0]..cuts[2]].to_vec()),
                1 => (rules[cuts[0]..cuts[3]].to_vec(), rules[cuts[1]..cuts[2]].to_vec()),
                2 => (rules[cuts[2]..cuts[3]].to_vec(), rules[cuts[0]..cuts[1]].to_vec()),
                3 => (rules[cuts[1]..].to_vec(), rules[..cuts[1]].to_vec()),
                _ => {
                    let (mut user, mut shipped) = (Vec::new(), Vec::new());
                    for rule in &rules {
                        let holders = rng.random_range(0..3);
                        if holders != 0 { user.push(rule.clone()); }
                        if holders != 1 { shipped.push(rule.clone()); }
                    }
                    (user, shipped)
                }
            };
            let (mut user, shipped) = (listed(&user, &mut rng), listed(&shipped, &mut rng));
            if !user.is_empty() && rng.random_bool(0.15) {
                user.choose_mut(&mut rng).unwrap().terminated_finalizers.push(PubKeyID(rng.random()));
            }

            let canonical = |rule: &SlashForkConfig| {
                let mut rule = rule.clone();
                rule.terminated_finalizers.sort();
                rule
            };
            let (from_user, from_shipped): (Vec<_>, Vec<_>) =
                (user.iter().map(canonical).collect(), shipped.iter().map(canonical).collect());
            let mut union: Vec<SlashForkConfig> = Vec::new();
            for rule in from_user.iter().chain(&from_shipped) {
                if !union.contains(rule) {
                    union.push(rule.clone());
                }
            }
            union.sort_by_key(|rule| rule.pow_activation_height);
            let pairs = || (0..union.len()).flat_map(|b| (0..b).map(move |a| (a, b)));
            let conflict = pairs().any(|(a, b)| union[a].pow_activation_height == union[b].pow_activation_height);
            let inversion = pairs().any(|(a, b)| {
                let (a, b) = (union[a].bft_certificate_height, union[b].bft_certificate_height);
                a != SlashForkConfig::NEVER && b != SlashForkConfig::NEVER && a > b
            });
            let interleaved = [&from_user, &from_shipped].iter().any(|source| {
                pairs().any(|(a, b)| {
                    source.contains(&union[a]) && source.contains(&union[b]) && union[a..b].iter().any(|rule| !source.contains(rule))
                })
            });

            let what = format!("seed {seed}, case {case}: user {user:?}, shipped {shipped:?}");
            let result = catch_unwind(AssertUnwindSafe(|| SlashForkSchedule::merge(user.clone(), shipped.clone())));
            if conflict || inversion || interleaved {
                assert!(result.is_err(), "merged a faulty schedule; {what}");
                conflicts += usize::from(conflict);
                inversions += usize::from(inversion);
                interleavings += usize::from(interleaved && !conflict && !inversion);
                continue;
            }
            let Ok(schedule) = result else { panic!("refused a sound schedule; {what}") };
            assert_eq!(schedule.rules(), &union[..], "{what}");
            assert_eq!(SlashForkSchedule::from_canonical(union.clone()), schedule, "{what}");
            for height in (0..=pow_height + 1).map(BlockHeight64) {
                let active = union.iter().filter(|rule| rule.pow_activation_height <= height).last();
                assert_eq!(schedule.rule_active_at(height), active, "height {height}; {what}");
            }
            merged += 1;
            overlapping += usize::from(from_user.iter().any(|rule| from_shipped.contains(rule)));
        }

        eprintln!("{merged} merged, {overlapping} of them overlapping; {conflicts} conflicts, {inversions} inversions, {interleavings} interleavings");
        assert!(merged >= 500 && overlapping >= 100 && conflicts >= 50 && inversions >= 50 && interleavings >= 50, "seed {seed}");
    }
}
