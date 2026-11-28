//! Pools per finalizer, for rules whose rate depends on the bond's finalizer (the legacy rule:
//! bonds aimed at a roster finalizer give a tenth of their share to its bank).
//!
//! Every finalizer has a pool of bond shares. Off the roster, the pool's value is held as
//! shares of one global pool `G`, so all off-roster pools grow at the global rate with no
//! per-block work. On the roster, the pool holds plain zats and is paid explicitly each block,
//! O(N). Banks of roster finalizers are `G` shares (they earn the whole rate); banks off the
//! roster are idle zats, as in the current rule. A finalizer joining or leaving the roster
//! converts its pool and bank once, rounding in the pool's favour.
//!
//! A bond reads through two floors: its share of its finalizer's pool, and (off the roster)
//! the pool's share of `G`. A retarget settles from one pool and mints into another, so a bond
//! hopping every block pays up to about a zat per hop; rounding never favours the hopper.

use std::collections::{BTreeMap, BTreeSet};

use crate::assumptions::*;
use crate::model::{rank, BondId, FinId, Ledger, Model};
use crate::policy::{Absence, BankEarns, Commission, Dust, Participation, Policy, COMMISSION_DIVISOR};
use crate::wide::mul_div;

#[derive(Clone, Copy, Debug, Default)]
struct Fin {
    /// Bond shares in this finalizer's pool.
    s: u128,
    /// The pool's value while on the roster, in zats scaled by `2^pool_frac_bits`.
    t: u128,
    /// The pool's value as `G` shares, while off the roster.
    g: u128,
    on_roster: bool,
    /// The bank: `G` shares while on the roster, idle zats while off.
    bank_g: u128,
    bank_idle: u64,
}

#[derive(Clone, Debug)]
pub struct Hybrid {
    policy: Policy,
    dust: Dust,
    share_bits: u32,
    tg: u128,
    sg: u128,
    fins: BTreeMap<FinId, Fin>,
    bonds: BTreeMap<BondId, (u128, FinId)>,
    /// `(G shares of the pool, finalizer)` for finalizers off the roster.
    off_index: BTreeSet<(u128, FinId)>,
    idle: BTreeSet<FinId>,
    roster: Vec<FinId>,
    burned: u128,
    work: u64,
    wide: u64,
    conversions: u64,
    writes: u64,
    absence: Absence,
    /// Fractional bits in roster pools' values; sub-zat fractions leaving a pool are burned.
    pool_frac_bits: u32,
    burned_frac: u128,
}

impl Hybrid {
    pub fn new(policy: Policy, dust: Dust, share_bits: u32) -> Self {
        assert!(matches!(dust, Dust::ToPool | Dust::Burn), "pools keep dust or burn it");
        assert!(policy.compound_period.is_none(), "the hybrid compounds every block");
        assert!(policy.bank_earns == BankEarns::RosterOnly, "the hybrid holds roster banks in G and idles the rest");
        assert!(share_bits <= 76, "zats << share_bits must fit u128");
        assert!(policy.idle_bank_counts, "the hybrid counts idle banks toward stake");
        Hybrid {
            policy,
            dust,
            share_bits,
            tg: 0,
            sg: 0,
            fins: BTreeMap::new(),
            bonds: BTreeMap::new(),
            off_index: BTreeSet::new(),
            idle: BTreeSet::new(),
            roster: Vec::new(),
            burned: 0,
            work: 0,
            wide: 0,
            conversions: 0,
            writes: 0,
            absence: Absence::default(),
            pool_frac_bits: 0,
            burned_frac: 0,
        }
    }

    /// Keeps roster pools' values with `bits` fractional bits, so a pool's per-block share is
    /// not floored to whole zats.
    pub fn with_pool_frac(mut self, bits: u32) -> Self {
        assert!(bits <= 40, "pool values stay within u128 with up to 40 fractional bits");
        self.pool_frac_bits = bits;
        self
    }

    fn pf(&self) -> u32 {
        self.pool_frac_bits
    }

    fn mask(&self) -> u128 {
        (1u128 << self.pool_frac_bits) - 1
    }

    /// The worth of `g` G shares, scaled by `2^pool_frac_bits` like G's total.
    fn worth_g(&self, g: u128, wide: &mut u64) -> u128 {
        if self.sg == 0 {
            0
        } else {
            mul_div(g, self.tg, self.sg, wide)
        }
    }

