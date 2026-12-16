//! An ideal for long runs: the policy's division as a share pool in fixed point, with exact
//! value `E` and exact share count `S`, each with [`FRAC_BITS`] fractional bits. A bond or
//! earning bank holds shares and is worth `shares * E / S`; a block adds its payable bond pool
//! to `E`. O(roster + actions) per block, where [`crate::reference::Reference`] is O(bonds).
//!
//! It equals the brute-force reference whenever every earner earns at one rate in a block,
//! which holds for the policies it accepts (not the legacy per-bond commission). Its own error
//! is one unit in `2^-FRAC_BITS` zats per operation. `tests/references.rs` checks it against the
//! brute-force reference.

use std::collections::{BTreeMap, BTreeSet};

use num_bigint::BigUint;
use num_traits::{CheckedSub, Zero};

use crate::assumptions::*;
use crate::model::{BondId, FinId};
use crate::policy::{Absence, BankEarns, Commission, Participation, Policy, COMMISSION_DIVISOR};
use crate::reference::{Exact, Ideal, FRAC_BITS};

fn fixed(zats: u64) -> BigUint {
    BigUint::from(zats) << FRAC_BITS
}

#[derive(Clone, Debug, Default)]
struct Fin {
    bond_shares: BigUint,
    bank_shares: BigUint,
    /// A bank that does not earn, in fixed-point zats.
    idle: BigUint,
}

#[derive(Clone, Debug)]
pub struct FastReference {
    policy: Policy,
    e: BigUint,
    s: BigUint,
    bonds: BTreeMap<BondId, (BigUint, FinId)>,
    fins: BTreeMap<FinId, Fin>,
    roster: Vec<FinId>,
    absence: Absence,
}

impl FastReference {
    pub fn new(policy: Policy) -> Self {
        assert!(policy.commission != Commission::PerBondToRosterTarget, "the legacy rule's rate depends on the bond's finalizer");
        assert!(policy.compound_period.is_none(), "the fast reference compounds every block");
        assert!(policy.participation != Participation::ForfeitNonSigners, "forfeiting makes a bond's rate depend on its finalizer");
        let () = ASSUME_UNIFORM_RATE_ACROSS_BONDS;
        FastReference { policy, e: BigUint::zero(), s: BigUint::zero(), bonds: BTreeMap::new(), fins: BTreeMap::new(), roster: Vec::new(), absence: Absence::default() }
    }

    fn worth(&self, shares: &BigUint) -> BigUint {
        if self.s.is_zero() {
            BigUint::zero()
        } else {
            shares * &self.e / &self.s
        }
    }

    fn mint(&mut self, value: BigUint) -> BigUint {
        let shares = if self.s.is_zero() { value.clone() } else { &value * &self.s / &self.e };
        self.e += value;
        self.s += &shares;
        shares
    }

    fn settle(&mut self, shares: &BigUint) -> BigUint {
        let value = self.worth(shares);
        self.e -= &value;
        self.s -= shares;
        value
    }

    fn stake(&self, f: FinId) -> BigUint {
        let fin = self.fins.get(&f).cloned().unwrap_or_default();
        let idle = if self.policy.idle_bank_counts { fin.idle } else { BigUint::zero() };
        self.worth(&(&fin.bond_shares + &fin.bank_shares)) + idle
    }

    fn earns(&self, f: FinId, in_roster: bool) -> bool {
        let _ = f;
        match self.policy.bank_earns {
            BankEarns::RosterOnly => in_roster,
            BankEarns::Always => true,
            BankEarns::Never => false,
        }
    }

    /// Moves each bank between shares and idle zats as its finalizer's earning status changes.
    fn convert_banks(&mut self, roster: &[FinId]) {
        let ids: Vec<FinId> = self.fins.keys().copied().collect();
        for f in ids {
            let earns = self.earns(f, roster.contains(&f));
            let fin = self.fins[&f].clone();
            if earns && !fin.idle.is_zero() {
                let minted = self.mint(fin.idle.clone());
                let x = self.fins.get_mut(&f).expect("listed");
                x.idle = BigUint::zero();
                x.bank_shares += minted;
            } else if !earns && !fin.bank_shares.is_zero() {
                let value = self.settle(&fin.bank_shares);
                let x = self.fins.get_mut(&f).expect("listed");
                x.bank_shares = BigUint::zero();
                x.idle += value;
            }
        }
        self.roster = roster.to_vec();
    }
}

