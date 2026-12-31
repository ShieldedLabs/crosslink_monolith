//! An additive reward-per-unit accumulator, as Cosmos F1 and Synthetix use, with compounding
//! once per period (`Policy::compound_period`).
//!
//! One global accumulator `rho` holds the reward per zat of principal paid so far this period,
//! in fixed point with [`FRAC`] fractional bits. A bond keeps its principal and the `rho` it
//! entered at; its pending reward is `floor(principal * (rho - entry))`, so it earns for exactly
//! the blocks it was present. Pending rewards earn nothing until the period ends, when every
//! bond settles: principal += pending, entry = 0, and `rho` restarts. That settlement is O(bonds)
//! once per period; spread over the following blocks (as Solana's partitioned rewards do) it
//! is O(bonds / blocks spread over) per block.
//!
//! Voting power needs each finalizer's principal plus pending, kept as `P = Σ principal` and
//! `Q = Σ principal * entry` per finalizer, so stake is `P + floor((rho * P - Q) >> FRAC)`. Banks
//! are virtual bonds with the same fields; commission is credited to them as plain pending
//! zats. Only `BankEarns::Always` is modelled.

use std::collections::BTreeMap;

use num_bigint::BigUint;
use num_traits::{ToPrimitive, Zero};

use crate::assumptions::*;
use crate::lifecycle::Unbondings;
use crate::model::{rank, BondId, FinId, Ledger, Model};
use crate::policy::{Absence, BankEarns, Commission, Participation, Policy, COMMISSION_DIVISOR};
use crate::wide::mul_div;

/// ρ is reset every period and rises by `payable / earning ≤ payable` a block (earning is at
/// least one zat), so it never exceeds a period's total reward, which is at most every zat ever
/// issued. With 72 fractional bits, ρ < 2^127 even for 16 × MAX_MONEY (< 2^55) in one period:
/// no number of blocks can overflow it. Each block's step floors at most 2^-72 zats per zat of
/// principal, under 2^-8 zats a period for a bond of 16 × MAX_MONEY over 10 × 10,368 blocks.
pub const FRAC: u32 = 72;
/// The largest reward per period ρ is sized for (16 × MAX_MONEY, rounded up to a power of 2).
pub const PERIOD_REWARD_BOUND: u128 = 1 << (127 - FRAC);

#[derive(Clone, Debug, Default)]
struct Fin {
    /// Σ principal of its bonds, plus its bank's principal.
    p: u128,
    /// Σ principal × entry over the same.
    q: BigUint,
    bank_principal: u64,
    bank_entry: u128,
    /// Commission credited this period, not yet compounded.
    bank_extra: u64,
}

#[derive(Clone, Debug)]
pub struct F1 {
    policy: Policy,
    period: u32,
    rho: u128,
    /// Σ principal of everything that earns.
    earning: u128,
    bonds: BTreeMap<BondId, (u64, u128, FinId)>,
    fins: BTreeMap<FinId, Fin>,
    height: u64,
    /// Bond-pool zats issued this period, and pending already paid out of it.
    period_pot: u128,
    period_paid: u128,
    burned: u128,
    work: u64,
    wide: u64,
    writes: u64,
    absence: Absence,
    failure: Option<String>,
    unbondings: Unbondings<BondId, FinId>,
}

impl F1 {
    pub fn new(policy: Policy) -> Self {
        let period = policy.compound_period.expect("the F1 model compounds once per period");
        assert!(policy.bank_earns == BankEarns::Always, "this model treats every bank as an earning virtual bond");
        assert!(policy.commission != Commission::PerBondToRosterTarget, "one accumulator needs one rate");
        assert!(policy.participation != Participation::ForfeitNonSigners, "one accumulator needs one rate");
        F1 {
            policy,
            period,
            rho: 0,
            earning: 0,
            bonds: BTreeMap::new(),
            fins: BTreeMap::new(),
            height: 0,
            period_pot: 0,
            period_paid: 0,
            burned: 0,
            work: 0,
            wide: 0,
            writes: 0,
            absence: Absence::default(),
            failure: None,
            unbondings: Unbondings::default(),
        }
    }

