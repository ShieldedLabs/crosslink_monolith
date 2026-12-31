//! The ideal every model is measured against: the policy's division done in fixed point with
//! [`FRAC_BITS`] fractional bits, eagerly per earner, with no dust. Its own error is at most one
//! unit in `2^-FRAC_BITS` zats per division, far below the zat errors being measured; "exact"
//! below means that, not arbitrary precision. O(bonds) per block with big integers, so it is for
//! small workloads.

use std::collections::{BTreeMap, BTreeSet};

use num_bigint::BigUint;
use num_traits::{CheckedSub, ToPrimitive, Zero};

use crate::model::{BondId, FinId};
use crate::policy::{Absence, BankEarns, Commission, Participation, Policy, COMMISSION_DIVISOR};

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
    fn redelegate(&mut self, bond: BondId, to: FinId);
    /// Removes the bond (unbond or burn) and returns its exact value.
    fn remove(&mut self, bond: BondId) -> Exact;
    /// Moves `amount` zats from `finalizer`'s bank into a new bond aimed at it, exactly.
    fn convert(&mut self, bond: BondId, finalizer: FinId, amount: u64);
    fn pay(&mut self, pos_total: u64);
    fn set_absence(&mut self, absence: crate::policy::Absence) {
        let _ = absence;
    }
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
    /// Rewards not yet compounded (`compound_period` only).
    pending: BTreeMap<BondId, BigUint>,
    bank_pending: BTreeMap<FinId, BigUint>,
    height: u64,
    absence: Absence,
    /// Rank, weight and cap by stakes floored to whole zats, as the node does (it has only
    /// integer stakes), instead of by exact stakes.
    integer_stakes: bool,
    /// With `integer_stakes`, still weight commission by exact stakes, counted after banks
    /// convert (the roster-index rule).
    exact_weights: bool,
    /// A model's paid roster per block, adopted where it differs from this rule's only by
    /// finalizers within a zat of this rule's last seat (see [`Self::following`]).
    follow: Option<Vec<Vec<FinId>>>,
    /// Blocks whose earners held something, but under one zat together: this rule pays them the
    /// whole bond pool, where a model, whose pool counts whole zats, burns it.
    pub sub_zat_earning_blocks: u32,
}

fn fixed(zats: u64) -> BigUint {
    BigUint::from(zats) << FRAC_BITS
}

impl Reference {
    pub fn new(policy: Policy) -> Self {
        Reference { policy, bonds: BTreeMap::new(), banks: BTreeMap::new(), last_roster: BTreeSet::new(), pending: BTreeMap::new(), bank_pending: BTreeMap::new(), height: 0, absence: Absence::default(), integer_stakes: false, exact_weights: false, follow: None, sub_zat_earning_blocks: 0 }
    }

    /// Ranks and weights finalizers by integer stakes, and applies a rate cap or minimum stake to
    /// the whole-zat earning stake with a whole-zat cap: the rule as integer code states it, so a
    /// comparison with a model that does the same measures only the model's arithmetic.
    pub fn with_integer_stakes(mut self) -> Self {
        self.integer_stakes = true;
        self
    }

