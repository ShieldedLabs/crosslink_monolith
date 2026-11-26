//! The ideal every model is measured against: the policy's division done in fixed point with
//! [`FRAC_BITS`] fractional bits, eagerly per earner, with no dust. Its own error is at most one
//! unit in `2^-FRAC_BITS` zats per division, far below the zat errors being measured; "exact"
//! below means that, not arbitrary precision. O(bonds) per block with big integers, so it is for
//! small workloads.

use std::collections::{BTreeMap, BTreeSet};

use num_bigint::BigUint;
use num_traits::{ToPrimitive, Zero};

use crate::model::{BondId, FinId};
use crate::policy::{BankEarns, Commission, Policy, COMMISSION_DIVISOR};

pub const FRAC_BITS: u32 = 192;

/// A value from the reference: `whole` zats plus `frac` in `[0, 1)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exact {
    pub whole: u64,
    pub frac: f64,
}

impl Exact {
    pub(crate) fn of(v: &BigUint) -> Exact {
        let whole = (v >> FRAC_BITS).to_u64().expect("reference values are within MAX_MONEY");
        let low: BigUint = v - (BigUint::from(whole) << FRAC_BITS);
        // The top 53 fractional bits are all an f64 can hold.
        let frac = (low >> (FRAC_BITS - 53)).to_u64().expect("53 bits fit u64") as f64 / (1u64 << 53) as f64;
        Exact { whole, frac }
    }

    /// `model - self`, in zats.
    pub fn error_of(&self, model: u64) -> f64 {
        (model as i128 - self.whole as i128) as f64 - self.frac
    }
}

/// What the runner needs from an ideal: the same actions as a model, with exact answers.
pub trait Ideal {
    fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId);
    fn retarget(&mut self, bond: BondId, to: FinId);
    /// Removes the bond (unbond or burn) and returns its exact value.
    fn remove(&mut self, bond: BondId) -> Exact;
    fn pay(&mut self, pos_total: u64);
    fn value(&self, bond: BondId) -> Exact;
    fn bank(&self, finalizer: FinId) -> Exact;
    fn bond_ids(&self) -> Vec<BondId>;
    fn finalizer_ids(&self) -> Vec<FinId>;
    fn stakes(&self) -> BTreeMap<FinId, f64>;
    fn roster(&self) -> Vec<FinId>;
}

#[derive(Clone, Debug)]
pub struct Reference {
    policy: Policy,
    bonds: BTreeMap<BondId, (BigUint, FinId)>,
    banks: BTreeMap<FinId, BigUint>,
    last_roster: BTreeSet<FinId>,
}

fn fixed(zats: u64) -> BigUint {
    BigUint::from(zats) << FRAC_BITS
}

impl Reference {
    pub fn new(policy: Policy) -> Self {
        Reference { policy, bonds: BTreeMap::new(), banks: BTreeMap::new(), last_roster: BTreeSet::new() }
    }

