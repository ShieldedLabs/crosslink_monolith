//! The baseline: every block, every earner's share is computed and added to it, O(bonds) per
//! block. With [`Dust::ToBiggest`] this is the node's `update_bonds_with_pos_issuance` (both the
//! FeaturenetUpgrade1 rule and the legacy rule); `tests/real_code.rs` checks that block by
//! block. The other dust modes change only what happens to the leftover.

use std::collections::{BTreeMap, BTreeSet};

use crate::lifecycle::Unbondings;
use crate::model::{rank, BondId, FinId, Ledger, Model};
use crate::policy::{Absence, BankEarns, Commission, Dust, Participation, Policy, COMMISSION_DIVISOR};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Earner {
    // Declared first so bonds order before banks, as the node's tie-break has it.
    Bond(BondId),
    Bank(FinId),
}

#[derive(Clone, Debug)]
pub struct Eager {
    policy: Policy,
    dust: Dust,
    /// Active bonds: amount and target.
    bonds: BTreeMap<BondId, (u64, FinId)>,
    banks: BTreeMap<FinId, u64>,
    /// Bonds ever created: the node's payout loop walks all of them, so its cost does too.
    ever_created: u64,
    burned: u128,
    work: u64,
    last_roster: BTreeSet<FinId>,
    writes: u64,
    absence: Absence,
    unbondings: Unbondings<BondId, FinId>,
}

impl Eager {
    pub fn new(policy: Policy, dust: Dust) -> Self {
        assert!(dust != Dust::ToPool, "an eager model has no pool to leave dust in");
        assert!(policy.compound_period.is_none(), "the eager model compounds every block");
        Eager { policy, dust, bonds: BTreeMap::new(), banks: BTreeMap::new(), ever_created: 0, burned: 0, work: 0, last_roster: BTreeSet::new(), writes: 0, absence: Absence::default(), unbondings: Unbondings::default() }
    }

    fn remove_active(&mut self, bond: BondId) -> (u64, FinId) {
        self.writes += 1;
        self.bonds.remove(&bond).expect("the workload removes only active bonds")
    }

    fn stake_map(&self) -> BTreeMap<FinId, u64> {
        let mut stakes = BTreeMap::new();
        for &(amount, f) in self.bonds.values() {
            *stakes.entry(f).or_insert(0) += amount;
        }
        for (&f, &bank) in &self.banks {
            if bank != 0 && (self.policy.idle_bank_counts || self.last_roster.contains(&f)) {
                *stakes.entry(f).or_insert(0) += bank;
            }
        }
        stakes
    }

    /// Splits `pool` over `weights` by floor division and disposes of the leftover by
    /// `self.dust`. `biggest` is the index that [`Dust::ToBiggest`] pays.
    fn split<K: Ord + Copy>(&mut self, pool: u64, weights: &[(K, u64)], biggest: usize) -> Vec<u64> {
        let total: u128 = weights.iter().map(|&(_, w)| w as u128).sum();
        // Each share is at most `pool`, so it fits u64.
        let mut shares: Vec<u64> = weights.iter().map(|&(_, w)| (w as u128 * pool as u128 / total) as u64).collect();
        let remainder = pool - shares.iter().sum::<u64>();
        match self.dust {
            Dust::ToBiggest => shares[biggest] += remainder,
            Dust::Burn | Dust::ToPool => self.burned += remainder as u128,
            Dust::LargestRemainder => {
                let mut order: Vec<usize> = (0..weights.len()).collect();
                order.sort_by_key(|&i| (std::cmp::Reverse(weights[i].1 as u128 * pool as u128 % total), weights[i].0));
                // The remainder is less than the number of weights, so each gets at most one.
                for &i in order.iter().take(remainder as usize) {
                    shares[i] += 1;
                }
            }
        }
        shares
    }
}

impl Model for Eager {
    fn name(&self) -> String {
        format!("eager/{:?}", self.dust)
    }

    fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId) {
        self.writes += 1;
        self.bonds.insert(bond, (amount, finalizer));
        self.ever_created += 1;
    }

    fn retarget(&mut self, bond: BondId, to: FinId) {
        self.writes += 1;
        self.bonds.get_mut(&bond).expect("the workload retargets only active bonds").1 = to;
    }

    fn unbond(&mut self, bond: BondId) -> u64 {
        let (value, f) = self.remove_active(bond);
        self.unbondings.begin(bond, value, f);
        value
    }

    fn withdraw(&mut self, bond: BondId) -> u64 {
        self.writes += 1;
        self.unbondings.take(bond).expect("the workload withdraws only unbonding bonds")
    }

    fn burn(&mut self, bond: BondId) -> u64 {
        let value = match self.unbondings.take(bond) {
            Some(value) => value,
            None => self.remove_active(bond).0,
        };
        self.burned += value as u128;
        value
    }

    fn convert(&mut self, bond: BondId, finalizer: FinId, amount: u64) {
        let bank = self.banks.get_mut(&finalizer).expect("the caller checked the bank covers the conversion");
        *bank = bank.checked_sub(amount).expect("the caller checked the bank covers the conversion");
        self.create(bond, amount, finalizer);
    }

    fn pay(&mut self, pos_total: u64) {
        let stakes = self.stake_map();
        self.work += self.ever_created + self.banks.len() as u64 + stakes.len() as u64;
        let roster = rank(stakes.iter().map(|(&f, &s)| (f, s)).collect(), self.policy.roster_n);
        let in_roster: BTreeSet<FinId> = roster.iter().copied().collect();
        self.last_roster = in_roster.clone();
        let absence = self.absence;
        let participation = self.policy.participation;
        let roster_set = in_roster.clone();
        let missed = move |f: &FinId| participation != Participation::Ignored && roster_set.contains(f) && absence.absent(*f);
        let forfeits = |f: &FinId| participation == Participation::ForfeitNonSigners && missed(f);

        let (earner_pool, finalizer_pool) = match self.policy.commission {
            Commission::PerBondToRosterTarget => (pos_total, 0),
            Commission::RosterByStake | Commission::RosterEqual => {
                let fp = pos_total / COMMISSION_DIVISOR;
                (pos_total - fp, fp)
            }
        };

        let bank_earns = |f: &FinId, bank: u64| {
            bank != 0
                && match self.policy.bank_earns {
                    BankEarns::RosterOnly => in_roster.contains(f),
                    BankEarns::Always => true,
                    BankEarns::Never => false,
                }
        };
        let mut earners: Vec<(Earner, u64)> = self.bonds.iter().map(|(&b, &(amount, _))| (Earner::Bond(b), amount)).collect();
        earners.extend(self.banks.iter().filter(|(f, &bank)| bank_earns(f, bank)).map(|(&f, &bank)| (Earner::Bank(f), bank)));
        let total: u128 = earners.iter().map(|&(_, a)| a as u128).sum();

        if earners.is_empty() || total == 0 {
            self.burned += earner_pool as u128;
        } else {
            // Largest amount; ties to bonds before banks, then the smaller key.
            let biggest = (0..earners.len()).max_by_key(|&i| (earners[i].1, std::cmp::Reverse(earners[i].0))).expect("earners is not empty");
            let payable = self.policy.payable(earner_pool, total);
            self.burned += (earner_pool - payable) as u128;
            let rewards = self.split(payable, &earners, biggest);
            self.writes += rewards.iter().filter(|&&r| r > 0).count() as u64;
            for (&(earner, _), &reward) in earners.iter().zip(&rewards) {
                match earner {
                    Earner::Bond(b) => {
                        let f = self.bonds[&b].1;
                        if forfeits(&f) {
                            self.burned += reward as u128;
                            continue;
                        }
                        let (amount, _) = self.bonds.get_mut(&b).expect("earners lists active bonds");
                        let commission = if self.policy.commission == Commission::PerBondToRosterTarget && in_roster.contains(&f) && !missed(&f) {
                            reward / COMMISSION_DIVISOR
                        } else {
                            0
                        };
                        *amount += reward - commission;
                        if commission > 0 {
                            *self.banks.entry(f).or_insert(0) += commission;
                        }
                    }
                    Earner::Bank(f) => *self.banks.entry(f).or_insert(0) += reward,
                }
            }
        }

        if self.policy.commission != Commission::PerBondToRosterTarget {
            let weights: Vec<(FinId, u64)> = roster
                .iter()
                .filter(|f| !missed(f))
                .map(|f| (*f, if self.policy.commission == Commission::RosterByStake { stakes[f] } else { 1 }))
                .collect();
            if weights.iter().all(|&(_, w)| w == 0) {
                self.burned += finalizer_pool as u128;
            } else {
                // The roster is sorted biggest first, so the node's remainder goes to index 0.
                let rewards = self.split(finalizer_pool, &weights, 0);
                self.writes += weights.len() as u64;
                for (&(f, _), &reward) in weights.iter().zip(&rewards) {
                    *self.banks.entry(f).or_insert(0) += reward;
                }
            }
        }
    }

    fn value(&self, bond: BondId) -> u64 {
        self.bonds[&bond].0
    }

    fn unbonding(&self, bond: BondId) -> Option<u64> {
        self.unbondings.get(bond).map(|u| u.value)
    }

    fn bank(&self, finalizer: FinId) -> u64 {
        self.banks.get(&finalizer).copied().unwrap_or(0)
    }

    fn stakes(&self) -> Vec<(FinId, u64)> {
        self.stake_map().into_iter().collect()
    }

    fn ledger(&self) -> Ledger {
        let held = self.bonds.values().map(|&(a, _)| a as u128).sum::<u128>() + self.banks.values().map(|&b| b as u128).sum::<u128>() + self.unbondings.total();
        Ledger { held, burned: self.burned }
    }

    fn pay_work(&self) -> u64 {
        self.work
    }

    fn writes(&self) -> u64 {
        self.writes
    }

    fn set_absence(&mut self, absence: Absence) {
        self.absence = absence;
    }
}
