//! One global share pool `(total zats, total shares)` for every active bond. A block's bond
//! reward is one addition to the total; a bond's value is `floor(shares * total / shares_total)`,
//! rounded once, when it is read. Shares start at `2^share_bits` per zat so a new bond loses
//! less than one share's worth when the price has risen.
//!
//! Banks are always virtual bonds on their finalizer (they count toward its stake); what
//! differs is how they are held, [`BankRep`]:
//!
//! * [`BankRep::Zats`]: plain zats beside the pool, credited explicitly every block. Off-roster
//!   stakes are `shares * price + bank`, so the roster is found by scanning every finalizer.
//! * [`BankRep::Shares`]: every bank holds pool shares and earns (`ASSUME_BANK_IS_VIRTUAL_BOND`).
//!   Every stake is shares times one price, so an ordered index of shares gives the roster.
//! * [`BankRep::RosterShares`]: the current rule exactly. A roster finalizer's bank holds shares;
//!   when the finalizer leaves the roster its bank is settled to idle zats, and minted back
//!   into shares when it returns. Only finalizers with idle banks can rank differently from
//!   their shares, so the roster is the top of the shares index plus a scan of those.
//!
//! With `rescale_bits = Δ > 0` the price stays in a band whatever happens. Once one share is
//! worth more than `2^(Δ − share_bits)` zats, every share count is multiplied by `2^Δ`; a new
//! mint or a settlement then never loses more than that, however far the price has risen. The
//! multiplication is lazy: the pool keeps a unit exponent `E`, each bond and finalizer the `E`
//! its count was written in, and a count is shifted up to the current `E` when it is next read.
//! A rescale is O(1), plus O(idle) for the kinetic tournament if it is on.

use std::collections::{BTreeMap, BTreeSet};

use num_bigint::BigUint;
use num_traits::ToPrimitive;

use crate::assumptions::*;
use crate::model::{rank, BondId, FinId, Ledger, Model};
use crate::policy::{Absence, BankEarns, Commission, Dust, Participation, Policy, COMMISSION_DIVISOR};
use crate::units::{up, Count as Line};
use crate::wide::mul_div;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BankRep {
    Zats,
    Shares,
    RosterShares,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub share_bits: u32,
    pub dust: Dust,
    pub banks: BankRep,
    /// Mint commission straight into bank shares, `floor(w * fp * S / (W * T))`, with no
    /// whole-zat floor first; the whole finalizer pool enters the pool total.
    pub commission_in_shares: bool,
    /// A virtual holder of `2^share_bits` shares backed by one virtual zat (OpenZeppelin's
    /// offset). It takes its share of every reward, which stays in the pool unowned.
    pub virtual_offset: bool,
    /// Fractional bits in the pool total. With them, a settlement removes its exact value, pays
    /// the floor and burns the fraction, instead of leaving it to the remaining holders.
    pub total_frac_bits: u32,
    /// Under today's rule (`RosterShares` with idle banks counting), find idle finalizers that
    /// can reach the roster with a kinetic tournament instead of scanning every idle bank.
    pub kinetic_idle: bool,
    /// Δ: multiply every share count by `2^Δ` once a share is worth more than
    /// `2^(Δ − share_bits)` zats (0 turns rescaling off).
    pub rescale_bits: u32,
}

