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
//!
//! With [`Hybrid::with_rescale`], `G` and every pool keep their share's worth in a band, as the
//! share pool does with `rescale_bits` (see [`crate::units`]): `G` rescales when a block's reward
//! raises its price, a pool just before a mint into it, both lazily, so a rescale is O(1). A
//! pool whose holders are worth nothing (its value floored to zero while it still has shares) is
//! reset in O(1) by a generation number: its older bonds read as holding nothing, which is what
//! they were worth.

use std::collections::{BTreeMap, BTreeSet};

use crate::assumptions::*;
use crate::decisions::*;
use crate::lifecycle::Unbondings;
use crate::model::{rank, BondId, FinId, Ledger, Model};
use crate::policy::{Absence, BankEarns, Commission, Dust, Participation, Policy, COMMISSION_DIVISOR};
use crate::units::{up, Count};
use crate::wide::mul_div;

#[derive(Clone, Copy, Debug, Default)]
struct Fin {
    /// Bond shares in this finalizer's pool, in unit `s_unit`.
    s: u128,
    /// The unit exponent of this pool's share counts; its bonds' counts are in this or older.
    s_unit: u64,
    /// Bumped when the pool is reset with shares outstanding; older bonds hold nothing.
    generation: u64,
    /// The unit exponent of `G` that `g` and `bank_g` are written in.
    g_unit: u64,
    /// The pool's value while on the roster, in zats scaled by `2^pool_frac_bits`.
    t: u128,
    /// The pool's value as `G` shares, while off the roster.
    g: u128,
    on_roster: bool,
    /// The bank: `G` shares while on the roster, idle while off: zats scaled by
    /// `2^pool_frac_bits`, so a bank leaving the roster settles exactly and rejoins with it.
    bank_g: u128,
    bank_idle: u128,
}

impl Fin {
    fn in_g_unit(self, to: u64) -> Fin {
        Fin { g: up(self.g, self.g_unit, to), bank_g: up(self.bank_g, self.g_unit, to), g_unit: to, ..self }
    }
    fn off_key(&self) -> Count {
        Count { shares: self.g, unit: self.g_unit }
    }
}

/// A bond: shares of its finalizer's pool, in that pool's unit `unit` and generation.
#[derive(Clone, Copy, Debug)]
struct Bond {
    shares: u128,
    unit: u64,
    generation: u64,
    fin: FinId,
}

#[derive(Clone, Debug)]
pub struct Hybrid {
    policy: Policy,
    dust: Dust,
    share_bits: u32,
    tg: u128,
    sg: u128,
    /// The unit exponent `sg` is written in.
    ug: u64,
    fins: BTreeMap<FinId, Fin>,
    bonds: BTreeMap<BondId, Bond>,
    /// `(G shares of the pool, finalizer)` for finalizers off the roster.
    off_index: BTreeSet<(Count, FinId)>,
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
    /// Δ for `G` and every pool (0: no rescaling).
    rescale_bits: u32,
    rescales: u64,
    resets: u64,
    unbondings: Unbondings<BondId, FinId>,
}

impl Hybrid {
    pub fn new(policy: Policy, dust: Dust, share_bits: u32) -> Self {
        assert!(matches!(dust, Dust::ToPool | Dust::Burn), "pools keep dust or burn it");
        assert!(policy.compound_period.is_none(), "the hybrid compounds every block");
        assert!(policy.bank_earns == BankEarns::RosterOnly, "the hybrid holds roster banks in G and idles the rest");
        // Headroom: values up to 16 × MAX_MONEY (< 2^55) keep `zats << share_bits` and every
        // share count (at most a pool's value in zats times 2^share_bits) inside u128.
        assert!(share_bits <= 72, "zats << share_bits must fit u128 for amounts up to 16 × MAX_MONEY (< 2^55)");
        assert!(policy.idle_bank_counts, "the hybrid counts idle banks toward stake");
        Hybrid {
            policy,
            dust,
            share_bits,
            tg: 0,
            sg: 0,
            ug: 0,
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
            rescale_bits: 0,
            rescales: 0,
            resets: 0,
            unbondings: Unbondings::default(),
        }
    }

