//! A cumulative multiplicative index, as Aave's liquidity index: a bond stores its principal and
//! the index when it joined, and is worth `floor(principal * index_now / index_then)`. Each block
//! the index grows by `floor(index * reward / total)`, where `total` is the ledger total of bond
//! value, so the index's rounding is per block (relative error `2^-frac_bits` each time) while a
//! share pool's is per mint and per settlement.
//!
//! A finalizer's stake needs the sum of its bonds' `principal / index_then`, kept as a
//! fixed-point weight with `frac_bits +` [`WEIGHT_HEADROOM`] fractional bits (at most 127), so a
//! weight floors to zero only once the index has grown `2^WEIGHT_HEADROOM`-fold; that sum is a share count in all
//! but name, so this model is the share pool with exact per-bond shares and approximate
//! per-finalizer ones. Banks stay outside (it does not support [`BankEarns::Always`]), and the
//! roster is re-ranked by a scan each block.

use std::collections::{BTreeMap, BTreeSet};

use crate::assumptions::*;
use crate::lifecycle::Unbondings;
use crate::model::{rank, BondId, FinId, Ledger, Model};
use crate::policy::{BankEarns, Commission, Dust, Policy, COMMISSION_DIVISOR};
use crate::wide::{checked_mul_div, mul_div};

pub const WEIGHT_HEADROOM: u32 = 48;

#[derive(Clone, Debug)]
pub struct Index {
    policy: Policy,
    dust: Dust,
    frac_bits: u32,
    weight_bits: u32,
    index: u128,
    /// Ledger total of bond value: principals in, rewards credited, values settled out.
    total: u128,
    /// Active bonds: principal, index at entry, target.
    bonds: BTreeMap<BondId, (u64, u128, FinId)>,
    fin_weight: BTreeMap<FinId, u128>,
    banks: BTreeMap<FinId, u64>,
    burned: u128,
    work: u64,
    wide: u64,
    failure: Option<String>,
    unbondings: Unbondings<BondId, FinId>,
}

impl Index {
    pub fn new(policy: Policy, dust: Dust, frac_bits: u32) -> Self {
        assert!(matches!(dust, Dust::ToPool | Dust::Burn), "an index keeps dust in its total or burns it");
        assert!(policy.commission != Commission::PerBondToRosterTarget, "one index needs one rate for every bond");
        assert!(policy.bank_earns != BankEarns::Always, "this model keeps banks outside the index");
        assert!(policy.idle_bank_counts, "this model counts every bank toward stake");
        assert!(policy.participation == crate::policy::Participation::Ignored, "this model ignores participation");
        assert!(frac_bits < 120, "the index starts at 2^frac_bits and must have room to grow in u128");
        Index {
            policy,
            dust,
            frac_bits,
            weight_bits: (frac_bits + WEIGHT_HEADROOM).min(127),
            index: 1 << frac_bits,
            total: 0,
            bonds: BTreeMap::new(),
            fin_weight: BTreeMap::new(),
            banks: BTreeMap::new(),
            burned: 0,
            work: 0,
            wide: 0,
            failure: None,
            unbondings: Unbondings::default(),
        }
    }

    fn fail(&mut self, what: String) {
        self.failure.get_or_insert(what);
    }

    fn weight(&mut self, principal: u64, entry: u128) -> u128 {
        mul_div(principal as u128, 1 << self.weight_bits, entry, &mut self.wide)
    }

    fn bond_value(&self, principal: u64, entry: u128, wide: &mut u64) -> u64 {
        u64::try_from(mul_div(principal as u128, self.index, entry, wide)).expect("a bond's value is within MAX_MONEY")
    }

    fn stake_of(&self, f: FinId) -> u64 {
        let w = self.fin_weight.get(&f).copied().unwrap_or(0);
        let pooled = u64::try_from(mul_div(w, self.index, 1 << self.weight_bits, &mut 0)).expect("a stake is within MAX_MONEY");
        pooled + self.banks.get(&f).copied().unwrap_or(0)
    }