    /// Adds `value` (scaled) to G and returns the G shares minted for it.
    fn mint_g(&mut self, value: u128) -> u128 {
        let minted = if self.sg == 0 {
            self.burned_frac += self.tg;
            self.tg = 0;
            // Proportional even below one zat, so a sub-zat value is not orphaned.
            mul_div(value, 1 << self.share_bits, 1 << self.pf(), &mut self.wide)
        } else {
            mul_div(value, self.sg, self.tg, &mut self.wide)
        };
        self.tg += value;
        self.sg += minted;
        minted
    }

    /// Removes `g` G shares and returns their worth, scaled.
    fn settle_g(&mut self, g: u128) -> u128 {
        let mut wide = self.wide;
        let value = self.worth_g(g, &mut wide).min(self.tg);
        self.wide = wide;
        self.tg -= value;
        self.sg -= g;
        if self.sg == 0 && self.tg > 0 {
            self.burned_frac += self.tg;
            self.tg = 0;
        }
        value
    }

    /// A pool's value, scaled by `2^pool_frac_bits`.
    fn pool_value(&self, fin: &Fin) -> u128 {
        if fin.on_roster {
            fin.t
        } else {
            self.worth_g(fin.g, &mut 0)
        }
    }

    fn stake_of(&self, f: FinId) -> u64 {
        let fin = self.fins.get(&f).copied().unwrap_or_default();
        let bank = if fin.on_roster { self.worth_g(fin.bank_g, &mut 0) } else { (fin.bank_idle as u128) << self.pf() };
        u64::try_from((self.pool_value(&fin) + bank) >> self.pf()).expect("a stake is within MAX_MONEY")
    }

    fn reindex(&mut self, f: FinId, before: Fin) {
        self.writes += 1;
        let after = self.fins.get(&f).copied().unwrap_or_default();
        if !before.on_roster {
            self.off_index.remove(&(before.g, f));
        }
        if !after.on_roster && after.g > 0 {
            self.off_index.insert((after.g, f));
        }
        if after.bank_idle > 0 {
            self.idle.insert(f);
        } else {
            self.idle.remove(&f);
        }
    }

    /// Adds `zats` to finalizer `f`'s pool and returns the pool shares minted for them.
    fn mint_into(&mut self, f: FinId, zats: u64) -> u128 {
        self.mint_into_scaled(f, (zats as u128) << self.pf())
    }

    /// As `mint_into`, for a value already scaled by `2^pool_frac_bits`.
    fn mint_into_scaled(&mut self, f: FinId, value_in: u128) -> u128 {
        let before = self.fins.get(&f).copied().unwrap_or_default();
        let value = self.pool_value(&before);
        let mut fin = before;
        if fin.s == 0 && value > 0 {
            // A remnant with no holder left is nobody's.
            if fin.on_roster {
                self.burned_frac += fin.t;
                fin.t = 0;
            } else {
                let v = self.settle_g(fin.g);
                self.burned_frac += v;
                fin.g = 0;
            }
        }
        let minted = if fin.s == 0 { mul_div(value_in, 1 << self.share_bits, 1 << self.pf(), &mut self.wide).max(1) } else { mul_div(value_in, fin.s, value, &mut self.wide) };
        fin.s += minted;
        if fin.on_roster {
            fin.t += value_in;
        } else {
            fin.g += self.mint_g(value_in);
        }
        self.fins.insert(f, fin);
        self.reindex(f, before);
        minted
    }

    /// Removes `shares` from finalizer `f`'s pool and returns their value, scaled.
    fn settle_from(&mut self, f: FinId, shares: u128) -> u128 {
        let before = self.fins[&f];
        let mut fin = before;
        let value = if fin.on_roster {
            let exact = mul_div(shares, fin.t, fin.s, &mut self.wide);
            fin.t -= exact;
            exact
        } else {
            // The bond's slice of the pool's G shares, then those shares' worth.
            let g = mul_div(shares, fin.g, fin.s, &mut self.wide);
            fin.g -= g;
            self.settle_g(g)
        };
        fin.s -= shares;
        self.fins.insert(f, fin);
        self.reindex(f, before);
        value
    }

    /// Pays out a scaled value: the whole zats leave, the fraction is burned.
    fn pay_out(&mut self, value: u128) -> u64 {
        self.burned_frac += value & self.mask();
        u64::try_from(value >> self.pf()).expect("a bond's value is within MAX_MONEY")
    }

