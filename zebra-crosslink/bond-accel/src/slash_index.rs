//! Finding the bonds a slash burns without scanning every bond.
//!
//! A slash of finalizer `f` at height `h` burns every active bond that was delegated to `f` at
//! any height in `[h - window, h]` (`ASSUME_SLASH_BURNS_WHOLE_BONDS`; the window reaches back
//! two staking days, OV:509). That is the bonds aimed at `f` now, plus those that redelegated
//! away from `f` inside the window. The node finds them with a scan of every bond ever created
//! plus the window's transactions (`zebra_db/slashing.rs`). The node also empties `f`'s bank
//! (`burn_finalizer_banks` in zebra-state's `service.rs`), which no model here does yet.
//!
//! [`SlashIndex`] keeps, per finalizer, its current members and a log of departures pruned
//! once they fall out of the window. A burn costs O(bonds burned + departures in the window);
//! an action costs O(log). [`BruteSlash`] keeps every bond's full targeting history and scans
//! it, as the definition reads; `tests/slash_index.rs` checks the two agree.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::model::{BondId, FinId};

#[derive(Clone, Debug, Default)]
pub struct SlashIndex {
    window: u32,
    members: BTreeMap<FinId, BTreeSet<BondId>>,
    /// `(height the bond left, bond)`, oldest first.
    departed: BTreeMap<FinId, VecDeque<(u32, BondId)>>,
    target: BTreeMap<BondId, FinId>,
    /// Departure entries scanned by burns so far, a cost proxy.
    pub scanned: u64,
}

impl SlashIndex {
    pub fn new(window: u32) -> Self {
        SlashIndex { window, ..Default::default() }
    }

    pub fn create(&mut self, bond: BondId, f: FinId) {
        self.members.entry(f).or_default().insert(bond);
        self.target.insert(bond, f);
    }

    pub fn redelegate(&mut self, bond: BondId, to: FinId, h: u32) {
        let from = self.target.insert(bond, to).expect("redelegated bonds are active");
        if from == to {
            return;
        }
        self.members.get_mut(&from).expect("a bond's finalizer lists it").remove(&bond);
        self.departed.entry(from).or_default().push_back((h, bond));
        self.members.entry(to).or_default().insert(bond);
    }

    /// The bond leaves (unbond, withdraw or burn): it can no longer be burned.
    pub fn remove(&mut self, bond: BondId) {
        let f = self.target.remove(&bond).expect("removed bonds are active");
        self.members.get_mut(&f).expect("a bond's finalizer lists it").remove(&bond);
    }

    /// Drops departures that have fallen out of the window at height `h`.
    pub fn prune(&mut self, h: u32) {
        let oldest = h.saturating_sub(self.window);
        for log in self.departed.values_mut() {
            while log.front().is_some_and(|&(left, _)| left < oldest) {
                log.pop_front();
            }
        }
        self.departed.retain(|_, log| !log.is_empty());
    }

    /// Every active bond delegated to `f` at some height in `[h - window, h]`.
    pub fn burn_set(&mut self, f: FinId, h: u32) -> BTreeSet<BondId> {
        let oldest = h.saturating_sub(self.window);
        let mut set: BTreeSet<BondId> = self.members.get(&f).cloned().unwrap_or_default();
        if let Some(log) = self.departed.get(&f) {
            for &(left, bond) in log.iter().rev() {
                self.scanned += 1;
                if left < oldest {
                    break;
                }
                if self.target.contains_key(&bond) {
                    set.insert(bond);
                }
            }
        }
        set
    }

    /// Entries held: members plus departures still in the window.
    pub fn entries(&self) -> usize {
        self.members.values().map(BTreeSet::len).sum::<usize>() + self.departed.values().map(VecDeque::len).sum::<usize>()
    }
}

/// The definition, literally: every bond's full targeting history, scanned on each burn.
#[derive(Clone, Debug, Default)]
pub struct BruteSlash {
    window: u32,
    /// Per bond: `(height from, finalizer)` for every finalizer it has targeted, and whether it is active.
    history: BTreeMap<BondId, (Vec<(u32, FinId)>, bool)>,
}

impl BruteSlash {
    pub fn new(window: u32) -> Self {
        BruteSlash { window, ..Default::default() }
    }

    pub fn create(&mut self, bond: BondId, f: FinId, h: u32) {
        self.history.insert(bond, (vec![(h, f)], true));
    }

    pub fn redelegate(&mut self, bond: BondId, to: FinId, h: u32) {
        self.history.get_mut(&bond).expect("redelegated bonds exist").0.push((h, to));
    }

    pub fn remove(&mut self, bond: BondId) {
        self.history.get_mut(&bond).expect("removed bonds exist").1 = false;
    }

    pub fn burn_set(&self, f: FinId, h: u32) -> BTreeSet<BondId> {
        let oldest = h.saturating_sub(self.window);
        let mut set = BTreeSet::new();
        for (&bond, (targets, active)) in &self.history {
            if !active {
                continue;
            }
            // Target i covers heights [from_i, from_{i+1}]: a redelegate at height t means the
            // bond was delegated to the old finalizer at t too, as the index counts it.
            for (i, &(from, target)) in targets.iter().enumerate() {
                let until = targets.get(i + 1).map_or(u32::MAX, |&(next, _)| next);
                if target == f && from <= h && until >= oldest {
                    set.insert(bond);
                }
            }
        }
        set
    }
}