    pub fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId) {
        self.bonds.insert(bond, (fixed(amount), finalizer));
    }

    pub fn redelegate(&mut self, bond: BondId, to: FinId) {
        self.bonds.get_mut(&bond).expect("the workload redelegates only active bonds").1 = to;
    }

    pub fn convert(&mut self, bond: BondId, finalizer: FinId, amount: u64) {
        assert!(self.policy.compound_period.is_none(), "conversion is modelled for per-block compounding only");
        let bank = self.banks.get_mut(&finalizer).expect("a converting finalizer has a bank");
        *bank = bank.checked_sub(&fixed(amount)).expect("the conversion is covered");
        self.create(bond, amount, finalizer);
    }

    /// Removes the bond (unbond or burn) and returns its exact value.
    pub fn remove(&mut self, bond: BondId) -> Exact {
        let principal = self.bonds.remove(&bond).expect("the workload removes only active bonds").0;
        Exact::of(&(principal + self.pending.remove(&bond).unwrap_or_default()))
    }

    pub fn value(&self, bond: BondId) -> Exact {
        Exact::of(&(&self.bonds[&bond].0 + self.pending.get(&bond).cloned().unwrap_or_default()))
    }

    pub fn bank(&self, finalizer: FinId) -> Exact {
        let bank = self.banks.get(&finalizer).cloned().unwrap_or_default() + self.bank_pending.get(&finalizer).cloned().unwrap_or_default();
        Exact::of(&bank)
    }

    pub fn bond_ids(&self) -> Vec<BondId> {
        self.bonds.keys().copied().collect()
    }

    pub fn finalizer_ids(&self) -> Vec<FinId> {
        let mut ids: BTreeSet<FinId> = self.bonds.values().map(|(_, f)| *f).collect();
        ids.extend(self.banks.keys().copied());
        ids.extend(self.bank_pending.keys().copied());
        ids.into_iter().collect()
    }

    /// Weights commission by exact stakes while still ranking and capping by integer ones: the
    /// rule the share pool's `roster_index` implements.
    pub fn with_exact_weights(mut self) -> Self {
        self.exact_weights = true;
        self
    }

    /// Seats `rosters[h]`, a model's paid roster at block `h`, where it differs from this rule's
    /// only by finalizers within a zat of this rule's last seat. A model reads a bank held as
    /// pool shares up to a zat low, so it breaks an exact tie the other way; from then on the two
    /// would pay different rosters, and every later comparison would measure that one tie.
    pub fn following(mut self, rosters: Vec<Vec<FinId>>) -> Self {
        self.follow = Some(rosters);
        self
    }

    fn stake_map(&self) -> BTreeMap<FinId, BigUint> {
        let mut stakes = self.exact_stake_map();
        if self.integer_stakes {
            for s in stakes.values_mut() {
                *s = (&*s >> FRAC_BITS) << FRAC_BITS;
            }
        }
        stakes
    }

    fn exact_stake_map(&self) -> BTreeMap<FinId, BigUint> {
        let mut stakes: BTreeMap<FinId, BigUint> = BTreeMap::new();
        for (b, (amount, f)) in &self.bonds {
            *stakes.entry(*f).or_default() += amount + self.pending.get(b).cloned().unwrap_or_default();
        }
        for (f, bank) in &self.banks {
            let bank = bank + self.bank_pending.get(f).cloned().unwrap_or_default();
            if !bank.is_zero() && (self.policy.idle_bank_counts || self.last_roster.contains(f)) {
                *stakes.entry(*f).or_default() += bank;
            }
        }
        for (f, p) in &self.bank_pending {
            if !self.banks.contains_key(f) && !p.is_zero() && (self.policy.idle_bank_counts || self.last_roster.contains(f)) {
                *stakes.entry(*f).or_default() += p;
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
        let mut roster = self.roster();
        if let Some(theirs) = self.follow.as_ref().and_then(|rosters| rosters.get(self.height as usize)) {
            if *theirs != roster && theirs.len() == roster.len() {
                let last_seat = roster.iter().map(|f| stakes[f].clone()).min().unwrap_or_default();
                // Both sides of the swap must be near the last seat: whoever the model seats in
                // this rule's place within a zat of it, and whoever it leaves out within a zat too.
                let near = |f: &FinId| stakes.get(f).is_some_and(|s| s + fixed(1) >= last_seat && *s <= &last_seat + fixed(1));
                if theirs.iter().all(|f| roster.contains(f) || near(f)) && roster.iter().all(|f| theirs.contains(f) || near(f)) {
                    roster = theirs.clone();
                }
            }
        }
        let in_roster: BTreeSet<FinId> = roster.iter().copied().collect();
        self.last_roster = in_roster.clone();
        // The roster index's weights are each member's share count at payout: its stake once its
        // bank has joined the pool, counted even in the block it joined. Today's weights are the
        // stakes the roster was ranked by, which leave out a joiner's bank when idle banks do not
        // count.
        let stakes = if self.exact_weights { self.exact_stake_map() } else { stakes };
        let absence = self.absence;
        let participation = self.policy.participation;
        let missed = move |f: &FinId| participation != Participation::Ignored && in_roster.contains(f) && absence.absent(*f);
        let in_roster: BTreeSet<FinId> = roster.iter().copied().collect();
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
            let whole = |x: BigUint| if self.integer_stakes { (x >> FRAC_BITS) << FRAC_BITS } else { x };
            match (min_ok, self.policy.rate_cap) {
                (false, _) => BigUint::zero(),
                (true, Some((num, den))) => earner_pool.min(whole(whole(total.clone()) * num / den)),
                (true, None) => earner_pool,
            }
        };
        let periodic = self.policy.compound_period.is_some();
        if !total.is_zero() && !earner_pool.is_zero() && (&total >> FRAC_BITS).is_zero() {
            self.sub_zat_earning_blocks += 1;
        }
        if !total.is_zero() {
            let mut commissions: Vec<(FinId, BigUint)> = Vec::new();
            for (b, (amount, f)) in self.bonds.iter_mut() {
                let reward = &*amount * &earner_pool / &total;
                if participation == Participation::ForfeitNonSigners && missed(f) {
                    continue;
                }
                let kept = if self.policy.commission == Commission::PerBondToRosterTarget && in_roster.contains(f) && !missed(f) {
                    let commission = &reward / COMMISSION_DIVISOR;
                    commissions.push((*f, commission.clone()));
                    reward - commission
                } else {
                    reward
                };
                if periodic {
                    *self.pending.entry(*b).or_default() += kept;
                } else {
                    *amount += kept;
                }
            }
            for f in &earning_banks {
                let reward = &self.banks[f] * &earner_pool / &total;
                if periodic {
                    *self.bank_pending.entry(*f).or_default() += reward;
                } else {
                    *self.banks.get_mut(f).expect("earning banks exist") += reward;
                }
            }
            for (f, c) in commissions {
                if periodic {
                    *self.bank_pending.entry(f).or_default() += c;
                } else {
                    *self.banks.entry(f).or_default() += c;
                }
            }
        }

        if self.policy.commission != Commission::PerBondToRosterTarget {
            let weights: Vec<(FinId, BigUint)> = roster
                .iter()
                .filter(|f| !missed(f))
                .map(|f| (*f, if self.policy.commission == Commission::RosterByStake { stakes[f].clone() } else { BigUint::from(1u8) }))
                .collect();
            let wtotal: BigUint = weights.iter().map(|(_, w)| w).sum();
            if !wtotal.is_zero() {
                for (f, w) in weights {
                    let c = w * &finalizer_pool / &wtotal;
                    if periodic {
                        *self.bank_pending.entry(f).or_default() += c;
                    } else {
                        *self.banks.entry(f).or_default() += c;
                    }
                }
            }
        }

        self.height += 1;
        if let Some(period) = self.policy.compound_period {
            if self.height % period as u64 == 0 {
                for (b, p) in std::mem::take(&mut self.pending) {
                    self.bonds.get_mut(&b).expect("pending belongs to an active bond").0 += p;
                }
                for (f, p) in std::mem::take(&mut self.bank_pending) {
                    *self.banks.entry(f).or_default() += p;
                }
            }
        }
    }
}

impl Ideal for Reference {
    fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId) {
        Reference::create(self, bond, amount, finalizer)
    }
    fn redelegate(&mut self, bond: BondId, to: FinId) {
        Reference::redelegate(self, bond, to)
    }
    fn remove(&mut self, bond: BondId) -> Exact {
        Reference::remove(self, bond)
    }
    fn convert(&mut self, bond: BondId, finalizer: FinId, amount: u64) {
        Reference::convert(self, bond, finalizer, amount)
    }
    fn pay(&mut self, pos_total: u64) {
        Reference::pay(self, pos_total)
    }
    fn set_absence(&mut self, absence: Absence) {
        self.absence = absence;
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