    /// Keeps a share of `G` or of any pool worth at most `2^(bits − share_bits)` zats.
    pub fn with_rescale(mut self, bits: u32) -> Self {
        assert!(bits <= self.share_bits, "a share then stays worth at most one zat");
        self.rescale_bits = bits;
        self
    }

    /// `(Δ, shift)` with `count << shift` the least power-of-2^Δ multiple of `count` that keeps
    /// a share of a pool worth `value` (scaled) within the band, or `None` if it already is.
    fn rescale_shift(&self, count: u128, value: u128) -> Option<u32> {
        let d = self.rescale_bits;
        if d == 0 || count == 0 {
            return None;
        }
        // A share is worth more than 2^(Δ − k) zats exactly when count < V · 2^(k − Δ), V in
        // zats. The bound is below 2^127: V < 2^55 and k − Δ ≤ 72; after shifting, count is
        // below V · 2^k < 2^127.
        let floor = (value >> self.pf()) << (self.share_bits - d);
        let mut bits = 0;
        while count << bits < floor {
            bits += d;
        }
        (bits > 0).then_some(bits)
    }

    /// Rescales `G` if a block's reward lifted a share's worth out of the band. Only `pay`
    /// raises `G`'s price, and it calls this before any mint, with no finalizer copy held.
    fn rescale_g(&mut self) {
        if let Some(bits) = self.rescale_shift(self.sg, self.tg) {
            self.sg <<= bits;
            self.ug += bits as u64;
            self.rescales += 1;
        }
    }

    /// Finalizer `f` with its `G` counts in the current unit.
    fn fin(&self, f: FinId) -> Fin {
        self.fins.get(&f).copied().unwrap_or_default().in_g_unit(self.ug)
    }