    /// Divides `fp` over `weights` (signing roster finalizers), minted into their banks as `G`
    /// shares; dust is burned.
    fn pay_finalizer_pool(&mut self, fp: u64, weights: &[(FinId, u128)]) {
        if fp == 0 {
            return;
        }
        let wtotal: u128 = weights.iter().map(|&(_, w)| w).sum();
        if wtotal == 0 {
            self.burned += fp as u128;
            return;
        }
        // Split in the pools' scale, so commission is not floored to whole zats.
        let fp_scaled = (fp as u128) << self.pf();
        let mut paid = 0u128;
        for &(f, w) in weights {
            let c = mul_div(w, fp_scaled, wtotal, &mut self.wide);
            paid += c;
            let before = self.fins[&f];
            let mut fin = before;
            fin.bank_g += self.mint_g(c);
            self.fins.insert(f, fin);
            self.reindex(f, before);
        }
        self.burned_frac += fp_scaled - paid;
    }

    fn compute_roster(&mut self) -> Vec<FinId> {
        let n = self.policy.roster_n;
        let mut candidates: BTreeSet<FinId> = self.roster.iter().copied().collect();
        candidates.extend(self.off_index.iter().rev().take(n).map(|&(_, f)| f));
        candidates.extend(self.idle.iter().copied());
        self.work += candidates.len() as u64;
        rank(candidates.into_iter().filter(|f| self.fins.contains_key(f)).map(|f| (f, self.stake_of(f))).collect(), n)
    }

    fn set_roster(&mut self, roster: &[FinId]) {
        let old = std::mem::take(&mut self.roster);
        for &f in old.iter().filter(|f| !roster.contains(f)) {
            let Some(before) = self.fins.get(&f).copied() else { continue };
            self.conversions += 1;
            let mut fin = before;
            fin.on_roster = false;
            fin.g = if fin.t > 0 { self.mint_g(fin.t) } else { 0 };
            fin.t = 0;
            if fin.bank_g > 0 {
                let bank = self.settle_g(fin.bank_g);
                fin.bank_idle += self.pay_out(bank);
                fin.bank_g = 0;
            }
            self.fins.insert(f, fin);
            self.reindex(f, before);
        }
        for &f in roster.iter().filter(|f| !old.contains(f)) {
            let before = self.fins.get(&f).copied().unwrap_or_default();
            self.conversions += 1;
            let mut fin = before;
            fin.t = if fin.g > 0 { self.settle_g(fin.g) } else { 0 };
            fin.g = 0;
            fin.on_roster = true;
            if fin.bank_idle > 0 {
                fin.bank_g += self.mint_g((fin.bank_idle as u128) << self.pf());
                fin.bank_idle = 0;
            }
            self.fins.insert(f, fin);
            self.reindex(f, before);
        }
        self.roster = roster.to_vec();
    }
}

impl Model for Hybrid {
    fn name(&self) -> String {
        let f = if self.pf() > 0 { format!("/pool-frac{}", self.pf()) } else { String::new() };
        format!("hybrid/k{}/{:?}{f}", self.share_bits, self.dust)
    }

    fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId) {
        let () = ASSUME_BOND_PRINCIPAL_FIXED_BETWEEN_ACTIONS;
        let shares = self.mint_into(finalizer, amount);
        self.writes += 2;
        self.bonds.insert(bond, (shares, finalizer));
    }

    fn retarget(&mut self, bond: BondId, to: FinId) {
        let (shares, from) = self.bonds[&bond];
        let value = self.settle_from(from, shares);
        let minted = self.mint_into_scaled(to, value);
        self.writes += 2;
        self.bonds.insert(bond, (minted, to));
    }

    fn unbond(&mut self, bond: BondId) -> u64 {
        let () = ASSUME_VALUE_FIXED_AT_UNBOND;
        let (shares, f) = self.bonds.remove(&bond).expect("the workload unbonds only active bonds");
        self.writes += 2;
        let value = self.settle_from(f, shares);
        self.pay_out(value)
    }

    fn burn(&mut self, bond: BondId) -> u64 {
        let () = ASSUME_SLASH_BURNS_WHOLE_BONDS;
        let value = self.unbond(bond);
        self.burned += value as u128;
        value
    }

    fn pay(&mut self, pos_total: u64) {
        let () = ASSUME_POS_TOTAL_INDEPENDENT_OF_BONDS;
        let () = ASSUME_RATE_DEPENDS_ONLY_ON_FINALIZER;
        let () = ASSUME_REWARDS_COMPOUND_INTO_STAKE;
        let () = ASSUME_ROSTER_BOUNDED;
        let roster = self.compute_roster();
        self.set_roster(&roster);

        // FU1-style rules split the finalizer pool off the top, weighted by the ranked stakes.
        let per_bond = self.policy.commission == Commission::PerBondToRosterTarget;
        let fp = if per_bond { 0 } else { pos_total / COMMISSION_DIVISOR };
        let absence = self.absence;
        let missed = |f: &FinId| self.policy.participation != Participation::Ignored && absence.absent(*f);
        let weights: Vec<(FinId, u128)> = if per_bond {
            Vec::new()
        } else {
            roster
                .iter()
                .filter(|f| !missed(f))
                .map(|&f| (f, if self.policy.commission == Commission::RosterByStake { self.stake_of(f) as u128 } else { 1 }))
                .collect()
        };
        let pos_total = pos_total - fp;

        // Earning stake: G (off-roster pools and roster banks) plus the roster pools.
        let earning_scaled: u128 = self.tg + roster.iter().map(|f| self.fins[f].t).sum::<u128>();
        let earning: u128 = earning_scaled >> self.pf();
        let payable = self.policy.payable(pos_total, earning);
        self.burned += (pos_total - payable) as u128;
        self.work += 1 + roster.len() as u64;
        if earning == 0 {
            self.burned += payable as u128;
            self.pay_finalizer_pool(fp, &weights);
            return;
        }
        self.writes += 1;
        // Roster pools' shares are scaled like their values, so they are not floored to zats.
        let pay_scaled = (payable as u128) << self.pf();
        let g_share = mul_div(self.tg, pay_scaled, earning_scaled, &mut self.wide);
        let shares: Vec<(FinId, u128)> = roster.iter().map(|&f| (f, mul_div(self.fins[&f].t, pay_scaled, earning_scaled, &mut self.wide))).collect();
        let dust = pay_scaled - g_share - shares.iter().map(|&(_, x)| x).sum::<u128>();
        self.tg += g_share;
        if self.dust == Dust::ToPool && self.sg > 0 {
            self.tg += dust;
        } else {
            self.burned_frac += dust;
        }
        for (f, share) in shares {
            let missed = self.policy.participation != Participation::Ignored && self.absence.absent(f);
            if missed && self.policy.participation == Participation::ForfeitNonSigners {
                // This pool's bonds earn nothing this block: one write, no scan of its bonds.
                self.burned_frac += share;
                continue;
            }
            let commission = if missed || !per_bond { 0 } else { share / COMMISSION_DIVISOR as u128 };
            let before = self.fins[&f];
            let mut fin = before;
            fin.t += share - commission;
            fin.bank_g += self.mint_g(commission);
            self.fins.insert(f, fin);
            self.reindex(f, before);
        }
        self.pay_finalizer_pool(fp, &weights);
    }

    fn value(&self, bond: BondId) -> u64 {
        let (shares, f) = self.bonds[&bond];
        let fin = self.fins[&f];
        let value = if fin.on_roster {
            mul_div(shares, fin.t, fin.s, &mut 0)
        } else {
            self.worth_g(mul_div(shares, fin.g, fin.s, &mut 0), &mut 0)
        } >> self.pf();
        u64::try_from(value).expect("a bond's value is within MAX_MONEY")
    }

    fn bank(&self, finalizer: FinId) -> u64 {
        let fin = self.fins.get(&finalizer).copied().unwrap_or_default();
        u64::try_from(self.worth_g(fin.bank_g, &mut 0) >> self.pf()).expect("a bank is within MAX_MONEY") + fin.bank_idle
    }

    fn stakes(&self) -> Vec<(FinId, u64)> {
        self.fins.iter().filter(|(_, x)| x.s > 0 || x.bank_g > 0 || x.bank_idle > 0).map(|(&f, _)| (f, self.stake_of(f))).collect()
    }

    fn ledger(&self) -> Ledger {
        // Burned fractions and the pools' own fractions always sum to whole zats.
        let scaled: u128 = self.tg + self.fins.values().filter(|x| x.on_roster).map(|x| x.t).sum::<u128>();
        let idle: u128 = self.fins.values().map(|x| x.bank_idle as u128).sum();
        Ledger { held: (scaled >> self.pf()) + idle, burned: self.burned + ((self.burned_frac + (scaled & self.mask())) >> self.pf()) }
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

    fn counters(&self) -> String {
        format!("conversions {}, idle banks {}", self.conversions, self.idle.len())
    }
}