impl Ideal for FastReference {
    fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId) {
        let shares = self.mint(fixed(amount));
        self.fins.entry(finalizer).or_default().bond_shares += &shares;
        self.bonds.insert(bond, (shares, finalizer));
    }

    fn retarget(&mut self, bond: BondId, to: FinId) {
        let (shares, from) = self.bonds[&bond].clone();
        self.fins.get_mut(&from).expect("a bond's finalizer is listed").bond_shares -= &shares;
        self.fins.entry(to).or_default().bond_shares += &shares;
        self.bonds.insert(bond, (shares, to));
    }

    fn remove(&mut self, bond: BondId) -> Exact {
        let (shares, f) = self.bonds.remove(&bond).expect("the workload removes only active bonds");
        self.fins.get_mut(&f).expect("a bond's finalizer is listed").bond_shares -= &shares;
        Exact::of(&self.settle(&shares))
    }

    fn convert(&mut self, bond: BondId, finalizer: FinId, amount: u64) {
        let fin = self.fins.get(&finalizer).cloned().expect("a converting finalizer has a bank");
        let value = fixed(amount);
        if fin.bank_shares.is_zero() {
            let x = self.fins.get_mut(&finalizer).expect("listed");
            x.idle = x.idle.checked_sub(&value).expect("the conversion is covered");
            self.create(bond, amount, finalizer);
        } else {
            // The bank's shares worth `amount`, moved to the bond without leaving the pool.
            let shares = &value * &self.s / &self.e;
            let x = self.fins.get_mut(&finalizer).expect("listed");
            x.bank_shares = x.bank_shares.checked_sub(&shares).expect("the conversion is covered");
            x.bond_shares += &shares;
            self.bonds.insert(bond, (shares, finalizer));
        }
    }

    fn pay(&mut self, pos_total: u64) {
        let roster = self.roster();
        // Commission weights are the stakes the roster was ranked by, before any bank converts.
        let signed = |f: &FinId| self.policy.participation == Participation::Ignored || !self.absence.absent(*f);
        let weights: Vec<(FinId, BigUint)> = roster
            .iter()
            .filter(|f| signed(f))
            .map(|&f| (f, if self.policy.commission == Commission::RosterByStake { self.stake(f) } else { BigUint::from(1u8) }))
            .collect();
        self.convert_banks(&roster);
        let total = fixed(pos_total);
        // The policy's own split, `floor(R / 10)`, as in the brute-force reference.
        let fp = fixed(pos_total / COMMISSION_DIVISOR);
        let bp = &total - &fp;

        // Every earner is in the pool, so the pool's value is the earning stake.
        let min_ok = self.policy.min_stake.map_or(true, |m| self.e >= fixed(m));
        let payable = match (min_ok, self.policy.rate_cap) {
            (false, _) => BigUint::zero(),
            (true, Some((num, den))) => bp.min(&self.e * num / den),
            (true, None) => bp,
        };
        if !self.e.is_zero() {
            self.e += payable;
        }

        let wtotal: BigUint = weights.iter().map(|(_, w)| w).sum();
        if !wtotal.is_zero() {
            for (f, w) in weights {
                let c = w * &fp / &wtotal;
                if self.earns(f, true) {
                    let minted = self.mint(c);
                    self.fins.entry(f).or_default().bank_shares += minted;
                } else {
                    self.fins.entry(f).or_default().idle += c;
                }
            }
        }
    }

    fn set_absence(&mut self, absence: Absence) {
        self.absence = absence;
    }

    fn value(&self, bond: BondId) -> Exact {
        Exact::of(&self.worth(&self.bonds[&bond].0))
    }

    fn bank(&self, finalizer: FinId) -> Exact {
        let fin = self.fins.get(&finalizer).cloned().unwrap_or_default();
        Exact::of(&(self.worth(&fin.bank_shares) + fin.idle))
    }

    fn bond_ids(&self) -> Vec<BondId> {
        self.bonds.keys().copied().collect()
    }

    fn finalizer_ids(&self) -> Vec<FinId> {
        let mut ids: BTreeSet<FinId> = self.bonds.values().map(|(_, f)| *f).collect();
        ids.extend(self.fins.iter().filter(|(_, x)| !x.bank_shares.is_zero() || !x.idle.is_zero()).map(|(f, _)| *f));
        ids.into_iter().collect()
    }

    fn stakes(&self) -> BTreeMap<FinId, f64> {
        self.finalizer_ids()
            .into_iter()
            .map(|f| {
                let e = Exact::of(&self.stake(f));
                (f, e.whole as f64 + e.frac)
            })
            .collect()
    }

    fn roster(&self) -> Vec<FinId> {
        let mut ranked: Vec<(BigUint, FinId)> = self.finalizer_ids().into_iter().map(|f| (self.stake(f), f)).collect();
        ranked.sort_by(|a, b| b.cmp(a));
        ranked.into_iter().take(self.policy.roster_n).map(|(_, f)| f).collect()
    }
}