    /// A bond's shares in its pool's current unit, or 0 if the pool was reset since.
    fn bond_shares(&self, bond: &Bond, fin: &Fin) -> u128 {
        if bond.generation != fin.generation {
            0
        } else {
            up(bond.shares, bond.unit, fin.s_unit)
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
        let fin = self.fin(f);
        let bank = if fin.on_roster { self.worth_g(fin.bank_g, &mut 0) } else { fin.bank_idle };
        u64::try_from((self.pool_value(&fin) + bank) >> self.pf()).expect("a stake is within MAX_MONEY")
    }

    fn reindex(&mut self, f: FinId, before: Fin) {
        self.writes += 1;
        let after = self.fins.get(&f).copied().unwrap_or_default();
        if !before.on_roster {
            self.off_index.remove(&(before.off_key(), f));
        }
        if !after.on_roster && after.g > 0 {
            self.off_index.insert((after.off_key(), f));
        }
        if after.bank_idle > 0 {
            self.idle.insert(f);
        } else {
            self.idle.remove(&f);
        }
    }

    /// Adds `zats` to finalizer `f`'s pool and returns the bond holding them.
    fn mint_into(&mut self, f: FinId, zats: u64) -> Bond {
        self.mint_into_scaled(f, (zats as u128) << self.pf())
    }

    /// As `mint_into`, for a value already scaled by `2^pool_frac_bits`.
    fn mint_into_scaled(&mut self, f: FinId, value_in: u128) -> Bond {
        let before = self.fin(f);
        let mut fin = before;
        // Shares with nothing behind them (a value that floored to zero) cannot price a mint:
        // their holders were worth under one scaled unit, so reset the pool around them.
        let backing = if fin.on_roster { fin.t } else { fin.g };
        if fin.s > 0 && backing == 0 {
            fin.s = 0;
            fin.generation += 1;
            self.resets += 1;
        }
        if fin.s == 0 && backing > 0 {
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
        if let Some(bits) = self.rescale_shift(fin.s, self.pool_value(&fin)) {
            fin.s <<= bits;
            fin.s_unit += bits as u64;
            self.rescales += 1;
        }
        let first = |me: &mut Self| mul_div(value_in, 1 << me.share_bits, 1 << me.pf(), &mut me.wide).max(1);
        let minted = if fin.on_roster {
            let minted = if fin.s == 0 { first(self) } else { mul_div(value_in, fin.s, fin.t, &mut self.wide) };
            fin.t += value_in;
            minted
        } else {
            // In G shares, exactly the pool's own unit of account.
            let g_in = self.mint_g(value_in);
            let minted = if fin.s == 0 { first(self) } else { mul_div(g_in, fin.s, fin.g, &mut self.wide) };
            fin.g += g_in;
            minted
        };
        fin.s += minted;
        self.fins.insert(f, fin);
        self.reindex(f, before);
        Bond { shares: minted, unit: fin.s_unit, generation: fin.generation, fin: f }
    }

    /// Removes a bond from its finalizer's pool and returns its value, scaled.
    fn settle_from(&mut self, bond: &Bond) -> u128 {
        let f = bond.fin;
        let before = self.fin(f);
        let shares = self.bond_shares(bond, &before);
        if shares == 0 {
            return 0;
        }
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
            let before = self.fin(f);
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
            let Some(before) = self.fins.get(&f).map(|x| x.in_g_unit(self.ug)) else { continue };
            self.conversions += 1;
            let mut fin = before;
            fin.on_roster = false;
            fin.g = if fin.t > 0 { self.mint_g(fin.t) } else { 0 };
            fin.t = 0;
            if fin.bank_g > 0 {
                let bank = self.settle_g(fin.bank_g);
                fin.bank_idle += bank;
                fin.bank_g = 0;
            }
            self.fins.insert(f, fin);
            self.reindex(f, before);
        }
        for &f in roster.iter().filter(|f| !old.contains(f)) {
            let before = self.fin(f);
            self.conversions += 1;
            let mut fin = before;
            fin.t = if fin.g > 0 { self.settle_g(fin.g) } else { 0 };
            fin.g = 0;
            fin.on_roster = true;
            if fin.bank_idle > 0 {
                fin.bank_g += self.mint_g(fin.bank_idle);
                fin.bank_idle = 0;
            }
            self.fins.insert(f, fin);
            self.reindex(f, before);
        }
        self.roster = roster.to_vec();
    }

    /// Removes an active bond and settles it: its value and finalizer.
    fn remove_active(&mut self, bond: BondId) -> (u64, FinId) {
        let () = ASSUME_VALUE_FIXED_AT_UNBOND;
        let held = self.bonds.remove(&bond).expect("the workload unbonds only active bonds");
        self.writes += 2;
        let value = self.settle_from(&held);
        (self.pay_out(value), held.fin)
    }
}

impl Model for Hybrid {
    fn name(&self) -> String {
        let f = if self.pf() > 0 { format!("/pool-frac{}", self.pf()) } else { String::new() };
        let f = if self.rescale_bits > 0 { format!("{f}/rescale{}", self.rescale_bits) } else { f };
        format!("hybrid/k{}/{:?}{f}", self.share_bits, self.dust)
    }

    fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId) {
        let () = ASSUME_BOND_PRINCIPAL_FIXED_BETWEEN_ACTIONS;
        let held = self.mint_into(finalizer, amount);
        self.writes += 2;
        self.bonds.insert(bond, held);
    }

