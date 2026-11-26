//! One global share pool `(total zats, total shares)` for every active bond. A block's bond
//! reward is one addition to the total; a bond's value is `floor(shares * total / shares_total)`,
//! rounded once, when it is read. Shares start at `2^share_bits` per zat so a new bond loses
//! less than one share's worth when the price has risen.
//!
//! Banks hold shares in the same pool under [`BankEarns::Always`]. A finalizer's stake is then
//! its shares times one global price, so ranking by shares is ranking by stake: the roster is
//! kept in an ordered index updated at staking actions and commission credits, never re-sorted
//! per block. Under the other bank rules banks are plain zats beside the pool, and the roster is
//! re-ranked by scanning every finalizer each block (counted in `pay_work`).

use std::collections::{BTreeMap, BTreeSet};

use crate::assumptions::*;
use crate::model::{rank, BondId, FinId, Ledger, Model};
use crate::policy::{BankEarns, Commission, Dust, Policy, COMMISSION_DIVISOR};
use crate::wide::mul_div;

#[derive(Clone, Debug)]
pub struct SharePool {
    policy: Policy,
    dust: Dust,
    share_bits: u32,
    total: u128,
    shares: u128,
    bonds: BTreeMap<BondId, (u128, FinId)>,
    /// Per finalizer: shares of the bonds aimed at it, and of its bank (`Always` only).
    fin_shares: BTreeMap<FinId, (u128, u128)>,
    /// Banks outside the pool (`RosterOnly`, `Never`).
    bank_zats: BTreeMap<FinId, u64>,
    /// `(bond shares + bank shares, finalizer)`, kept only under `Always`.
    rank_index: BTreeSet<(u128, FinId)>,
    burned: u128,
    work: u64,
    wide: u64,
}

impl SharePool {
    pub fn new(policy: Policy, dust: Dust, share_bits: u32) -> Self {
        assert!(matches!(dust, Dust::ToPool | Dust::Burn), "a share pool keeps dust in the pool or burns it");
        assert!(policy.commission != Commission::PerBondToRosterTarget, "one global pool needs one rate for every bond");
        let () = ASSUME_VALUES_WITHIN_MAX_MONEY;
        assert!(share_bits <= 76, "zats << share_bits must fit u128 for amounts up to MAX_MONEY (< 2^51)");
        SharePool {
            policy,
            dust,
            share_bits,
            total: 0,
            shares: 0,
            bonds: BTreeMap::new(),
            fin_shares: BTreeMap::new(),
            bank_zats: BTreeMap::new(),
            rank_index: BTreeSet::new(),
            burned: 0,
            work: 0,
            wide: 0,
        }
    }

    fn indexed(&self) -> bool {
        self.policy.bank_earns == BankEarns::Always
    }

    fn worth(&mut self, shares: u128) -> u128 {
        if self.shares == 0 {
            0
        } else {
            mul_div(shares, self.total, self.shares, &mut self.wide)
        }
    }

    fn worth_ro(&self, shares: u128) -> u128 {
        if self.shares == 0 {
            0
        } else {
            mul_div(shares, self.total, self.shares, &mut 0)
        }
    }

    /// Adds `zats` to the pool and returns the shares minted for them, rounded down so the pool
    /// never owes more than it holds.
    fn mint(&mut self, zats: u64) -> u128 {
        let minted = if self.shares == 0 {
            // A remnant with no holder left is nobody's; it was burned when the last share left.
            debug_assert_eq!(self.total, 0);
            (zats as u128) << self.share_bits
        } else {
            assert!(self.total > 0, "a pool with shares holds value: settling floors, so the last holder alone empties it");
            mul_div(zats as u128, self.shares, self.total, &mut self.wide)
        };
        self.total += zats as u128;
        self.shares += minted;
        minted
    }

    /// Removes `shares` and returns their value, now out of the pool.
    fn settle(&mut self, shares: u128) -> u64 {
        let value = self.worth(shares);
        self.total -= value;
        self.shares -= shares;
        if self.shares == 0 && self.total > 0 {
            self.burned += self.total;
            self.total = 0;
        }
        u64::try_from(value).expect("a bond's value is within MAX_MONEY")
    }

    fn reindex(&mut self, f: FinId, change: impl FnOnce(&mut (u128, u128))) {
        let entry = self.fin_shares.entry(f).or_insert((0, 0));
        let before = entry.0 + entry.1;
        change(entry);
        let after = entry.0 + entry.1;
        if *entry == (0, 0) {
            self.fin_shares.remove(&f);
        }
        if self.indexed() {
            self.rank_index.remove(&(before, f));
            if after > 0 {
                self.rank_index.insert((after, f));
            }
        }
    }

    fn stake_of(&self, f: FinId) -> u64 {
        let (b, k) = self.fin_shares.get(&f).copied().unwrap_or((0, 0));
        let pooled = u64::try_from(self.worth_ro(b + k)).expect("a stake is within MAX_MONEY");
        pooled + self.bank_zats.get(&f).copied().unwrap_or(0)
    }
}

impl Model for SharePool {
    fn name(&self) -> String {
        format!("share-pool/k{}/{:?}", self.share_bits, self.dust)
    }

    fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId) {
        let () = ASSUME_BOND_PRINCIPAL_FIXED_BETWEEN_ACTIONS;
        let shares = self.mint(amount);
        self.bonds.insert(bond, (shares, finalizer));
        self.reindex(finalizer, |e| e.0 += shares);
    }

    fn retarget(&mut self, bond: BondId, to: FinId) {
        let (shares, from) = self.bonds[&bond];
        self.bonds.insert(bond, (shares, to));
        self.reindex(from, |e| e.0 -= shares);
        self.reindex(to, |e| e.0 += shares);
    }

    fn unbond(&mut self, bond: BondId) -> u64 {
        let () = ASSUME_VALUE_FIXED_AT_UNBOND;
        let (shares, f) = self.bonds.remove(&bond).expect("the workload unbonds only active bonds");
        self.reindex(f, |e| e.0 -= shares);
        self.settle(shares)
    }

    fn burn(&mut self, bond: BondId) -> u64 {
        let () = ASSUME_SLASH_BURNS_WHOLE_BONDS;
        let value = self.unbond(bond);
        self.burned += value as u128;
        value
    }

    fn pay(&mut self, pos_total: u64) {
        let () = ASSUME_POS_TOTAL_INDEPENDENT_OF_BONDS;
        let () = ASSUME_UNIFORM_RATE_ACROSS_BONDS;
        let () = ASSUME_REWARDS_COMPOUND_INTO_STAKE;
        let () = ASSUME_ROUNDING_AT_SETTLEMENT;
        let () = ASSUME_ROSTER_BOUNDED;
        let fp = pos_total / COMMISSION_DIVISOR;
        let bp = pos_total - fp;

        let roster: Vec<FinId> = if self.indexed() {
            let () = ASSUME_BANK_IS_VIRTUAL_BOND;
            self.work += self.policy.roster_n as u64;
            self.rank_index.iter().rev().take(self.policy.roster_n).map(|&(_, f)| f).collect()
        } else {
            let mut finalizers: BTreeSet<FinId> = self.fin_shares.keys().copied().collect();
            finalizers.extend(self.bank_zats.iter().filter(|(_, &b)| b != 0).map(|(&f, _)| f));
            self.work += finalizers.len() as u64;
            rank(finalizers.into_iter().map(|f| (f, self.stake_of(f))).collect(), self.policy.roster_n)
        };
        let weights: Vec<(FinId, u128)> = roster
            .iter()
            .map(|&f| (f, if self.policy.commission == Commission::RosterByStake { self.stake_of(f) as u128 } else { 1 }))
            .collect();

        // Bond pool: the pool earns as one holder, beside any banks that earn outside it.
        let outside: Vec<FinId> = match self.policy.bank_earns {
            BankEarns::RosterOnly => roster.iter().copied().filter(|f| self.bank_zats.get(f).copied().unwrap_or(0) != 0).collect(),
            BankEarns::Always | BankEarns::Never => Vec::new(),
        };
        let earning: u128 = self.total + outside.iter().map(|f| self.bank_zats[f] as u128).sum::<u128>();
        self.work += 1 + outside.len() as u64;
        if earning == 0 {
            self.burned += bp as u128;
        } else {
            let mut paid = 0u64;
            for f in &outside {
                let bank = self.bank_zats[f];
                // At most `bp`, so it fits u64.
                let reward = mul_div(bank as u128, bp as u128, earning, &mut self.wide) as u64;
                *self.bank_zats.get_mut(f).expect("outside banks exist") += reward;
                paid += reward;
            }
            let to_pool = mul_div(self.total, bp as u128, earning, &mut self.wide) as u64;
            self.total += to_pool as u128;
            paid += to_pool;
            let dust = bp - paid;
            if self.dust == Dust::ToPool && self.shares > 0 {
                self.total += dust as u128;
            } else {
                self.burned += dust as u128;
            }
        }

        // Finalizer pool: credited to banks, as new shares under `Always`.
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
                if self.indexed() {
                    let minted = self.mint(c);
                    self.reindex(f, |e| e.1 += minted);
                } else {
                    *self.bank_zats.entry(f).or_insert(0) += c;
                }
            }
        }
    }

    fn value(&self, bond: BondId) -> u64 {
        u64::try_from(self.worth_ro(self.bonds[&bond].0)).expect("a bond's value is within MAX_MONEY")
    }

    fn bank(&self, finalizer: FinId) -> u64 {
        let pooled = self.fin_shares.get(&finalizer).map(|&(_, k)| self.worth_ro(k)).unwrap_or(0);
        u64::try_from(pooled).expect("a bank is within MAX_MONEY") + self.bank_zats.get(&finalizer).copied().unwrap_or(0)
    }

    fn stakes(&self) -> Vec<(FinId, u64)> {
        let mut finalizers: BTreeSet<FinId> = self.fin_shares.keys().copied().collect();
        finalizers.extend(self.bank_zats.iter().filter(|(_, &b)| b != 0).map(|(&f, _)| f));
        finalizers.into_iter().map(|f| (f, self.stake_of(f))).collect()
    }

    fn roster(&self, n: usize) -> Vec<FinId> {
        if self.indexed() {
            self.rank_index.iter().rev().take(n).map(|&(_, f)| f).collect()
        } else {
            rank(self.stakes(), n)
        }
    }

    fn ledger(&self) -> Ledger {
        Ledger { held: self.total + self.bank_zats.values().map(|&b| b as u128).sum::<u128>(), burned: self.burned }
    }

    fn pay_work(&self) -> u64 {
        self.work
    }

    fn wide_ops(&self) -> u64 {
        self.wide
    }
}
