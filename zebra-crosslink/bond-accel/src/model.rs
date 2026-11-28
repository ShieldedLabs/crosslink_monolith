//! The interface every model implements, so all of them run over the same workload.

/// A bond, as the workload names it. Ordered as the node orders bond keys.
pub type BondId = u32;
/// A finalizer, as the workload names it. Ordered as the node orders finalizer keys.
pub type FinId = u32;

/// Value accounting a model reports, for the runner's conservation check:
/// `held + burned + paid_out == principal_in + issued`, and every value read is within `held`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ledger {
    /// Zats the model holds for bonds and banks, including dust it keeps unassigned.
    pub held: u128,
    /// Zats burned: unpaid pools, burned dust, pool remnants with no holder left, slashes.
    pub burned: u128,
}

pub trait Model {
    fn name(&self) -> String;

    fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId);
    fn retarget(&mut self, bond: BondId, to: FinId);
    /// The bond stops earning; returns its value, which is now fixed and leaves the model.
    fn unbond(&mut self, bond: BondId) -> u64;
    /// A slash burns the bond; returns the value burned (counted in [`Ledger::burned`]).
    fn burn(&mut self, bond: BondId) -> u64;
    /// Pays one block's PoS total.
    fn pay(&mut self, pos_total: u64);
    /// Which roster finalizers missed the next block's signature. Models that do not implement
    /// a participation rule ignore it.
    fn set_absence(&mut self, absence: crate::policy::Absence) {
        let _ = absence;
    }

    /// An active bond's value now.
    fn value(&self, bond: BondId) -> u64;
    /// A finalizer's bank now.
    fn bank(&self, finalizer: FinId) -> u64;
    /// Every finalizer with stake: active bonds aimed at it plus its bank. Any order.
    fn stakes(&self) -> Vec<(FinId, u64)>;
    fn ledger(&self) -> Ledger;

    /// Cost proxy: entries (bonds, banks, pools, finalizers) read or written by `pay` so far.
    fn pay_work(&self) -> u64;
    /// Multiplications that did not fit u128 and took the wide path, so far.
    fn wide_ops(&self) -> u64 {
        0
    }
    /// The first numerical failure the model detected, if any. Models record and carry on
    /// rather than panic: release builds abort on panic, which would end the whole survey.
    fn failure(&self) -> Option<String> {
        None
    }
    /// State entries written so far (a bond, a finalizer, a pool scalar), by payouts and actions:
    /// what an undo log for reorgs would have to record.
    fn writes(&self) -> u64 {
        0
    }
    /// Model-specific counters worth showing beside its results.
    fn counters(&self) -> String {
        String::new()
    }

    /// The active roster: the top `n` by stake, ties to the larger key, as the node ranks it.
    fn roster(&self, n: usize) -> Vec<FinId> {
        rank(self.stakes(), n)
    }
}

/// Ranks `(finalizer, stake)` as the node does: descending `(stake, key)`, first `n`.
pub fn rank(stakes: Vec<(FinId, u64)>, n: usize) -> Vec<FinId> {
    let mut ranked: Vec<(u64, FinId)> = stakes.into_iter().map(|(f, s)| (s, f)).collect();
    ranked.sort_by_key(|&(stake, f)| std::cmp::Reverse((stake, f)));
    ranked.into_iter().take(n).map(|(_, f)| f).collect()
}