    pub fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId) {
        self.bonds.insert(bond, (fixed(amount), finalizer));
    }

    pub fn retarget(&mut self, bond: BondId, to: FinId) {
        self.bonds.get_mut(&bond).expect("the workload retargets only active bonds").1 = to;
    }

    /// Removes the bond (unbond or burn) and returns its exact value.
    pub fn remove(&mut self, bond: BondId) -> Exact {
        Exact::of(&self.bonds.remove(&bond).expect("the workload removes only active bonds").0)
    }

    pub fn value(&self, bond: BondId) -> Exact {
        Exact::of(&self.bonds[&bond].0)
    }

    pub fn bank(&self, finalizer: FinId) -> Exact {
        self.banks.get(&finalizer).map(Exact::of).unwrap_or(Exact { whole: 0, frac: 0.0 })
    }

    pub fn bond_ids(&self) -> Vec<BondId> {
        self.bonds.keys().copied().collect()
    }

    pub fn finalizer_ids(&self) -> Vec<FinId> {
        let mut ids: BTreeSet<FinId> = self.bonds.values().map(|(_, f)| *f).collect();
        ids.extend(self.banks.keys().copied());
        ids.into_iter().collect()
    }

    fn stake_map(&self) -> BTreeMap<FinId, BigUint> {
        let mut stakes: BTreeMap<FinId, BigUint> = BTreeMap::new();
        for (amount, f) in self.bonds.values() {
            *stakes.entry(*f).or_default() += amount;
        }
        for (f, bank) in &self.banks {
            if !bank.is_zero() && (self.policy.idle_bank_counts || self.last_roster.contains(f)) {
                *stakes.entry(*f).or_default() += bank;
            }
        }
        stakes
    }

    /// Every finalizer's exact stake, in zats.
    pub fn stakes(&self) -> BTreeMap<FinId, f64> {
        self.stake_map().into_iter().map(|(f, s)| (f, { let e = Exact::of(&s); e.whole as f64 + e.frac })).collect()
    }

    /// The roster ranked by exact stake, ties to the larger key.
    pub fn roster(&self) -> Vec<FinId> {
        let mut ranked: Vec<(BigUint, FinId)> = self.stake_map().into_iter().map(|(f, s)| (s, f)).collect();
        ranked.sort_by(|a, b| b.cmp(a));
        ranked.into_iter().take(self.policy.roster_n).map(|(_, f)| f).collect()
    }

    pub fn pay(&mut self, pos_total: u64) {
        let stakes = self.stake_map();
        let roster = self.roster();
        let in_roster: BTreeSet<FinId> = roster.iter().copied().collect();
        self.last_roster = in_roster.clone();
        let total_fixed = fixed(pos_total);
        let (earner_pool, finalizer_pool) = match self.policy.commission {
            Commission::PerBondToRosterTarget => (total_fixed, BigUint::zero()),
            Commission::RosterByStake | Commission::RosterEqual => {
                // The policy's own split, `floor(R / 10)` as the node does it: one rounding per
                // block, part of the rule rather than of any structure, so the ideal applies it too.
                let fp = fixed(pos_total / COMMISSION_DIVISOR);
                (&total_fixed - &fp, fp)
            }
        };

        let bank_earns = |f: &FinId, bank: &BigUint| {
            !bank.is_zero()
                && match self.policy.bank_earns {
                    BankEarns::RosterOnly => in_roster.contains(f),
                    BankEarns::Always => true,
                    BankEarns::Never => false,
                }
        };
        let earning_banks: Vec<FinId> = self.banks.iter().filter(|(f, b)| bank_earns(f, b)).map(|(f, _)| *f).collect();
        let total: BigUint = self.bonds.values().map(|(a, _)| a).sum::<BigUint>() + earning_banks.iter().map(|f| &self.banks[f]).sum::<BigUint>();

        let earner_pool = {
            let min_ok = self.policy.min_stake.map_or(true, |m| total >= fixed(m));
            match (min_ok, self.policy.rate_cap) {
                (false, _) => BigUint::zero(),
                (true, Some((num, den))) => earner_pool.min(&total * num / den),
                (true, None) => earner_pool,
            }
        };
        if !total.is_zero() {
            let mut commissions: Vec<(FinId, BigUint)> = Vec::new();
            for (amount, f) in self.bonds.values_mut() {
                let reward = &*amount * &earner_pool / &total;
                if self.policy.commission == Commission::PerBondToRosterTarget && in_roster.contains(f) {
                    let commission = &reward / COMMISSION_DIVISOR;
                    *amount += &reward - &commission;
                    commissions.push((*f, commission));
                } else {
                    *amount += reward;
                }
            }
            for f in &earning_banks {
                let bank = self.banks.get_mut(f).expect("earning banks exist");
                let reward = &*bank * &earner_pool / &total;
                *bank += reward;
            }
            for (f, c) in commissions {
                *self.banks.entry(f).or_default() += c;
            }
        }

        if self.policy.commission != Commission::PerBondToRosterTarget {
            let weights: Vec<(FinId, BigUint)> = roster
                .iter()
                .map(|f| (*f, if self.policy.commission == Commission::RosterByStake { stakes[f].clone() } else { BigUint::from(1u8) }))
                .collect();
            let wtotal: BigUint = weights.iter().map(|(_, w)| w).sum();
            if !wtotal.is_zero() {
                for (f, w) in weights {
                    *self.banks.entry(f).or_default() += w * &finalizer_pool / &wtotal;
                }
            }
        }
    }
}

impl Ideal for Reference {
    fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId) {
        Reference::create(self, bond, amount, finalizer)
    }
    fn retarget(&mut self, bond: BondId, to: FinId) {
        Reference::retarget(self, bond, to)
    }
    fn remove(&mut self, bond: BondId) -> Exact {
        Reference::remove(self, bond)
    }
    fn pay(&mut self, pos_total: u64) {
        Reference::pay(self, pos_total)
    }
    fn value(&self, bond: BondId) -> Exact {
        Reference::value(self, bond)
    }
    fn bank(&self, finalizer: FinId) -> Exact {
        Reference::bank(self, finalizer)
    }
    fn bond_ids(&self) -> Vec<BondId> {
        Reference::bond_ids(self)
    }
    fn finalizer_ids(&self) -> Vec<FinId> {
        Reference::finalizer_ids(self)
    }
    fn stakes(&self) -> BTreeMap<FinId, f64> {
        Reference::stakes(self)
    }
    fn roster(&self) -> Vec<FinId> {
        Reference::roster(self)
    }
}