impl Options {
    pub fn new(share_bits: u32, dust: Dust, banks: BankRep) -> Self {
        Options { share_bits, dust, banks, commission_in_shares: false, virtual_offset: false, total_frac_bits: 0, kinetic_idle: false, rescale_bits: 0 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Fin {
    bond_shares: u128,
    bank_shares: u128,
    bank_zats: u64,
    /// An idle bank's fraction of a zat, scaled by `2^total_frac_bits`: a bank leaving the
    /// roster settles exactly, so it rejoins with what it had.
    bank_frac: u128,
    /// The unit exponent the share counts are written in.
    unit: u64,
}

impl Fin {
    fn line(&self) -> u128 {
        self.bond_shares + self.bank_shares
    }
    fn is_empty(&self) -> bool {
        self.bond_shares == 0 && self.bank_shares == 0 && self.bank_zats == 0 && self.bank_frac == 0
    }
    /// The idle bank, scaled by `2^fb`.
    fn idle(&self, fb: u32) -> u128 {
        ((self.bank_zats as u128) << fb) + self.bank_frac
    }
    /// The same finalizer with its counts in unit `to`.
    fn in_unit(self, to: u64) -> Fin {
        Fin { bond_shares: up(self.bond_shares, self.unit, to), bank_shares: up(self.bank_shares, self.unit, to), unit: to, ..self }
    }
    fn key(&self) -> Line {
        Line { shares: self.line(), unit: self.unit }
    }
}

/// A bond: its shares, the unit they are written in, and its finalizer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bond {
    shares: u128,
    unit: u64,
    fin: FinId,
}

/// The pool after one block's payout: what every historical query at that height reads.
#[derive(Clone, Debug, PartialEq, Eq)]
struct BlockState {
    total: u128,
    shares: u128,
    unit: u64,
    burned: u128,
    burned_frac: u128,
    /// The roster that block was paid with.
    roster: Vec<FinId>,
}

/// Per-height history: one `BlockState` per block, plus each bond's and finalizer's state at
/// every block that changed it. Every query is a `&self` function of a height, so no query can
/// change what another returns, whatever the order, batching or timing.
#[derive(Clone, Debug, Default)]
pub struct History {
    blocks: Vec<BlockState>,
    bond_log: BTreeMap<BondId, Vec<(u32, Option<Bond>)>>,
    fin_log: BTreeMap<FinId, Vec<(u32, Option<Fin>)>>,
    /// Keys each block touched, so undoing a block truncates exactly its records.
    touched: Vec<(Vec<BondId>, Vec<FinId>)>,
}

fn at<T: Copy>(log: Option<&Vec<(u32, Option<T>)>>, h: u32) -> Option<T> {
    let log = log?;
    let i = log.partition_point(|&(tag, _)| tag <= h);
    if i == 0 {
        None
    } else {
        log[i - 1].1
    }
}

/// One undo record: an entry's value before the block changed it.
#[derive(Clone, Debug)]
enum Undo {
    Bond(BondId, Option<Bond>),
    Fin(FinId, Option<Fin>),
}

/// What undoing one block needs: the pool scalars and roster at its start, and the old value of
/// every entry it changed, in order.
#[derive(Clone, Debug)]
struct BlockUndo {
    total: u128,
    burned_frac: u128,
    shares: u128,
    unit: u64,
    burned: u128,
    roster: Vec<FinId>,
    entries: Vec<Undo>,
}

/// Bytes an undo record would take on disk or in memory: a key plus the old value.
const UNDO_BOND_BYTES: usize = 4 + 1 + 16 + 8 + 4;
const UNDO_FIN_BYTES: usize = 4 + 1 + 16 + 16 + 8 + 16 + 8;
const UNDO_BLOCK_BYTES: usize = 16 * 4 + 8 + 4 * 12;

#[derive(Clone, Debug)]
pub struct SharePool {
    policy: Policy,
    opts: Options,
    /// The pool total in zats scaled by `2^total_frac_bits`.
    total: u128,
    /// Fractions of zats burned by settlements, in the same scale.
    burned_frac: u128,
    shares: u128,
    /// The unit exponent `shares` is written in: rescales so far times `rescale_bits`.
    unit: u64,
    rescales: u64,
    /// Virtual shares and zats in the price (zero without `virtual_offset`).
    v_shares: u128,
    v_zats: u128,
    bonds: BTreeMap<BondId, Bond>,
    fins: BTreeMap<FinId, Fin>,
    /// `(bond shares + bank shares, finalizer)` for every finalizer with any.
    rank_index: BTreeSet<(Line, FinId)>,
    /// Finalizers holding a bank as zats.
    idle: BTreeSet<FinId>,
    roster: Vec<FinId>,
    burned: u128,
    work: u64,
    wide: u64,
    conversions: u64,
    /// The most bits the share count and the pool total have needed.
    max_bits: (u32, u32),
    writes: u64,
    absence: Absence,
    history: Option<History>,
    /// Blocks paid so far; changes made during block `n` are tagged `n`.
    blocks_done: u32,
    undoing: bool,
    paid_roster: Vec<FinId>,
    /// Idle finalizers' stake lines, under `kinetic_idle`.
    kinetic: crate::kinetic::Kinetic,
    /// Undo records per block, newest last; `None` when journaling is off.
    journal: Option<std::collections::VecDeque<BlockUndo>>,
}

impl SharePool {
    pub fn new(policy: Policy, opts: Options) -> Self {
        assert!(matches!(opts.dust, Dust::ToPool | Dust::Burn), "a share pool keeps dust in the pool or burns it");
        assert!(policy.commission != Commission::PerBondToRosterTarget, "one global pool needs one rate for every bond");
        assert!(policy.compound_period.is_none(), "a share pool compounds every block");
        assert!(policy.participation != Participation::ForfeitNonSigners, "one global pool needs one rate for every bond");
        let () = ASSUME_VALUES_WITHIN_MAX_MONEY;
        // Headroom: values up to 16 × MAX_MONEY (< 2^55) keep `zats << share_bits` and the share
        // count (at most the total in zats times 2^share_bits) inside u128.
        assert!(opts.share_bits <= 72, "zats << share_bits must fit u128 for amounts up to 16 × MAX_MONEY (< 2^55)");
        assert!(opts.rescale_bits <= opts.share_bits, "a rescale keeps a share worth at most 2^(Δ - share_bits) <= 1 zat");
        assert!(opts.rescale_bits == 0 || !opts.virtual_offset, "a virtual holder would need rescaling too");
        assert!(opts.total_frac_bits <= 40, "a total of up to 2^51 zats with 40 fractional bits stays well inside u128");
        let banks_fit = match opts.banks {
            BankRep::Zats => policy.bank_earns != BankEarns::Always,
            BankRep::Shares => policy.bank_earns == BankEarns::Always,
            BankRep::RosterShares => policy.bank_earns == BankEarns::RosterOnly,
        };
        assert!(banks_fit, "{:?} banks cannot implement {:?}", opts.banks, policy.bank_earns);
        assert!(!opts.commission_in_shares || opts.banks != BankRep::Zats, "commission in shares needs banks that hold shares");
        assert!(policy.idle_bank_counts || opts.banks != BankRep::Zats, "banks as zats are not split into roster and idle");
        let (v_shares, v_zats) = if opts.virtual_offset { (1u128 << opts.share_bits, 1) } else { (0, 0) };
        SharePool {
            policy,
            opts,
            total: 0,
            burned_frac: 0,
            shares: 0,
            unit: 0,
            rescales: 0,
            v_shares,
            v_zats,
            bonds: BTreeMap::new(),
            fins: BTreeMap::new(),
            rank_index: BTreeSet::new(),
            idle: BTreeSet::new(),
            roster: Vec::new(),
            burned: 0,
            work: 0,
            wide: 0,
            conversions: 0,
            max_bits: (0, 0),
            writes: 0,
            journal: None,
            kinetic: crate::kinetic::Kinetic::new(),
            absence: Absence::default(),
            history: None,
            blocks_done: 0,
            undoing: false,
            paid_roster: Vec::new(),
        }
    }

    fn note_bits(&mut self) {
        let bits = |x: u128| 128 - x.leading_zeros();
        self.max_bits.0 = self.max_bits.0.max(bits(self.shares));
        self.max_bits.1 = self.max_bits.1.max(bits(self.total));
    }

    pub fn new_simple(policy: Policy, dust: Dust, share_bits: u32) -> Self {
        let banks = if policy.bank_earns == BankEarns::Always { BankRep::Shares } else { BankRep::Zats };
        Self::new(policy, Options::new(share_bits, dust, banks))
    }

    fn fb(&self) -> u32 {
        self.opts.total_frac_bits
    }

    fn total_zats(&self) -> u128 {
        self.total >> self.fb()
    }

    fn price_parts(&self) -> (u128, u128) {
        (self.total + (self.v_zats << self.fb()), self.shares + self.v_shares)
    }

    fn worth_with(&self, shares: u128, wide: &mut u64) -> u128 {
        let (t, s) = self.price_parts();
        if s == 0 {
            0
        } else {
            mul_div(shares, t, s, wide)
        }
    }

    fn worth(&mut self, shares: u128) -> u128 {
        let mut wide = self.wide;
        let w = self.worth_with(shares, &mut wide);
        self.wide = wide;
        w
    }

    fn worth_ro(&self, shares: u128) -> u128 {
        self.worth_with(shares, &mut 0) >> self.fb()
    }

    /// Adds `zats` to the pool and returns the shares minted for them, rounded down so the pool
    /// never owes more than it holds.
    fn mint(&mut self, zats: u64) -> u128 {
        self.mint_scaled((zats as u128) << self.fb())
    }

    /// As `mint`, for a value scaled by `2^total_frac_bits`.
    fn mint_scaled(&mut self, value: u128) -> u128 {
        let (t, s) = self.price_parts();
        let minted = if s == 0 {
            // A remnant with no holder left is nobody's; it was burned when the last share left.
            debug_assert_eq!(self.total, 0);
            // `2^share_bits` shares a zat, proportionally below one.
            mul_div(value, 1 << self.opts.share_bits, 1 << self.fb(), &mut self.wide)
        } else {
            assert!(t > 0, "a pool with shares holds value: settling floors, so the last holder alone empties it");
            mul_div(value, s, t, &mut self.wide)
        };
        self.total += value;
        self.shares += minted;
        self.note_bits();
        minted
    }

    /// Removes `shares` and returns their exact value, scaled, now out of the pool.
    fn settle_scaled(&mut self, shares: u128) -> u128 {
        let exact = self.worth(shares).min(self.total);
        self.total -= exact;
        self.shares -= shares;
        if self.shares == 0 && self.total > 0 && !self.opts.virtual_offset {
            self.burned_frac += self.total;
            self.total = 0;
        }
        exact
    }

    /// Removes `shares` and pays their value in whole zats, burning the fraction.
    fn settle(&mut self, shares: u128) -> u64 {
        let exact = self.settle_scaled(shares);
        let mask = (1u128 << self.fb()) - 1;
        self.burned_frac += exact & mask;
        u64::try_from(exact >> self.fb()).expect("a bond's value is within MAX_MONEY")
    }

    /// `(held, burned)` from the pool scalars and the banks. The fractions held (the total's and
    /// idle banks') and the fractions burned always sum to whole zats, since only whole zats
    /// enter; the whole zats among the held fractions are held, the rest burned.
    fn ledger_of(&self, total: u128, burned: u128, burned_frac: u128, banks: &[Fin]) -> Ledger {
        let (fb, mask) = (self.fb(), (1u128 << self.fb()) - 1);
        let held_frac = (total & mask) + banks.iter().map(|x| x.bank_frac).sum::<u128>();
        let held = (total >> fb) + banks.iter().map(|x| x.bank_zats as u128).sum::<u128>() + (held_frac >> fb);
        Ledger { held, burned: burned + ((burned_frac + (held_frac & mask)) >> fb) }
    }

    /// Keeps a share worth at most `2^(Δ − share_bits)` zats: once it is worth more, multiplies
    /// every share count by `2^Δ` (or a power of it), lazily, by raising the unit exponent.
    fn rescale_if_needed(&mut self) {
        let d = self.opts.rescale_bits;
        if d == 0 || self.shares == 0 {
            return;
        }
        // A share is worth more than 2^(Δ − k) zats exactly when S < T · 2^(k − Δ). The bound
        // is below 2^127: T < 2^55 zats and k − Δ ≤ 72.
        let floor = self.total_zats() << (self.opts.share_bits - d);
        if self.shares >= floor {
            return;
        }
        let mut bits = 0u32;
        // After the loop S < floor · 2^Δ ≤ T · 2^k < 2^127.
        while self.shares << bits < floor {
            bits += d;
        }
        if self.opts.kinetic_idle {
            let (t, sh) = self.price_parts();
            self.kinetic.set_price(t, sh);
            self.kinetic.rescale(bits);
        }
        self.shares <<= bits;
        self.unit += bits as u64;
        self.rescales += 1;
        self.note_bits();
    }

    fn bond_now(&self, bond: BondId) -> Option<Bond> {
        self.bonds.get(&bond).map(|b| Bond { shares: up(b.shares, b.unit, self.unit), unit: self.unit, ..*b })
    }

    fn fin_now(&self, f: FinId) -> Fin {
        self.fins.get(&f).copied().unwrap_or(Fin { unit: self.unit, ..Fin::default() }).in_unit(self.unit)
    }

    fn log(&mut self, undo: impl FnOnce(&Self) -> Undo) {
        if self.journal.as_ref().is_some_and(|j| !j.is_empty()) {
            let record = undo(self);
            self.journal.as_mut().and_then(|j| j.back_mut()).expect("checked").entries.push(record);
        }
    }

    fn log_bond(&mut self, bond: BondId) {
        self.log(|me| Undo::Bond(bond, me.bonds.get(&bond).copied()));
    }

    /// Records a bond's state after a change, for historical queries.
    fn record_bond(&mut self, bond: BondId) {
        if self.undoing {
            return;
        }
        let (tag, now) = (self.blocks_done, self.bonds.get(&bond).copied());
        if let Some(h) = self.history.as_mut() {
            let log = h.bond_log.entry(bond).or_default();
            match log.last_mut() {
                Some(last) if last.0 == tag => last.1 = now,
                _ => {
                    log.push((tag, now));
                    h.touched.last_mut().expect("a block is open").0.push(bond);
                }
            }
        }
    }

    fn record_fin(&mut self, f: FinId) {
        if self.undoing {
            return;
        }
        let (tag, now) = (self.blocks_done, self.fins.get(&f).copied());
        if let Some(h) = self.history.as_mut() {
            let log = h.fin_log.entry(f).or_default();
            match log.last_mut() {
                Some(last) if last.0 == tag => last.1 = now,
                _ => {
                    log.push((tag, now));
                    h.touched.last_mut().expect("a block is open").1.push(f);
                }
            }
        }
    }

    /// Turns on per-height history. Call before the first block.
    pub fn enable_history(&mut self) {
        self.history = Some(History { touched: vec![(Vec::new(), Vec::new())], ..History::default() });
    }

    fn block_state(&self, h: u32) -> Option<&BlockState> {
        self.history.as_ref()?.blocks.get(h as usize)
    }

    /// The worth in zats after block `b` of `shares` written in unit `unit`.
    fn worth_at(&self, shares: u128, unit: u64, b: &BlockState) -> u128 {
        self.worth_scaled_at(shares, unit, b) >> self.fb()
    }

    /// As `worth_at`, scaled by `2^total_frac_bits`.
    fn worth_scaled_at(&self, shares: u128, unit: u64, b: &BlockState) -> u128 {
        let (t, s) = (b.total + (self.v_zats << self.fb()), b.shares + self.v_shares);
        if s == 0 {
            0
        } else {
            mul_div(up(shares, unit, b.unit), t, s, &mut 0)
        }
    }

    /// A finalizer's state after block `h` (empty if it held nothing then).
    fn fin_at(&self, f: FinId, h: u32) -> Option<Fin> {
        let b = self.block_state(h)?;
        Some(at(self.history.as_ref()?.fin_log.get(&f), h).unwrap_or(Fin { unit: b.unit, ..Fin::default() }))
    }

    /// A bond's value after block `h`, if it was active then.
    pub fn value_at(&self, bond: BondId, h: u32) -> Option<u64> {
        let b = self.block_state(h)?;
        let x = at(self.history.as_ref()?.bond_log.get(&bond), h)?;
        Some(u64::try_from(self.worth_at(x.shares, x.unit, b)).expect("a bond's value is within MAX_MONEY"))
    }

    /// A bond's finalizer after block `h`, if it was active then.
    pub fn target_at(&self, bond: BondId, h: u32) -> Option<FinId> {
        at(self.history.as_ref()?.bond_log.get(&bond), h).map(|x| x.fin)
    }

    /// A finalizer's bank after block `h`.
    pub fn bank_at(&self, f: FinId, h: u32) -> Option<u64> {
        let (b, fin) = (self.block_state(h)?, self.fin_at(f, h)?);
        Some(u64::try_from((self.worth_scaled_at(fin.bank_shares, fin.unit, b) + fin.idle(self.fb())) >> self.fb()).expect("a bank is within MAX_MONEY"))
    }

    /// A finalizer's stake (voting power) after block `h`, as `stake_of` computed it then.
    pub fn stake_at(&self, f: FinId, h: u32) -> Option<u64> {
        let (b, fin) = (self.block_state(h)?, self.fin_at(f, h)?);
        let idle = if self.policy.idle_bank_counts { fin.idle(self.fb()) } else { 0 };
        Some(u64::try_from((self.worth_scaled_at(fin.line(), fin.unit, b) + idle) >> self.fb()).expect("a stake is within MAX_MONEY"))
    }

    /// The bond-shares part of a finalizer's stake after block `h`: `floor(Σ shares × price)`.
    pub fn bond_stake_at(&self, f: FinId, h: u32) -> Option<u64> {
        let (b, fin) = (self.block_state(h)?, self.fin_at(f, h)?);
        Some(u64::try_from(self.worth_at(fin.bond_shares, fin.unit, b)).expect("a stake is within MAX_MONEY"))
    }

    /// The roster block `h` was paid with.
    pub fn roster_at(&self, h: u32) -> Option<Vec<FinId>> {
        self.block_state(h).map(|b| b.roster.clone())
    }

    /// `(held, burned)` after block `h`, as `ledger()` reported it then.
    pub fn ledger_at(&self, h: u32) -> Option<Ledger> {
        let b = self.block_state(h)?;
        let hist = self.history.as_ref()?;
        let banks: Vec<Fin> = hist.fin_log.keys().filter_map(|&f| at(hist.fin_log.get(&f), h)).collect();
        Some(self.ledger_of(b.total, b.burned, b.burned_frac, &banks))
    }

    /// Every bond active after block `h` (a scan, for tests and explorers).
    pub fn bonds_at(&self, h: u32) -> Vec<BondId> {
        let Some(hist) = self.history.as_ref() else { return Vec::new() };
        hist.bond_log.keys().copied().filter(|&b| at(hist.bond_log.get(&b), h).is_some()).collect()
    }

    pub fn blocks_recorded(&self) -> u32 {
        self.history.as_ref().map_or(0, |h| h.blocks.len() as u32)
    }

    /// The roster the last block was paid with.
    pub fn paid_roster(&self) -> Vec<FinId> {
        self.paid_roster.clone()
    }

    /// Bytes the history holds: per block the scalars and roster, per change a key and state.
    pub fn history_bytes(&self) -> usize {
        self.history.as_ref().map_or(0, |h| {
            h.blocks.iter().map(|b| 16 * 4 + 8 + 4 * b.roster.len()).sum::<usize>()
                + h.bond_log.values().map(|l| l.len() * (4 + 4 + 16 + 8 + 4)).sum::<usize>()
                + h.fin_log.values().map(|l| l.len() * (4 + 4 + 16 + 16 + 8 + 16 + 8)).sum::<usize>()
        })
    }

    /// Sets finalizer `f` to `fin` (or removes it), keeping the rank index and idle set in step.
    fn set_fin(&mut self, f: FinId, fin: Option<Fin>) {
        if let Some(before) = self.fins.get(&f) {
            self.rank_index.remove(&(before.key(), f));
        }
        match fin.filter(|x| !x.is_empty()) {
            Some(x) => {
                self.fins.insert(f, x);
                if x.line() > 0 {
                    self.rank_index.insert((x.key(), f));
                }
                if x.idle(self.opts.total_frac_bits) > 0 {
                    self.idle.insert(f);
                } else {
                    self.idle.remove(&f);
                }
            }
            None => {
                self.fins.remove(&f);
                self.idle.remove(&f);
            }
        }
        self.sync_kinetic(f);
        self.record_fin(f);
    }

    /// Turns on undo journaling, keeping at most `depth` blocks.
    pub fn enable_journal(&mut self) {
        self.journal = Some(std::collections::VecDeque::new());
    }

    /// Starts a block's undo record. Call before the block's actions.
    pub fn begin_block(&mut self, depth: usize) {
        let record = BlockUndo {
            total: self.total,
            burned_frac: self.burned_frac,
            shares: self.shares,
            unit: self.unit,
            burned: self.burned,
            roster: self.roster.clone(),
            entries: Vec::new(),
        };
        let journal = self.journal.as_mut().expect("journaling is on");
        journal.push_back(record);
        while journal.len() > depth {
            // The oldest block is final now; its record is no longer needed.
            journal.pop_front();
        }
    }

    /// Reverts the newest block, actions and payout alike. Call only between blocks, after a
    /// block's `pay`: the history layer counts whole blocks, and undoing a block whose payout has
    /// not happened would truncate the wrong records.
    pub fn undo_block(&mut self) {
        let record = self.journal.as_mut().and_then(|j| j.pop_back()).expect("a block to undo was recorded");
        self.undoing = true;
        // Every count this block did not write is in a unit no later than the block's first.
        let rescaled = record.unit != self.unit;
        self.unit = record.unit;
        for undo in record.entries.into_iter().rev() {
            match undo {
                Undo::Bond(b, Some(old)) => {
                    self.bonds.insert(b, old);
                }
                Undo::Bond(b, None) => {
                    self.bonds.remove(&b);
                }
                Undo::Fin(f, old) => self.set_fin(f, old),
            }
        }
        self.total = record.total;
        self.burned_frac = record.burned_frac;
        self.shares = record.shares;
        self.burned = record.burned;
        self.roster = record.roster;
        if rescaled && self.opts.kinetic_idle {
            // The tournament's untouched lines are in the undone unit: rebuild it in this one.
            self.kinetic = crate::kinetic::Kinetic::new();
            for f in self.idle.clone() {
                self.sync_kinetic(f);
            }
        }
        self.undoing = false;
        // History: drop the undone block's records (and the open, empty record after it).
        self.blocks_done -= 1;
        let tag = self.blocks_done;
        if let Some(h) = self.history.as_mut() {
            h.touched.pop();
            let (bonds, fins) = h.touched.pop().expect("the undone block was recorded");
            for b in bonds {
                let log = h.bond_log.get_mut(&b).expect("touched bonds are logged");
                if log.last().is_some_and(|&(t, _)| t == tag) {
                    log.pop();
                }
                if log.is_empty() {
                    h.bond_log.remove(&b);
                }
            }
            for f in fins {
                let log = h.fin_log.get_mut(&f).expect("touched finalizers are logged");
                if log.last().is_some_and(|&(t, _)| t == tag) {
                    log.pop();
                }
                if log.is_empty() {
                    h.fin_log.remove(&f);
                }
            }
            h.blocks.pop();
            h.touched.push((Vec::new(), Vec::new()));
        }
    }

    /// Bytes the journal holds now, at the sizes in `UNDO_*_BYTES`.
    pub fn journal_bytes(&self) -> usize {
        self.journal.as_ref().map_or(0, |j| {
            j.iter()
                .map(|b| {
                    UNDO_BLOCK_BYTES
                        + b.entries.iter().map(|e| if matches!(e, Undo::Bond(..)) { UNDO_BOND_BYTES } else { UNDO_FIN_BYTES }).sum::<usize>()
                })
                .sum()
        })
    }

    /// Consensus state equality, ignoring counters and the journal.
    pub fn same_state(&self, other: &SharePool) -> bool {
        self.total == other.total
            && self.burned_frac == other.burned_frac
            && self.shares == other.shares
            && self.unit == other.unit
            && self.burned == other.burned
            && self.bonds == other.bonds
            && self.fins == other.fins
            && self.rank_index == other.rank_index
            && self.idle == other.idle
            && self.roster == other.roster
    }

    fn update_fin(&mut self, f: FinId, change: impl FnOnce(&mut Fin)) {
        self.writes += 1;
        self.log(|me| Undo::Fin(f, me.fins.get(&f).copied()));
        let unit = self.unit;
        let entry = self.fins.entry(f).or_insert(Fin { unit, ..Fin::default() });
        let before = entry.key();
        *entry = entry.in_unit(unit);
        change(entry);
        let after = entry.key();
        let (idle, empty) = (entry.idle(self.opts.total_frac_bits) > 0, entry.is_empty());
        if empty {
            self.fins.remove(&f);
        }
        self.rank_index.remove(&(before, f));
        if after.shares > 0 {
            self.rank_index.insert((after, f));
        }
        if idle {
            self.idle.insert(f);
        } else {
            self.idle.remove(&f);
        }
        self.sync_kinetic(f);
        self.record_fin(f);
    }

    fn sync_kinetic(&mut self, f: FinId) {
        if !self.opts.kinetic_idle {
            return;
        }
        let fb = self.opts.total_frac_bits;
        match self.fins.get(&f).copied().filter(|x| x.idle(fb) > 0) {
            Some(x) => self.kinetic.upsert(f, x.in_unit(self.unit).line(), x.idle(fb)),
            None => self.kinetic.remove(f),
        }
    }

    fn stake_of(&self, f: FinId) -> u64 {
        let fin = self.fin_now(f);
        // The integer stake is the floor of the exact one, bonds and bank together.
        let idle = if self.policy.idle_bank_counts { fin.idle(self.fb()) } else { 0 };
        u64::try_from((self.worth_with(fin.line(), &mut 0) + idle) >> self.fb()).expect("a stake is within MAX_MONEY")
    }

    fn compute_roster(&mut self) -> Vec<FinId> {
        let n = self.policy.roster_n;
        match self.opts.banks {
            BankRep::Shares => {
                self.work += n as u64;
                self.rank_index.iter().rev().take(n).map(|&(_, f)| f).collect()
            }
            BankRep::RosterShares => {
                // The roster ranks integer stakes, ties to the larger key. Start from the top `n`
                // lines; θ is the N-th integer stake among them. Anyone else in the top `n` has a
                // stake of at least θ: either a line whose floored worth reaches θ (a range of the
                // index, which catches ties a line order alone would miss) or an idle bank.
                let mut candidates: BTreeSet<FinId> = self.rank_index.iter().rev().take(n).map(|&(_, f)| f).collect();
                let top: Vec<FinId> = candidates.iter().copied().collect();
                let theta = if top.len() < n { 0 } else { top.iter().map(|&f| self.stake_of(f)).min().unwrap_or(0) };
                let (t, sh) = self.price_parts();
                if theta > 0 && t > 0 {
                    // ⌊line · t / sh⌋ >> fb ≥ θ  ⇔  line ≥ ⌈θ · 2^fb · sh / t⌉.
                    let need = BigUint::from(theta) << self.opts.total_frac_bits;
                    let need = (need * BigUint::from(sh) + BigUint::from(t) - 1u32) / BigUint::from(t);
                    if let Some(lmin) = need.to_u128() {
                        let from = Line { shares: lmin, unit: self.unit };
                        let more: Vec<FinId> = self.rank_index.range((from, 0)..).map(|&(_, f)| f).collect();
                        candidates.extend(more);
                    }
                } else if theta == 0 {
                    candidates.extend(self.rank_index.iter().map(|&(_, f)| f));
                }
                if self.policy.idle_bank_counts && self.opts.kinetic_idle {
                    // Only idle finalizers at or above the N-th stake can displace one.
                    self.kinetic.set_price(t, sh);
                    let before = self.kinetic.work;
                    let extra = self.kinetic.at_least((theta as u128) << self.opts.total_frac_bits, &top);
                    self.work += self.kinetic.work - before;
                    candidates.extend(extra);
                } else if self.policy.idle_bank_counts {
                    candidates.extend(self.idle.iter().copied());
                } else {
                    let () = ASSUME_IDLE_BANK_EXCLUDED_FROM_STAKE;
                }
                self.work += candidates.len() as u64;
                rank(candidates.into_iter().map(|f| (f, self.stake_of(f))).collect(), n)
            }
            BankRep::Zats => {
                let finalizers: Vec<FinId> = self.fins.keys().copied().collect();
                self.work += finalizers.len() as u64;
                rank(finalizers.into_iter().map(|f| (f, self.stake_of(f))).collect(), n)
            }
        }
    }

    /// Under `RosterShares`, settles the banks of finalizers that left the roster to idle zats
    /// and mints the idle banks of those that joined.
    fn convert_banks(&mut self, roster: &[FinId]) {
        if self.opts.banks != BankRep::RosterShares {
            return;
        }
        let old: Vec<FinId> = std::mem::take(&mut self.roster);
        for f in old.iter().filter(|f| !roster.contains(f)) {
            let bank_shares = self.fin_now(*f).bank_shares;
            if bank_shares > 0 {
                self.conversions += 1;
                // Exactly, so the bank rejoins with what it had.
                let exact = self.settle_scaled(bank_shares);
                let fb = self.fb();
                self.update_fin(*f, |x| {
                    x.bank_shares = 0;
                    let idle = x.idle(fb) + exact;
                    x.bank_zats = u64::try_from(idle >> fb).expect("a bank is within MAX_MONEY");
                    x.bank_frac = idle & ((1u128 << fb) - 1);
                });
            }
        }
        for f in roster.iter().filter(|f| !old.contains(f)) {
            let idle = self.fins.get(f).map_or(0, |x| x.idle(self.fb()));
            if idle > 0 {
                self.conversions += 1;
                let minted = self.mint_scaled(idle);
                self.update_fin(*f, |x| {
                    x.bank_zats = 0;
                    x.bank_frac = 0;
                    x.bank_shares += minted;
                });
            }
        }
        self.roster = roster.to_vec();
    }

    /// `floor(a * b * c / (d * e))`, wide when the products overflow u128.
    fn mul2_div2(&mut self, a: u128, b: u128, c: u128, d: u128, e: u128) -> u128 {
        if let (Some(num), Some(den)) = (a.checked_mul(b).and_then(|x| x.checked_mul(c)), d.checked_mul(e)) {
            return num / den;
        }
        self.wide += 1;
        let r = BigUint::from(a) * BigUint::from(b) * BigUint::from(c) / (BigUint::from(d) * BigUint::from(e));
        r.to_u128().expect("minted commission shares are fewer than the pool's shares")
    }

    fn pay_commission(&mut self, fp: u64, weights: &[(FinId, u128)]) {
        let wtotal: u128 = weights.iter().map(|&(_, w)| w).sum();
        if wtotal == 0 {
            self.burned += fp as u128;
            return;
        }
        let (t, s) = self.price_parts();
        if self.opts.commission_in_shares && s > 0 {
            // Every roster bank holds shares here, so the whole pool goes in at the current price.
            let mut minted_total = 0u128;
            for &(f, w) in weights {
                self.work += 1;
                let minted = self.mul2_div2(w, (fp as u128) << self.opts.total_frac_bits, s, wtotal, t);
                minted_total += minted;
                self.update_fin(f, |x| x.bank_shares += minted);
            }
            self.total += (fp as u128) << self.opts.total_frac_bits;
            self.shares += minted_total;
            return;
        }
        let mut credits: Vec<(FinId, u64)> =
            weights.iter().map(|&(f, w)| (f, mul_div(w, fp as u128, wtotal, &mut self.wide) as u64)).collect();
        let dust = fp - credits.iter().map(|&(_, c)| c).sum::<u64>();
        if self.opts.dust == Dust::ToPool {
            credits[0].1 += dust;
        } else {
            self.burned += dust as u128;
        }
        for (f, c) in credits {
            self.work += 1;
            if self.opts.banks == BankRep::Zats {
                self.update_fin(f, |x| x.bank_zats += c);
            } else {
                let minted = self.mint(c);
                self.update_fin(f, |x| x.bank_shares += minted);
            }
        }
    }
}

impl Model for SharePool {
    fn name(&self) -> String {
        let banks = match self.opts.banks {
            BankRep::Zats => "",
            BankRep::Shares => "/bank-shares",
            BankRep::RosterShares => "/roster-bank-shares",
        };
        let cis = if self.opts.commission_in_shares { "/commission-shares" } else { "" };
        let v = if self.opts.virtual_offset { "/virtual" } else { "" };
        let f = if self.fb() > 0 { format!("/T-frac{}", self.fb()) } else { String::new() };
        let f = if self.opts.kinetic_idle { f + "/kinetic" } else { f };
        let f = if self.opts.rescale_bits > 0 { format!("{f}/rescale{}", self.opts.rescale_bits) } else { f };
        format!("share-pool/k{}/{:?}{banks}{cis}{v}{f}", self.opts.share_bits, self.opts.dust)
    }

    fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId) {
        let () = ASSUME_BOND_PRINCIPAL_FIXED_BETWEEN_ACTIONS;
        let shares = self.mint(amount);
        self.writes += 2;
        self.log_bond(bond);
        self.bonds.insert(bond, Bond { shares, unit: self.unit, fin: finalizer });
        self.record_bond(bond);
        self.update_fin(finalizer, |x| x.bond_shares += shares);
    }

    fn retarget(&mut self, bond: BondId, to: FinId) {
        let Bond { shares, unit, fin: from } = self.bond_now(bond).expect("the workload retargets only active bonds");
        self.writes += 1;
        self.log_bond(bond);
        self.bonds.insert(bond, Bond { shares, unit, fin: to });
        self.record_bond(bond);
        self.update_fin(from, |x| x.bond_shares -= shares);
        self.update_fin(to, |x| x.bond_shares += shares);
    }

    fn unbond(&mut self, bond: BondId) -> u64 {
        let () = ASSUME_VALUE_FIXED_AT_UNBOND;
        self.log_bond(bond);
        let Bond { shares, fin: f, .. } = self.bond_now(bond).expect("the workload unbonds only active bonds");
        self.bonds.remove(&bond);
        self.record_bond(bond);
        self.writes += 2;
        self.update_fin(f, |x| x.bond_shares -= shares);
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
        if self.opts.banks == BankRep::Shares {
            let () = ASSUME_BANK_IS_VIRTUAL_BOND;
        }
        let fp = pos_total / COMMISSION_DIVISOR;
        let bp = pos_total - fp;

        let roster = self.compute_roster();
        // Commission weights are the stakes the roster was ranked by, before any bank converts.
        let absence = self.absence;
        let signed = |f: &FinId| self.policy.participation == Participation::Ignored || !absence.absent(*f);
        let weights: Vec<(FinId, u128)> = roster
            .iter()
            .filter(|f| signed(f))
            .map(|&f| (f, if self.policy.commission == Commission::RosterByStake { self.stake_of(f) as u128 } else { 1 }))
            .collect();
        self.convert_banks(&roster);

        // Bond pool: the pool earns as one holder, beside any banks that earn as plain zats.
        let outside: Vec<FinId> = match (self.opts.banks, self.policy.bank_earns) {
            (BankRep::Zats, BankEarns::RosterOnly) => roster.iter().copied().filter(|f| self.fins.get(f).is_some_and(|x| x.bank_zats != 0)).collect(),
            _ => Vec::new(),
        };
        let earning: u128 = self.total_zats() + outside.iter().map(|f| self.fins[f].bank_zats as u128).sum::<u128>();
        self.work += 1 + outside.len() as u64;
        let payable = self.policy.payable(bp, earning);
        self.burned += (bp - payable) as u128;
        if earning == 0 {
            self.burned += payable as u128;
        } else {
            let mut paid = 0u64;
            for f in &outside {
                let bank = self.fins[f].bank_zats;
                // At most `payable`, so it fits u64.
                let reward = mul_div(bank as u128, payable as u128, earning, &mut self.wide) as u64;
                self.update_fin(*f, |x| x.bank_zats += reward);
                paid += reward;
            }
            let to_pool = mul_div(self.total_zats(), payable as u128, earning, &mut self.wide) as u64;
            self.total += (to_pool as u128) << self.opts.total_frac_bits;
            paid += to_pool;
            let dust = payable - paid;
            if self.opts.dust == Dust::ToPool && self.shares > 0 {
                self.total += (dust as u128) << self.opts.total_frac_bits;
            } else {
                self.burned += dust as u128;
            }
        }
        // Before commission mints at the new price.
        self.rescale_if_needed();

        self.pay_commission(fp, &weights);
        self.rescale_if_needed();
        self.writes += 1;
        self.note_bits();
        self.paid_roster = roster;
        if let Some(h) = self.history.as_mut() {
            h.blocks.push(BlockState {
                total: self.total,
                shares: self.shares,
                unit: self.unit,
                burned: self.burned,
                burned_frac: self.burned_frac,
                roster: self.paid_roster.clone(),
            });
            h.touched.push((Vec::new(), Vec::new()));
        }
        self.blocks_done += 1;
    }

    fn value(&self, bond: BondId) -> u64 {
        u64::try_from(self.worth_ro(self.bond_now(bond).expect("an active bond").shares)).expect("a bond's value is within MAX_MONEY")
    }

    fn bank(&self, finalizer: FinId) -> u64 {
        let fin = self.fin_now(finalizer);
        u64::try_from((self.worth_with(fin.bank_shares, &mut 0) + fin.idle(self.fb())) >> self.fb()).expect("a bank is within MAX_MONEY")
    }

    fn stakes(&self) -> Vec<(FinId, u64)> {
        self.fins.keys().map(|&f| (f, self.stake_of(f))).collect()
    }

    fn roster(&self, n: usize) -> Vec<FinId> {
        if self.opts.banks == BankRep::Shares {
            self.rank_index.iter().rev().take(n).map(|&(_, f)| f).collect()
        } else {
            rank(self.stakes(), n)
        }
    }

    fn ledger(&self) -> Ledger {
        let banks: Vec<Fin> = self.fins.values().copied().collect();
        self.ledger_of(self.total, self.burned, self.burned_frac, &banks)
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
        let bits = format!("S≤2^{} T≤2^{}", self.max_bits.0, self.max_bits.1);
        let bits = if self.opts.rescale_bits > 0 { format!("{bits}, rescales {} (E = {})", self.rescales, self.unit) } else { bits };
        match self.opts.banks {
            BankRep::RosterShares => format!("{bits}, conversions {}, idle banks {}", self.conversions, self.idle.len()),
            _ => bits,
        }
    }
}