    fn pending(&self, principal: u64, entry: u128) -> u64 {
        // At most the period's pot, so it fits u64.
        mul_div(principal as u128, self.rho - entry, 1 << FRAC, &mut 0) as u64
    }

    fn add(&mut self, f: FinId, principal: u64, entry: u128) {
        let fin = self.fins.entry(f).or_default();
        fin.p += principal as u128;
        fin.q += BigUint::from(principal) * BigUint::from(entry);
        self.writes += 1;
    }

    fn sub(&mut self, f: FinId, principal: u64, entry: u128) {
        let fin = self.fins.get_mut(&f).expect("a bond's finalizer is listed");
        fin.p -= principal as u128;
        fin.q -= BigUint::from(principal) * BigUint::from(entry);
        self.writes += 1;
    }

    fn stake_of(&self, f: FinId) -> u64 {
        let fin = &self.fins[&f];
        let accrued: BigUint = (BigUint::from(self.rho) * BigUint::from(fin.p) - &fin.q) >> FRAC;
        u64::try_from(fin.p).expect("a stake is within MAX_MONEY") + accrued.to_u64().expect("accrued fits") + fin.bank_extra
    }

    /// Every bond and bank: principal += pending, entry = 0; `rho` restarts.
    fn settle_period(&mut self) {
        let mut paid = 0u128;
        let ids: Vec<BondId> = self.bonds.keys().copied().collect();
        for b in ids {
            let (principal, entry, f) = self.bonds[&b];
            let pending = self.pending(principal, entry);
            paid += pending as u128;
            self.bonds.insert(b, (principal + pending, 0, f));
            self.work += 1;
            self.writes += 1;
        }
        let fins: Vec<FinId> = self.fins.keys().copied().collect();
        for f in fins {
            let (bp, be, extra) = {
                let x = &self.fins[&f];
                (x.bank_principal, x.bank_entry, x.bank_extra)
            };
            let pending = self.pending(bp, be);
            paid += pending as u128;
            let x = self.fins.get_mut(&f).expect("listed");
            x.bank_principal = bp + pending + extra;
            x.bank_entry = 0;
            x.bank_extra = 0;
            x.q = BigUint::zero();
            self.work += 1;
            self.writes += 1;
        }
        // Rebuild Σ principal now that every entry is 0.
        for x in self.fins.values_mut() {
            x.p = x.bank_principal as u128;
        }
        for &(principal, _, f) in self.bonds.values() {
            self.fins.get_mut(&f).expect("listed").p += principal as u128;
        }
        self.earning = self.fins.values().map(|x| x.p).sum();
        self.burned += self.period_pot - self.period_paid - paid;
        self.period_pot = 0;
        self.period_paid = 0;
        self.rho = 0;
    }

    /// Removes an active bond and settles it: its value and finalizer.
    fn remove_active(&mut self, bond: BondId) -> (u64, FinId) {
        let () = ASSUME_VALUE_FIXED_AT_UNBOND;
        let (principal, entry, f) = self.bonds.remove(&bond).expect("the workload unbonds only active bonds");
        self.sub(f, principal, entry);
        self.earning -= principal as u128;
        let pending = self.pending(principal, entry);
        self.period_paid += pending as u128;
        (principal + pending, f)
    }
}

impl Model for F1 {
    fn name(&self) -> String {
        format!("f1/period{}", self.period)
    }

    fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId) {
        let () = ASSUME_BOND_PRINCIPAL_FIXED_BETWEEN_ACTIONS;
        self.bonds.insert(bond, (amount, self.rho, finalizer));
        self.add(finalizer, amount, self.rho);
        self.earning += amount as u128;
    }

    fn redelegate(&mut self, bond: BondId, to: FinId) {
        let (principal, entry, from) = self.bonds[&bond];
        self.sub(from, principal, entry);
        self.add(to, principal, entry);
        self.bonds.insert(bond, (principal, entry, to));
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

    fn pay(&mut self, pos_total: u64) {
        let () = ASSUME_POS_TOTAL_INDEPENDENT_OF_BONDS;
        let () = ASSUME_UNIFORM_RATE_ACROSS_BONDS;
        let fp = pos_total / COMMISSION_DIVISOR;
        let bp = pos_total - fp;

        let ids: Vec<FinId> = self.fins.keys().copied().collect();
        self.work += ids.len() as u64;
        let stakes: BTreeMap<FinId, u64> = ids.into_iter().map(|f| (f, self.stake_of(f))).collect();
        let roster = rank(stakes.iter().map(|(&f, &s)| (f, s)).collect(), self.policy.roster_n);

        let payable = self.policy.payable(bp, self.earning);
        self.burned += (bp - payable) as u128;
        if self.earning == 0 {
            self.burned += payable as u128;
        } else {
            // ρ stays below 2^127 while the period's reward stays within PERIOD_REWARD_BOUND,
            // whatever the stake. Past it (an issuance the protocol cannot produce), saturate
            // and report rather than wrap.
            let () = ASSUME_VALUES_WITHIN_MAX_MONEY;
            self.period_pot += payable as u128;
            let step = (self.period_pot <= PERIOD_REWARD_BOUND).then(|| mul_div((payable as u128) << FRAC, 1, self.earning, &mut self.wide));
            match step.and_then(|step| self.rho.checked_add(step)) {
                Some(rho) => self.rho = rho,
                None => {
                    self.rho = u128::MAX;
                    self.failure.get_or_insert_with(|| format!("a period paid {} zats, over the {PERIOD_REWARD_BOUND} ρ is sized for", self.period_pot));
                }
            }
        }

        let absence = self.absence;
        let signed = |f: &FinId| self.policy.participation == Participation::Ignored || !absence.absent(*f);
        let weights: Vec<(FinId, u128)> = roster
            .iter()
            .filter(|f| signed(f))
            .map(|f| (*f, if self.policy.commission == Commission::RosterByStake { stakes[f] as u128 } else { 1 }))
            .collect();
        let wtotal: u128 = weights.iter().map(|&(_, w)| w).sum();
        if wtotal == 0 {
            self.burned += fp as u128;
        } else {
            let mut paid = 0u64;
            for (f, w) in weights {
                let c = mul_div(w, fp as u128, wtotal, &mut self.wide) as u64;
                paid += c;
                self.fins.entry(f).or_default().bank_extra += c;
                self.work += 1;
                self.writes += 1;
            }
            self.burned += (fp - paid) as u128;
        }

        self.height += 1;
        if self.height % self.period as u64 == 0 {
            self.settle_period();
        }
    }

    fn value(&self, bond: BondId) -> u64 {
        let (principal, entry, _) = self.bonds[&bond];
        principal + self.pending(principal, entry)
    }

    fn unbonding(&self, bond: BondId) -> Option<u64> {
        self.unbondings.get(bond).map(|u| u.value)
    }

    fn bank(&self, finalizer: FinId) -> u64 {
        self.fins.get(&finalizer).map_or(0, |x| x.bank_principal + self.pending(x.bank_principal, x.bank_entry) + x.bank_extra)
    }

    fn stakes(&self) -> Vec<(FinId, u64)> {
        self.fins.keys().map(|&f| (f, self.stake_of(f))).collect()
    }

    fn ledger(&self) -> Ledger {
        let extras: u128 = self.fins.values().map(|x| x.bank_extra as u128).sum();
        Ledger { held: self.earning + (self.period_pot - self.period_paid) + extras + self.unbondings.total(), burned: self.burned }
    }

    fn pay_work(&self) -> u64 {
        self.work
    }

    fn wide_ops(&self) -> u64 {
        self.wide
    }

    fn writes(&self) -> u64 {
        self.writes
    }

    fn set_absence(&mut self, absence: Absence) {
        self.absence = absence;
    }

    fn failure(&self) -> Option<String> {
        self.failure.clone()
    }
}