    fn retarget(&mut self, bond: BondId, to: FinId) {
        let held = self.bonds[&bond];
        let value = self.settle_from(&held);
        let moved = self.mint_into_scaled(to, value);
        self.writes += 2;
        self.bonds.insert(bond, moved);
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
        // A roster bank is G shares and bonds are shares of the finalizer's pool, so the value
        // passes through G: take G shares worth at least `amount`, settle them, and mint the
        // value into the pool. The pool mint can floor by one pool share, unlike the share
        // pool's direct move of bank shares.
        let () = DECISION_CONVERSION_MOVES_CEIL_SHARES;
        let before = self.fin(finalizer);
        let need = (amount as u128) << self.pf();
        let mut fin = before;
        let value = if before.on_roster {
            let g = crate::wide::mul_div_ceil(need, self.sg, self.tg, &mut self.wide);
            assert!(g <= fin.bank_g, "the caller checked the bank covers the conversion");
            fin.bank_g -= g;
            self.fins.insert(finalizer, fin);
            self.reindex(finalizer, before);
            self.settle_g(g)
        } else {
            assert!(fin.bank_idle >= need, "the caller checked the bank covers the conversion");
            fin.bank_idle -= need;
            self.fins.insert(finalizer, fin);
            self.reindex(finalizer, before);
            need
        };
        let held = self.mint_into_scaled(finalizer, value);
        self.writes += 2;
        self.bonds.insert(bond, held);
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
        // The only place G's price rises; no finalizer copy is held across it.
        self.rescale_g();
        for (f, share) in shares {
            let missed = self.policy.participation != Participation::Ignored && self.absence.absent(f);
            if missed && self.policy.participation == Participation::ForfeitNonSigners {
                // This pool's bonds earn nothing this block: one write, no scan of its bonds.
                self.burned_frac += share;
                continue;
            }
            let commission = if missed || !per_bond { 0 } else { share / COMMISSION_DIVISOR as u128 };
            let before = self.fin(f);
            let mut fin = before;
            fin.t += share - commission;
            fin.bank_g += self.mint_g(commission);
            self.fins.insert(f, fin);
            self.reindex(f, before);
        }
        self.pay_finalizer_pool(fp, &weights);
    }

    fn value(&self, bond: BondId) -> u64 {
        let held = self.bonds[&bond];
        let fin = self.fin(held.fin);
        let shares = self.bond_shares(&held, &fin);
        if shares == 0 {
            return 0;
        }
        let value = if fin.on_roster {
            mul_div(shares, fin.t, fin.s, &mut 0)
        } else {
            self.worth_g(mul_div(shares, fin.g, fin.s, &mut 0), &mut 0)
        } >> self.pf();
        u64::try_from(value).expect("a bond's value is within MAX_MONEY")
    }

    fn unbonding(&self, bond: BondId) -> Option<u64> {
        self.unbondings.get(bond).map(|u| u.value)
    }

    fn bank(&self, finalizer: FinId) -> u64 {
        let fin = self.fin(finalizer);
        u64::try_from((self.worth_g(fin.bank_g, &mut 0) + fin.bank_idle) >> self.pf()).expect("a bank is within MAX_MONEY")
    }

    fn stakes(&self) -> Vec<(FinId, u64)> {
        self.fins.iter().filter(|(_, x)| x.s > 0 || x.bank_g > 0 || x.bank_idle > 0).map(|(&f, _)| (f, self.stake_of(f))).collect()
    }

    fn ledger(&self) -> Ledger {
        // Burned fractions and the held fractions (pools' and idle banks') always sum to whole
        // zats.
        let scaled: u128 = self.tg + self.fins.values().map(|x| if x.on_roster { x.t } else { 0 } + x.bank_idle).sum::<u128>();
        Ledger { held: (scaled >> self.pf()) + self.unbondings.total(), burned: self.burned + ((self.burned_frac + (scaled & self.mask())) >> self.pf()) }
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
        let base = format!("conversions {}, idle banks {}", self.conversions, self.idle.len());
        if self.rescale_bits > 0 {
            format!("{base}, rescales {}, resets {}", self.rescales, self.resets)
        } else {
            base
        }
    }
}