    fn add_weight(&mut self, f: FinId, w: u128) {
        if w == 0 {
            let (index, bits) = (self.index, self.weight_bits);
            self.fail(format!("a bond's weight floored to 0 (index {index:#x} > 2^{bits} * principal): its voting power is lost"));
            return;
        }
        *self.fin_weight.entry(f).or_insert(0) += w;
    }

    fn sub_weight(&mut self, f: FinId, w: u128) {
        if w == 0 {
            return;
        }
        let e = self.fin_weight.get_mut(&f).expect("a bond with non-zero weight added it to its finalizer");
        *e -= w;
        if *e == 0 {
            self.fin_weight.remove(&f);
        }
    }

    /// Removes an active bond and settles it: its value and finalizer.
    fn remove_active(&mut self, bond: BondId) -> (u64, FinId) {
        let () = ASSUME_VALUE_FIXED_AT_UNBOND;
        let (p, e, f) = self.bonds.remove(&bond).expect("the workload unbonds only active bonds");
        let w = self.weight(p, e);
        self.sub_weight(f, w);
        let mut wide = self.wide;
        let value = self.bond_value(p, e, &mut wide);
        self.wide = wide;
        if value as u128 > self.total {
            let total = self.total;
            self.fail(format!("overdrawn: a bond settled at {value} with {total} left for all bonds"));
        }
        self.total = self.total.saturating_sub(value as u128);
        if self.bonds.is_empty() && self.total > 0 {
            self.burned += self.total;
            self.total = 0;
        }
        (value, f)
    }
}

impl Model for Index {
    fn name(&self) -> String {
        format!("index/q{}/{:?}", self.frac_bits, self.dust)
    }

    fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId) {
        let () = ASSUME_BOND_PRINCIPAL_FIXED_BETWEEN_ACTIONS;
        self.bonds.insert(bond, (amount, self.index, finalizer));
        let w = self.weight(amount, self.index);
        self.add_weight(finalizer, w);
        self.total += amount as u128;
    }

    fn redelegate(&mut self, bond: BondId, to: FinId) {
        let (p, e, from) = self.bonds[&bond];
        self.bonds.insert(bond, (p, e, to));
        let w = self.weight(p, e);
        self.sub_weight(from, w);
        self.add_weight(to, w);
    }


    fn unbond(&mut self, bond: BondId) -> u64 {
        let (value, f) = self.remove_active(bond);
        self.unbondings.begin(bond, value, f);
        value
    }

    fn withdraw(&mut self, bond: BondId) -> u64 {
        self.unbondings.take(bond).expect("the workload withdraws only unbonding bonds")
    }

    fn burn(&mut self, bond: BondId) -> u64 {
        let () = ASSUME_SLASH_BURNS_WHOLE_BONDS;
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
        let () = ASSUME_POS_TOTAL_INDEPENDENT_OF_BONDS;
        let () = ASSUME_UNIFORM_RATE_ACROSS_BONDS;
        let () = ASSUME_REWARDS_COMPOUND_INTO_STAKE;
        let () = ASSUME_ROUNDING_AT_SETTLEMENT;
        let fp = pos_total / COMMISSION_DIVISOR;
        let bp = pos_total - fp;

        let mut finalizers: BTreeSet<FinId> = self.fin_weight.keys().copied().collect();
        finalizers.extend(self.banks.iter().filter(|(_, &b)| b != 0).map(|(&f, _)| f));
        self.work += finalizers.len() as u64;
        let stakes: BTreeMap<FinId, u64> = finalizers.into_iter().map(|f| (f, self.stake_of(f))).collect();
        let roster = rank(stakes.iter().map(|(&f, &s)| (f, s)).collect(), self.policy.roster_n);

        let outside: Vec<FinId> = match self.policy.bank_earns {
            BankEarns::RosterOnly => roster.iter().copied().filter(|f| self.banks.get(f).copied().unwrap_or(0) != 0).collect(),
            BankEarns::Always | BankEarns::Never => Vec::new(),
        };
        let earning: u128 = self.total + outside.iter().map(|f| self.banks[f] as u128).sum::<u128>();
        self.work += 1 + outside.len() as u64;
        let payable = self.policy.payable(bp, earning);
        self.burned += (bp - payable) as u128;
        let bp = payable;
        if earning == 0 {
            self.burned += bp as u128;
        } else {
            let mut paid = 0u64;
            for f in &outside {
                // At most `bp`, so it fits u64.
                let reward = mul_div(self.banks[f] as u128, bp as u128, earning, &mut self.wide) as u64;
                *self.banks.get_mut(f).expect("outside banks exist") += reward;
                paid += reward;
            }
            let mut to_bonds = mul_div(self.total, bp as u128, earning, &mut self.wide) as u64;
            let dust = bp - paid - to_bonds;
            if self.dust == Dust::ToPool && self.total > 0 {
                to_bonds += dust;
            } else {
                self.burned += dust as u128;
            }
            if self.total > 0 {
                // The index is the reciprocal of a share price and has no rescaling: it grows by
                // (1 + reward / total) a block without bound while stake stays tiny. Report the
                // overflow rather than wrap; the share pool's `rescale_bits` is the fix.
                let grown = checked_mul_div(self.index, to_bonds as u128, self.total, &mut self.wide).and_then(|g| self.index.checked_add(g));
                match grown {
                    Some(index) => self.index = index,
                    None => {
                        self.index = u128::MAX;
                        self.fail("the index overflowed u128".to_string());
                    }
                }
                self.total += to_bonds as u128;
            }
        }

        let weights: Vec<(FinId, u128)> = roster
            .iter()
            .map(|&f| (f, if self.policy.commission == Commission::RosterByStake { stakes[&f] as u128 } else { 1 }))
            .collect();
        let wtotal: u128 = weights.iter().map(|&(_, w)| w).sum();
        if wtotal == 0 {
            self.burned += fp as u128;
        } else {
            let mut credits: Vec<(FinId, u64)> =
                weights.iter().map(|&(f, w)| (f, mul_div(w, fp as u128, wtotal, &mut self.wide) as u64)).collect();
            let dust = fp - credits.iter().map(|&(_, c)| c).sum::<u64>();
            if self.dust == Dust::ToPool {
                credits[0].1 += dust;
            } else {
                self.burned += dust as u128;
            }
            for (f, c) in credits {
                self.work += 1;
                *self.banks.entry(f).or_insert(0) += c;
            }
        }
    }

    fn value(&self, bond: BondId) -> u64 {
        let (p, e, _) = self.bonds[&bond];
        self.bond_value(p, e, &mut 0)
    }

    fn unbonding(&self, bond: BondId) -> Option<u64> {
        self.unbondings.get(bond).map(|u| u.value)
    }

    fn bank(&self, finalizer: FinId) -> u64 {
        self.banks.get(&finalizer).copied().unwrap_or(0)
    }

    fn stakes(&self) -> Vec<(FinId, u64)> {
        let mut finalizers: BTreeSet<FinId> = self.fin_weight.keys().copied().collect();
        finalizers.extend(self.banks.iter().filter(|(_, &b)| b != 0).map(|(&f, _)| f));
        finalizers.into_iter().map(|f| (f, self.stake_of(f))).collect()
    }

    fn ledger(&self) -> Ledger {
        Ledger { held: self.total + self.banks.values().map(|&b| b as u128).sum::<u128>() + self.unbondings.total(), burned: self.burned }
    }

    fn pay_work(&self) -> u64 {
        self.work
    }

    fn wide_ops(&self) -> u64 {
        self.wide
    }

    fn failure(&self) -> Option<String> {
        self.failure.clone()
    }
}
