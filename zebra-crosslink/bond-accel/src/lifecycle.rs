//! Bonds between unbonding and withdrawal, shared by every model.
//!
//! An unbonding bond's value is fixed when it unbonds (`ASSUME_VALUE_FIXED_AT_UNBOND`): it stops
//! earning and stops counting toward its finalizer's stake, but the model still holds it until
//! it is withdrawn, and a slash can still burn it. `DECISION_UNBOND_FIXES_WHOLE_ZATS` records
//! why it is held as whole zats rather than as frozen shares.

use std::collections::BTreeMap;

/// One unbonding bond: its fixed value and the finalizer it was aimed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unbonding<F> {
    pub value: u64,
    pub fin: F,
}

/// Every unbonding bond, with their total for the ledger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unbondings<B, F> {
    map: BTreeMap<B, Unbonding<F>>,
    total: u128,
}

impl<B, F> Default for Unbondings<B, F> {
    fn default() -> Self {
        Unbondings { map: BTreeMap::new(), total: 0 }
    }
}

impl<B: Ord + Copy, F: Copy> Unbondings<B, F> {
    /// The bond starts unbonding with `value` fixed.
    pub fn begin(&mut self, bond: B, value: u64, fin: F) {
        let old = self.map.insert(bond, Unbonding { value, fin });
        assert!(old.is_none(), "a bond unbonds once");
        self.total += value as u128;
    }

    /// Removes the bond and returns its value: withdrawn to its owner, or burned by a slash.
    pub fn take(&mut self, bond: B) -> Option<u64> {
        let u = self.map.remove(&bond)?;
        self.total -= u.value as u128;
        Some(u.value)
    }

    pub fn get(&self, bond: B) -> Option<Unbonding<F>> {
        self.map.get(&bond).copied()
    }

    /// Puts an entry back as it was, for undoing a block.
    pub fn restore(&mut self, bond: B, old: Option<Unbonding<F>>) {
        if let Some(u) = self.map.remove(&bond) {
            self.total -= u.value as u128;
        }
        if let Some(u) = old {
            self.total += u.value as u128;
            self.map.insert(bond, u);
        }
    }

    pub fn total(&self) -> u128 {
        self.total
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}
