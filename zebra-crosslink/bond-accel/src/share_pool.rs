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
//!
//! With `roster_index`, commission is weighted by share count (exact stake) instead of integer
//! stake, which makes every roster finalizer's line grow by the same factor each block. The
//! roster then shares one multiplicative index `I`: a member records its line and the index when
//! it joined, its line now is `floor(line₀ · I / I₀)`, and its bank is that less its bond shares.
//! A block's commission multiplies `I` once, so a block in which no bond moves overwrites a
//! handful of scalars instead of writing every roster bank. `I` only grows, so a member's line
//! never falls below what it joined with: no member's bank can go negative, and no join or
//! leave changes another member's numbers.

use std::collections::{BTreeMap, BTreeSet};

use num_bigint::BigUint;
use num_traits::ToPrimitive;

use crate::assumptions::*;
use crate::decisions::*;
use crate::lifecycle::{Unbonding, Unbondings};
use crate::model::{rank, BondId, FinId, Key, Ledger, Model};
use crate::policy::{Absence, BankEarns, Commission, Dust, Participation, Policy, COMMISSION_DIVISOR};
use crate::units::{up, Count as Line};
use crate::wide::{checked_mul_div, mul_div, mul_div_ceil};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BankRep {
    Zats,
    Shares,
    RosterShares,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    /// Weight commission by share count and hold the roster as a pool inside the pool, so a
    /// block's commission is one addition (see the module docs). Needs `commission_in_shares`
    /// and stake-weighted commission.
    pub roster_index: bool,
}

impl Options {
    pub fn new(share_bits: u32, dust: Dust, banks: BankRep) -> Self {
        Options { share_bits, dust, banks, commission_in_shares: false, virtual_offset: false, total_frac_bits: 0, kinetic_idle: false, rescale_bits: 0, roster_index: false }
    }

    /// Every pencilled decision at once (see [`crate::decisions`]): today's bank rule with the
    /// kinetic tournament, k = 40 rescaled by 2^8, a 32-bit fixed-point total, burned dust and
    /// commission minted into bank shares. Use with a policy whose banks earn on the roster only.
    pub fn pencilled() -> Self {
        Options {
            share_bits: 40,
            dust: Dust::Burn,
            banks: BankRep::RosterShares,
            commission_in_shares: true,
            virtual_offset: false,
            total_frac_bits: 32,
            kinetic_idle: true,
            rescale_bits: 8,
            roster_index: false,
        }
    }

    /// What the node runs: every pencilled choice, with commission weighted by share count
    /// through the roster index, so a block in which no bond moves writes a few scalars instead
    /// of every roster bank (chosen for the node 2026-12-30; see
    /// `DECISION_COMMISSION_IN_SHARES_BY_INTEGER_STAKE`). Use with [`Policy::NODE`].
    pub fn node() -> Self {
        Options { roster_index: true, ..Options::pencilled() }
    }
}

/// A finalizer's state, as the pool stores it: public so a caller can store it and give it back
/// to [`SharePool::from_rows`]. Read values through the pool, never from these fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fin {
    pub bond_shares: u128,
    pub bank_shares: u128,
    pub bank_zats: u64,
    /// An idle bank's fraction of a zat, scaled by `2^total_frac_bits`: a bank leaving the
    /// roster settles exactly, so it rejoins with what it had.
    pub bank_frac: u128,
    /// The unit exponent the share counts are written in.
    pub unit: u64,
    /// Under `roster_index`, a roster member's line when it joined (in `unit`, like the share
    /// counts) and the roster index then; its stored `bank_shares` is 0 and the bank is derived.
    pub line0: u128,
    pub i0: u128,
    /// Under `roster_index`, whether the finalizer is in the roster pool.
    pub in_group: bool,
}

impl Fin {
    fn line(&self) -> u128 {
        self.bond_shares + self.bank_shares
    }
    fn is_empty(&self) -> bool {
        self.bond_shares == 0 && self.bank_shares == 0 && self.bank_zats == 0 && self.bank_frac == 0 && self.line0 == 0 && !self.in_group
    }
    /// A roster-pool member's counts made explicit at roster index `i`: its line is
    /// `floor(line₀ · i / i₀)`, its bank the line less its bond shares.
    fn materialize(self, i: u128, unit: u64) -> Fin {
        let fin = self.in_unit(unit);
        if !fin.in_group {
            return fin;
        }
        let line = mul_div(fin.line0, i, fin.i0, &mut 0);
        assert!(line >= fin.bond_shares, "a roster member's line never falls below its join line, which covers its bonds");
        Fin { bank_shares: line - fin.bond_shares, ..fin }
    }
    /// The idle bank, scaled by `2^fb`.
    fn idle(&self, fb: u32) -> u128 {
        ((self.bank_zats as u128) << fb) + self.bank_frac
    }
    /// Sets the idle bank to `v`, scaled by `2^fb`.
    fn set_idle(&mut self, v: u128, fb: u32) {
        self.bank_zats = u64::try_from(v >> fb).expect("a bank is within MAX_MONEY");
        self.bank_frac = v & ((1u128 << fb) - 1);
    }
    /// The same finalizer with its counts in unit `to`.
    fn in_unit(self, to: u64) -> Fin {
        Fin { bond_shares: up(self.bond_shares, self.unit, to), bank_shares: up(self.bank_shares, self.unit, to), line0: up(self.line0, self.unit, to), unit: to, ..self }
    }
    fn key(&self) -> Line {
        Line { shares: self.line(), unit: self.unit }
    }
}

/// A bond: its shares, the unit they are written in, and its finalizer. Public so a caller can
/// store it and give it back to [`SharePool::from_rows`]; read its value through the pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bond<F> {
    pub shares: u128,
    pub unit: u64,
    pub fin: F,
}

/// The pool after one block's payout: what every historical query at that height reads.
#[derive(Clone, Debug, PartialEq, Eq)]
struct BlockState {
    total: u128,
    shares: u128,
    unit: u64,
    burned: u128,
    burned_frac: u128,
    /// Values held for unbonding bonds, for the ledger at this height.
    unbonding: u128,
    /// The roster index (`roster_index`).
    group_i: u128,
}

/// Per-height history: one `BlockState` per block, plus each bond's and finalizer's state at
/// every block that changed it. Every query is a `&self` function of a height, so no query can
/// change what another returns, whatever the order, batching or timing.
#[derive(Clone, Debug)]
pub struct History<B, F> {
    blocks: Vec<BlockState>,
    /// Each distinct paid roster from the height it took effect, sorted as ranked: a member at a
    /// height is named by its index in it.
    rosters: Vec<(u32, Vec<F>)>,
    bond_log: BTreeMap<B, Vec<(u32, Option<Bond<F>>)>>,
    fin_log: BTreeMap<F, Vec<(u32, Option<Fin>)>>,
    /// Keys each block touched, so undoing a block truncates exactly its records.
    touched: Vec<(Vec<B>, Vec<F>)>,
}

impl<B, F> Default for History<B, F> {
    fn default() -> Self {
        History { blocks: Vec::new(), rosters: Vec::new(), bond_log: BTreeMap::new(), fin_log: BTreeMap::new(), touched: Vec::new() }
    }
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
enum Undo<B, F> {
    Bond(B, Option<Bond<F>>),
    Fin(F, Option<Fin>),
    Unbonding(B, Option<Unbonding<F>>),
}

/// What undoing one block needs: the pool scalars and roster at its start, and the old value of
/// every entry it changed, in order.
#[derive(Clone, Debug)]
struct BlockUndo<B, F> {
    total: u128,
    bond_shares: u128,
    burned_frac: u128,
    shares: u128,
    unit: u64,
    burned: u128,
    roster: Vec<F>,
    paid_roster: Vec<F>,
    group_r: u128,
    group_i: u128,
    group_n: u32,
    entries: Vec<Undo<B, F>>,
}

/// The roster index's one, `2^96`, and the size at which it is rebased to one (`2^120`, a
/// `2^24`-fold growth): 96 fractional bits keep a block's rounding of the index far below a
/// share on any line, and 8 bits are left for the products' headroom.
const INDEX_ONE: u128 = 1 << 96;
const INDEX_REBASE: u128 = 1 << 120;

/// Bytes a bond's state takes past its key (`Bond`'s shares, unit and target), for finalizer
/// keys of `kf` bytes.
fn bond_value_bytes(kf: usize) -> usize {
    16 + 8 + kf
}

/// Bytes a finalizer's state takes past its key: `Fin`'s share counts, bank, unit, join line
/// and index, and flag.
const FIN_VALUE_BYTES: usize = 16 + 16 + 8 + 16 + 8 + 16 + 16 + 1;

/// Bytes an undo record would take on disk or in memory, a key plus the old value, for keys of
/// `kb` and `kf` bytes and a roster of `n`.
fn undo_bytes(kb: usize, kf: usize, n: usize) -> (usize, usize, usize, usize) {
    let bond = kb + 1 + bond_value_bytes(kf);
    let fin = kf + 1 + FIN_VALUE_BYTES;
    let block = 16 * 4 + 8 + 2 * kf * n + 16 + 16 + 4;
    let unbonding = kb + 1 + 8 + kf;
    (bond, fin, block, unbonding)
}

/// The shares a deposit of `value` mints into a pool of value `t` and `s` shares, `value` and
/// `t` scaled by `2^frac_bits`: `floor(value · s / t)`, rounded in the pool's favour, or
/// `2^share_bits` shares a zat (proportionally below one) into a pool with no shares.
pub(crate) fn mint_count(value: u128, t: u128, s: u128, share_bits: u32, frac_bits: u32, wide: &mut u64) -> u128 {
    if s == 0 {
        mul_div(value, 1 << share_bits, 1 << frac_bits, wide)
    } else {
        assert!(t > 0, "a pool with shares holds value: settling floors, so the last holder alone empties it");
        mul_div(value, s, t, wide)
    }
}

/// What the pool owes in whole zats, split as the node's value pools are: see
/// [`SharePool::pool_values`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolValues {
    pub delegated: u64,
    pub banks: u64,
    pub unbonding: u64,
}

/// What one block left, for a caller that stores the pool: see [`SharePool::oldest_block_rows`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockRows<B, F> {
    pub pool: PoolRow<F>,
    /// Every bond the block changed: its active row and its unbonding row, either `None`.
    pub bonds: Vec<(B, Option<Bond<F>>, Option<Unbonding<F>>)>,
    /// Every finalizer the block changed, `None` where it holds nothing now.
    pub fins: Vec<(F, Option<Fin>)>,
}

/// The pool's scalars and rosters as a caller stores them: see [`SharePool::from_rows`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolRow<F> {
    pub total: u128,
    pub burned_frac: u128,
    pub shares: u128,
    pub unit: u64,
    pub group_r: u128,
    pub group_i: u128,
    pub group_n: u32,
    pub burned: u128,
    pub roster: Vec<F>,
    pub paid_roster: Vec<F>,
}

#[derive(Clone, Debug)]
pub struct SharePool<B = BondId, F = FinId> {
    policy: Policy,
    opts: Options,
    /// The pool total in zats scaled by `2^total_frac_bits`.
    total: u128,
    /// Fractions of zats burned by settlements, in the same scale.
    burned_frac: u128,
    shares: u128,
    /// The shares every bond holds together (not banks), in `unit`: the bonds' part of the pool,
    /// so the value the bonds hold together is one multiplication (see [`SharePool::pool_values`]).
    bond_shares: u128,
    /// Every idle bank together, scaled by `2^total_frac_bits`.
    idle_total: u128,
    /// Bonds (active or unbonding) and finalizers whose stored state changed since the last
    /// [`SharePool::take_changed`], so a caller that stores the pool writes only those.
    changed_bonds: BTreeSet<B>,
    changed_fins: BTreeSet<F>,
    /// The unit exponent `shares` is written in: rescales so far times `rescale_bits`.
    unit: u64,
    /// The roster pool (`roster_index`): its global shares (in `unit`, the sum of its members'
    /// exact lines), its index, and its member count.
    group_r: u128,
    group_i: u128,
    group_n: u32,
    rescales: u64,
    index_rebases: u64,
    /// Virtual shares and zats in the price (zero without `virtual_offset`).
    v_shares: u128,
    v_zats: u128,
    bonds: BTreeMap<B, Bond<F>>,
    /// Bonds between unbonding and withdrawal, with their fixed values.
    unbondings: Unbondings<B, F>,
    fins: BTreeMap<F, Fin>,
    /// `(bond shares + bank shares, finalizer)` for every finalizer with any.
    rank_index: BTreeSet<(Line, F)>,
    /// Finalizers holding a bank as zats.
    idle: BTreeSet<F>,
    roster: Vec<F>,
    burned: u128,
    work: u64,
    wide: u64,
    conversions: u64,
    /// The most bits the share count and the pool total have needed.
    max_bits: (u32, u32),
    writes: u64,
    /// The workload's absences (by `u32` id), for the [`Model`] impl.
    absence: Absence,
    /// Roster indices that missed the next block's signature, for keyed callers.
    absent: BTreeSet<u16>,
    history: Option<History<B, F>>,
    /// Blocks paid so far; changes made during block `n` are tagged `n`.
    blocks_done: u32,
    undoing: bool,
    paid_roster: Vec<F>,
    /// Idle finalizers' stake lines, under `kinetic_idle`.
    kinetic: crate::kinetic::Kinetic<F>,
    /// Undo records per block, newest last; `None` when journaling is off.
    journal: Option<std::collections::VecDeque<BlockUndo<B, F>>>,
}

impl<B: Key, F: Key> SharePool<B, F> {
    /// A pool keyed by the node's key types (or any [`Key`]); ties break by their order.
    pub fn with_keys(policy: Policy, opts: Options) -> Self {
        let () = DECISION_KEYS_GENERIC_IN_NODE_ORDER;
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
        assert!(
            !opts.roster_index || (opts.commission_in_shares && opts.banks != BankRep::Zats && policy.commission == Commission::RosterByStake),
            "the roster index needs commission in shares, banks that hold shares, and stake-weighted commission"
        );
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
            bond_shares: 0,
            idle_total: 0,
            changed_bonds: BTreeSet::new(),
            changed_fins: BTreeSet::new(),
            unit: 0,
            group_r: 0,
            group_i: INDEX_ONE,
            group_n: 0,
            rescales: 0,
            index_rebases: 0,
            v_shares,
            v_zats,
            bonds: BTreeMap::new(),
            unbondings: Unbondings::default(),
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
            absent: BTreeSet::new(),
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
        let () = DECISION_DEPOSIT_ROUNDS_TO_POOL;
        let (t, s) = self.price_parts();
        // A remnant with no holder left is nobody's; it was burned when the last share left.
        debug_assert!(s > 0 || self.total == 0);
        let minted = mint_count(value, t, s, self.opts.share_bits, self.fb(), &mut self.wide);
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
            let () = DECISION_REMNANT_BURNED;
            self.burned_frac += self.total;
            self.total = 0;
        }
        exact
    }

    /// Removes `shares` and pays their value in whole zats, burning the fraction.
    fn settle(&mut self, shares: u128) -> u64 {
        let () = DECISION_TOTAL_FIXED_POINT_32;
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
        let () = DECISION_SHARE_SCALE_K40_RESCALE8;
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
        self.bond_shares <<= bits;
        self.group_r <<= bits;
        self.unit += bits as u64;
        self.rescales += 1;
        self.note_bits();
    }

    /// Grows every roster member's line by `(R + m) / R`. Normally one multiplication of the
    /// index; if that would take it past `2^120` (a `2^24`-fold growth since the last rebase, or
    /// one block's commission dwarfing the roster's stake, as under the dust ratchet), every
    /// member is instead rebased to its line grown by that factor, rounded down, and the index
    /// to one: O(N) for that block. Either way the members' floored lines never sum to more than
    /// the pool holds, and none falls.
    fn grow_index(&mut self, minted: u128) {
        let (r, grown_r) = (self.group_r, self.group_r + minted);
        match checked_mul_div(self.group_i, grown_r, r, &mut self.wide) {
            Some(i) if i < INDEX_REBASE => self.group_i = i,
            _ => {
                let members: Vec<F> = self.fins.iter().filter(|(_, x)| x.in_group).map(|(&f, _)| f).collect();
                let (i, unit) = (self.group_i, self.unit);
                for f in members {
                    self.update_fin(f, |x| {
                        let now = x.materialize(i, unit).line();
                        x.line0 = mul_div(now, grown_r, r, &mut 0);
                        x.i0 = INDEX_ONE;
                    });
                }
                self.group_i = INDEX_ONE;
                self.index_rebases += 1;
            }
        }
    }

    fn bond_now(&self, bond: B) -> Option<Bond<F>> {
        self.bonds.get(&bond).map(|b| Bond { shares: up(b.shares, b.unit, self.unit), unit: self.unit, ..*b })
    }

    fn fin_now(&self, f: F) -> Fin {
        self.fins.get(&f).copied().unwrap_or(Fin { unit: self.unit, ..Fin::default() }).materialize(self.group_i, self.unit)
    }

    fn log(&mut self, undo: impl FnOnce(&Self) -> Undo<B, F>) {
        if self.journal.as_ref().is_some_and(|j| !j.is_empty()) {
            let record = undo(self);
            self.journal.as_mut().and_then(|j| j.back_mut()).expect("checked").entries.push(record);
        }
    }

    fn log_bond(&mut self, bond: B) {
        self.changed_bonds.insert(bond);
        self.log(|me| Undo::Bond(bond, me.bonds.get(&bond).copied()));
    }

    /// Records a bond's state after a change, for historical queries.
    fn record_bond(&mut self, bond: B) {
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

    fn record_fin(&mut self, f: F) {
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
    fn fin_at(&self, f: F, h: u32) -> Option<Fin> {
        let b = self.block_state(h)?;
        let fin = at(self.history.as_ref()?.fin_log.get(&f), h).unwrap_or(Fin { unit: b.unit, ..Fin::default() });
        // In the block's unit, so the line is scaled up before it is floored, as the live read does.
        Some(fin.materialize(b.group_i, b.unit))
    }

    /// A bond's value after block `h`, if it was active then.
    pub fn value_at(&self, bond: B, h: u32) -> Option<u64> {
        let b = self.block_state(h)?;
        let x = at(self.history.as_ref()?.bond_log.get(&bond), h)?;
        Some(u64::try_from(self.worth_at(x.shares, x.unit, b)).expect("a bond's value is within MAX_MONEY"))
    }

    /// A bond's finalizer after block `h`, if it was active then.
    pub fn target_at(&self, bond: B, h: u32) -> Option<F> {
        at(self.history.as_ref()?.bond_log.get(&bond), h).map(|x| x.fin)
    }

    /// A finalizer's bank after block `h`.
    pub fn bank_at(&self, f: F, h: u32) -> Option<u64> {
        let (b, fin) = (self.block_state(h)?, self.fin_at(f, h)?);
        Some(u64::try_from((self.worth_scaled_at(fin.bank_shares, fin.unit, b) + fin.idle(self.fb())) >> self.fb()).expect("a bank is within MAX_MONEY"))
    }

    /// A finalizer's stake (voting power) after block `h`, as `stake_of` computed it then.
    pub fn stake_at(&self, f: F, h: u32) -> Option<u64> {
        let (b, fin) = (self.block_state(h)?, self.fin_at(f, h)?);
        let idle = if self.policy.idle_bank_counts { fin.idle(self.fb()) } else { 0 };
        Some(u64::try_from((self.worth_scaled_at(fin.line(), fin.unit, b) + idle) >> self.fb()).expect("a stake is within MAX_MONEY"))
    }

    /// The bond-shares part of a finalizer's stake after block `h`: `floor(Σ shares × price)`.
    pub fn bond_stake_at(&self, f: F, h: u32) -> Option<u64> {
        let (b, fin) = (self.block_state(h)?, self.fin_at(f, h)?);
        Some(u64::try_from(self.worth_at(fin.bond_shares, fin.unit, b)).expect("a stake is within MAX_MONEY"))
    }

    /// The roster block `h` was paid with, sorted as ranked.
    pub fn roster_at(&self, h: u32) -> Option<Vec<F>> {
        self.roster_slice_at(h).map(<[F]>::to_vec)
    }

    fn roster_slice_at(&self, h: u32) -> Option<&[F]> {
        self.block_state(h)?;
        let rosters = &self.history.as_ref()?.rosters;
        let i = rosters.partition_point(|&(tag, _)| tag <= h);
        Some(if i == 0 { &[] } else { &rosters[i - 1].1 })
    }

    /// The roster member at index `i` (0 is the largest stake) of block `h`'s roster.
    pub fn roster_member_at(&self, h: u32, i: u16) -> Option<F> {
        self.roster_slice_at(h)?.get(i as usize).copied()
    }

    /// Finalizer `f`'s index in block `h`'s roster, if it was on it.
    pub fn roster_index_at(&self, h: u32, f: F) -> Option<u16> {
        let i = self.roster_slice_at(h)?.iter().position(|&x| x == f)?;
        Some(u16::try_from(i).expect("a roster has at most 65,536 members"))
    }

    /// Distinct rosters the history holds.
    pub fn rosters_recorded(&self) -> usize {
        self.history.as_ref().map_or(0, |h| h.rosters.len())
    }

    /// `(held, burned)` after block `h`, as `ledger()` reported it then.
    pub fn ledger_at(&self, h: u32) -> Option<Ledger> {
        let b = self.block_state(h)?;
        let hist = self.history.as_ref()?;
        let banks: Vec<Fin> = hist.fin_log.keys().filter_map(|&f| at(hist.fin_log.get(&f), h)).collect();
        let mut ledger = self.ledger_of(b.total, b.burned, b.burned_frac, &banks);
        ledger.held += b.unbonding;
        Some(ledger)
    }

    /// Every bond active after block `h` (a scan, for tests and explorers).
    pub fn bonds_at(&self, h: u32) -> Vec<B> {
        let Some(hist) = self.history.as_ref() else { return Vec::new() };
        hist.bond_log.keys().copied().filter(|&b| at(hist.bond_log.get(&b), h).is_some()).collect()
    }

    pub fn blocks_recorded(&self) -> u32 {
        self.history.as_ref().map_or(0, |h| h.blocks.len() as u32)
    }

    /// The roster the last block was paid with.
    pub fn paid_roster(&self) -> Vec<F> {
        self.paid_roster.clone()
    }

    /// Bytes the history holds: per block the scalars, per distinct roster its keys, per change a
    /// key and state.
    pub fn history_bytes(&self) -> usize {
        let (kb, kf) = (std::mem::size_of::<B>(), std::mem::size_of::<F>());
        self.history.as_ref().map_or(0, |h| {
            h.blocks.len() * (16 * 6 + 8)
                + h.rosters.iter().map(|(_, r)| 4 + kf * r.len()).sum::<usize>()
                + h.bond_log.values().map(|l| l.len() * (kb + 4 + bond_value_bytes(kf))).sum::<usize>()
                + h.fin_log.values().map(|l| l.len() * (kf + 4 + FIN_VALUE_BYTES)).sum::<usize>()
        })
    }

    /// Sets finalizer `f` to `fin` (or removes it), keeping the rank index and idle set in step.
    fn set_fin(&mut self, f: F, fin: Option<Fin>) {
        let fb = self.opts.total_frac_bits;
        if let Some(before) = self.fins.get(&f) {
            self.rank_index.remove(&(before.key(), f));
            self.idle_total -= before.idle(fb);
        }
        if let Some(after) = fin.filter(|x| !x.is_empty()) {
            self.idle_total += after.idle(fb);
        }
        self.changed_fins.insert(f);
        match fin.filter(|x| !x.is_empty()) {
            Some(x) => {
                self.fins.insert(f, x);
                if x.line() > 0 && !x.in_group {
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
        let () = ASSUME_REORG_DEPTH_BOUNDED;
        let record = BlockUndo {
            total: self.total,
            bond_shares: self.bond_shares,
            burned_frac: self.burned_frac,
            shares: self.shares,
            unit: self.unit,
            burned: self.burned,
            roster: self.roster.clone(),
            paid_roster: self.paid_roster.clone(),
            group_r: self.group_r,
            group_i: self.group_i,
            group_n: self.group_n,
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
                    self.changed_bonds.insert(b);
                    self.bonds.insert(b, old);
                }
                Undo::Bond(b, None) => {
                    self.changed_bonds.insert(b);
                    self.bonds.remove(&b);
                }
                Undo::Fin(f, old) => self.set_fin(f, old),
                Undo::Unbonding(b, old) => {
                    self.changed_bonds.insert(b);
                    self.unbondings.restore(b, old)
                }
            }
        }
        self.total = record.total;
        self.bond_shares = record.bond_shares;
        self.burned_frac = record.burned_frac;
        self.shares = record.shares;
        self.burned = record.burned;
        self.roster = record.roster;
        self.paid_roster = record.paid_roster;
        self.group_r = record.group_r;
        self.group_i = record.group_i;
        self.group_n = record.group_n;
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
            if h.rosters.last().is_some_and(|&(t, _)| t == tag) {
                h.rosters.pop();
            }
            h.touched.push((Vec::new(), Vec::new()));
        }
    }

    /// Bytes the journal holds now, at the sizes in `UNDO_*_BYTES`.
    pub fn journal_bytes(&self) -> usize {
        let (bond, fin, block, unbonding) = undo_bytes(std::mem::size_of::<B>(), std::mem::size_of::<F>(), self.policy.roster_n);
        self.journal.as_ref().map_or(0, |j| {
            j.iter()
                .map(|b| {
                    block
                        + b.entries
                            .iter()
                            .map(|e| match e {
                                Undo::Bond(..) => bond,
                                Undo::Fin(..) => fin,
                                Undo::Unbonding(..) => unbonding,
                            })
                            .sum::<usize>()
                })
                .sum()
        })
    }

    /// Consensus state equality, ignoring counters and the journal.
    pub fn same_state(&self, other: &Self) -> bool {
        self.total == other.total
            && self.burned_frac == other.burned_frac
            && self.shares == other.shares
            && self.bond_shares == other.bond_shares
            && self.idle_total == other.idle_total
            && self.unit == other.unit
            && self.group_r == other.group_r
            && self.group_i == other.group_i
            && self.group_n == other.group_n
            && self.burned == other.burned
            && self.bonds == other.bonds
            && self.unbondings == other.unbondings
            && self.fins == other.fins
            && self.rank_index == other.rank_index
            && self.idle == other.idle
            && self.roster == other.roster
    }

    fn update_fin(&mut self, f: F, change: impl FnOnce(&mut Fin)) {
        self.writes += 1;
        self.log(|me| Undo::Fin(f, me.fins.get(&f).copied()));
        let unit = self.unit;
        let fb = self.opts.total_frac_bits;
        let entry = self.fins.entry(f).or_insert(Fin { unit, ..Fin::default() });
        let before = entry.key();
        let idle_before = entry.idle(fb);
        *entry = entry.in_unit(unit);
        change(entry);
        let after = entry.key();
        self.idle_total = self.idle_total - idle_before + entry.idle(fb);
        self.changed_fins.insert(f);
        let in_group = entry.in_group;
        let (idle, empty) = (entry.idle(self.opts.total_frac_bits) > 0, entry.is_empty());
        if empty {
            self.fins.remove(&f);
        }
        self.rank_index.remove(&(before, f));
        if after.shares > 0 && !in_group && !empty {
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

    fn sync_kinetic(&mut self, f: F) {
        if !self.opts.kinetic_idle {
            return;
        }
        let fb = self.opts.total_frac_bits;
        match self.fins.get(&f).copied().filter(|x| x.idle(fb) > 0) {
            Some(x) => self.kinetic.upsert(f, x.in_unit(self.unit).line(), x.idle(fb)),
            None => self.kinetic.remove(f),
        }
    }

    fn stake_of(&self, f: F) -> u64 {
        let fin = self.fin_now(f);
        // The integer stake is the floor of the exact one, bonds and bank together.
        let idle = if self.policy.idle_bank_counts { fin.idle(self.fb()) } else { 0 };
        u64::try_from((self.worth_with(fin.line(), &mut 0) + idle) >> self.fb()).expect("a stake is within MAX_MONEY")
    }

    /// Puts finalizer `f`'s whole line into the roster pool, recording it and the index. No
    /// rounding, and no other member's numbers change.
    fn group_join(&mut self, f: F) {
        let fin = self.fin_now(f);
        assert!(!fin.in_group, "a finalizer joins the roster pool once");
        let line = fin.line();
        let i = self.group_i;
        self.group_r += line;
        self.group_n += 1;
        self.update_fin(f, |x| {
            x.bank_shares = 0;
            x.line0 = line;
            x.i0 = i;
            x.in_group = true;
        });
    }

    /// Takes finalizer `f` out of the roster pool with its line, `floor(line₀ · I / I₀)`, as
    /// explicit bond and bank shares; the floor's fraction stays in the pool. If it was the last
    /// member, what the pool still holds is nobody's, and is burned like any remnant.
    fn group_leave(&mut self, f: F) {
        let fin = self.fin_now(f);
        assert!(fin.in_group, "only a member leaves the roster pool");
        self.group_r -= fin.line();
        self.group_n -= 1;
        let bank = fin.bank_shares;
        self.update_fin(f, |x| {
            x.bank_shares = bank;
            x.line0 = 0;
            x.i0 = 0;
            x.in_group = false;
        });
        if self.group_n == 0 && self.group_r > 0 {
            let () = DECISION_REMNANT_BURNED;
            let rest = self.group_r;
            self.group_r = 0;
            let exact = self.settle_scaled(rest);
            self.burned_frac += exact;
        }
    }

    /// Changes finalizer `f`'s bond shares: a roster-pool member leaves the pool around the
    /// change and rejoins, so its bank is kept and the other members' lines are not touched.
    fn change_bonds(&mut self, f: F, change: impl FnOnce(&mut Fin)) {
        if self.fins.get(&f).is_some_and(|x| x.in_group) {
            self.group_leave(f);
            self.update_fin(f, change);
            if self.fins.get(&f).is_some_and(|x| x.line() > 0) {
                self.group_join(f);
            }
        } else {
            self.update_fin(f, change);
        }
    }

    /// Puts every roster finalizer with stake that is not in the roster pool into it: new
    /// arrivals, and members that left it around a bond action (a member whose bank was empty
    /// and whose last bond left, then re-bonded) while keeping their seat.
    fn join_roster_members(&mut self, roster: &[F]) {
        for &f in roster {
            if self.fins.get(&f).is_some_and(|x| x.line() > 0 && !x.in_group) {
                self.group_join(f);
            }
        }
    }

    /// Under `roster_index`: the members are the roster's finalizers, so they stay out of the
    /// rank index; the roster is ranked from them, the top of the index (and its tie range at
    /// the N-th stake) and the idle banks that can reach it.
    fn compute_roster_indexed(&mut self) -> Vec<F> {
        let n = self.policy.roster_n;
        // Members are the finalizers actually in the roster pool; a seat whose finalizer has
        // nothing left (or re-bonded and is now in the index) is found like any other candidate.
        let members: Vec<F> = self.roster.iter().copied().filter(|f| self.fins.get(f).is_some_and(|x| x.in_group)).collect();
        // Only roster finalizers join the pool: one off the roster would be in neither the
        // members nor the rank index while it still earned commission.
        assert_eq!(members.len(), self.group_n as usize, "the roster pool holds only roster finalizers");
        let mut candidates: BTreeSet<F> = members.iter().copied().collect();
        candidates.extend(self.rank_index.iter().rev().take(n).map(|&(_, f)| f));
        let mut stakes: Vec<u64> = candidates.iter().map(|&f| self.stake_of(f)).collect();
        stakes.sort_unstable_by(|a, b| b.cmp(a));
        let theta = if stakes.len() < n { 0 } else { stakes[n - 1] };
        self.rank_candidates(candidates, theta, &members)
    }

    /// Ranks `candidates` (which hold the top `n` lines, or the roster members, with `theta`
    /// the N-th integer stake among them) widened by everyone else who can reach `theta`: a
    /// range of the index, which catches ties a line order alone would miss, and the idle banks.
    fn rank_candidates(&mut self, mut candidates: BTreeSet<F>, theta: u64, top: &[F]) -> Vec<F> {
        let n = self.policy.roster_n;
        let (t, sh) = self.price_parts();
        if theta > 0 && t > 0 {
            // ⌊line · t / sh⌋ >> fb ≥ θ  ⇔  line ≥ ⌈θ · 2^fb · sh / t⌉.
            let need = BigUint::from(theta) << self.opts.total_frac_bits;
            let need = (need * BigUint::from(sh) + BigUint::from(t) - 1u32) / BigUint::from(t);
            if let Some(lmin) = need.to_u128() {
                // Walk down from the top while lines reach `lmin`: O(k) for the k that do,
                // with no need for a smallest key to bound a range.
                let from = Line { shares: lmin, unit: self.unit };
                let more: Vec<F> = self.rank_index.iter().rev().take_while(|(l, _)| *l >= from).map(|&(_, f)| f).collect();
                candidates.extend(more);
            }
        } else if theta == 0 {
            candidates.extend(self.rank_index.iter().map(|&(_, f)| f));
        }
        if self.opts.banks == BankRep::RosterShares {
            if self.policy.idle_bank_counts && self.opts.kinetic_idle {
                // Only idle finalizers at or above the N-th stake can displace one.
                self.kinetic.set_price(t, sh);
                let before = self.kinetic.work;
                let extra = self.kinetic.at_least((theta as u128) << self.opts.total_frac_bits, top);
                self.work += self.kinetic.work - before;
                candidates.extend(extra);
            } else if self.policy.idle_bank_counts {
                candidates.extend(self.idle.iter().copied());
            } else {
                let () = ASSUME_IDLE_BANK_EXCLUDED_FROM_STAKE;
            }
        }
        self.work += candidates.len() as u64;
        rank(candidates.into_iter().map(|f| (f, self.stake_of(f))).collect(), n)
    }

    fn compute_roster(&mut self) -> Vec<F> {
        if self.opts.roster_index {
            return self.compute_roster_indexed();
        }
        let n = self.policy.roster_n;
        match self.opts.banks {
            BankRep::Shares => {
                self.work += n as u64;
                self.rank_index.iter().rev().take(n).map(|&(_, f)| f).collect()
            }
            BankRep::RosterShares => {
                let () = DECISION_BANK_RULE_TODAYS;
                // The roster ranks integer stakes, ties to the larger key. Start from the top `n`
                // lines; θ is the N-th integer stake among them.
                let candidates: BTreeSet<F> = self.rank_index.iter().rev().take(n).map(|&(_, f)| f).collect();
                let top: Vec<F> = candidates.iter().copied().collect();
                let theta = if top.len() < n { 0 } else { top.iter().map(|&f| self.stake_of(f)).min().unwrap_or(0) };
                self.rank_candidates(candidates, theta, &top)
            }
            BankRep::Zats => {
                let finalizers: Vec<F> = self.fins.keys().copied().collect();
                self.work += finalizers.len() as u64;
                rank(finalizers.into_iter().map(|f| (f, self.stake_of(f))).collect(), n)
            }
        }
    }

    /// Under `RosterShares`, settles the banks of finalizers that left the roster to idle zats
    /// and mints the idle banks of those that joined.
    fn convert_banks(&mut self, roster: &[F]) {
        if self.opts.roster_index {
            // Leavers take their lines out of the roster pool first, so their banks are explicit.
            let leaving: Vec<F> = self.roster.iter().copied().filter(|f| !roster.contains(f)).collect();
            for f in leaving {
                if self.fins.get(&f).is_some_and(|x| x.in_group) {
                    self.group_leave(f);
                }
            }
        }
        if self.opts.banks != BankRep::RosterShares {
            if self.opts.roster_index {
                self.join_roster_members(roster);
                self.roster = roster.to_vec();
            }
            return;
        }
        let old: Vec<F> = std::mem::take(&mut self.roster);
        for f in old.iter().filter(|f| !roster.contains(f)) {
            let bank_shares = self.fin_now(*f).bank_shares;
            if bank_shares > 0 {
                self.conversions += 1;
                // Exactly, so the bank rejoins with what it had.
                let exact = self.settle_scaled(bank_shares);
                let fb = self.fb();
                self.update_fin(*f, |x| {
                    x.bank_shares = 0;
                    x.set_idle(x.idle(fb) + exact, fb);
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
        if self.opts.roster_index {
            self.join_roster_members(roster);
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

    /// Under `roster_index`: the block's commission is minted into the roster pool in one
    /// addition; members that missed the block's signature sit out (O(absent)). Weights by share
    /// count, the alternative `DECISION_COMMISSION_IN_SHARES_BY_INTEGER_STAKE` names.
    fn pay_commission_indexed(&mut self, fp: u64, signers: &[F]) {
        let absent: Vec<F> = self.roster.iter().copied().filter(|f| !signers.contains(f) && self.fins.get(f).is_some_and(|x| x.in_group)).collect();
        for &f in &absent {
            self.group_leave(f);
        }
        let (t, s) = self.price_parts();
        if self.group_n == 0 || self.group_r == 0 || s == 0 {
            self.burned += fp as u128;
        } else {
            let value = (fp as u128) << self.fb();
            let minted = mul_div(value, s, t, &mut self.wide);
            // Every member's line grows by (R + m) / R; the index rounds down, so the members'
            // floored lines never sum to more than the pool holds.
            self.grow_index(minted);
            self.group_r += minted;
            self.shares += minted;
            self.total += value;
            self.work += 1;
        }
        for &f in &absent {
            if self.fins.get(&f).is_some_and(|x| x.line() > 0) {
                self.group_join(f);
            }
        }
    }

    fn pay_commission(&mut self, fp: u64, weights: &[(F, u128)]) {
        let wtotal: u128 = weights.iter().map(|&(_, w)| w).sum();
        if wtotal == 0 {
            self.burned += fp as u128;
            return;
        }
        let (t, s) = self.price_parts();
        if self.opts.commission_in_shares && s > 0 {
            let () = DECISION_COMMISSION_IN_SHARES_BY_INTEGER_STAKE;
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
        if self.opts.banks == BankRep::Zats && self.fb() > 0 {
            // Banks held beside the pool take their commission in the total's fixed point too,
            // so a small bank accrues its fraction a block instead of flooring to nothing, and a
            // conversion the exact rule allows stays covered.
            let () = DECISION_TOTAL_FIXED_POINT_32;
            let fb = self.fb();
            let fp_scaled = (fp as u128) << fb;
            let mut paid = 0u128;
            for (i, &(f, w)) in weights.iter().enumerate() {
                self.work += 1;
                let mut c = mul_div(w, fp_scaled, wtotal, &mut self.wide);
                if i == 0 && self.opts.dust == Dust::ToPool {
                    let all: u128 = weights.iter().map(|&(_, w)| mul_div(w, fp_scaled, wtotal, &mut 0)).sum();
                    c += fp_scaled - all;
                }
                paid += c;
                self.update_fin(f, |x| {
                    x.set_idle(x.idle(fb) + c, fb);
                });
            }
            self.burned_frac += fp_scaled - paid;
            return;
        }
        let mut credits: Vec<(F, u64)> =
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

impl<B: Key, F: Key> SharePool<B, F> {
    pub fn name(&self) -> String {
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
        let f = if self.opts.roster_index { f + "/roster-index" } else { f };
        format!("share-pool/k{}/{:?}{banks}{cis}{v}{f}", self.opts.share_bits, self.opts.dust)
    }

    pub fn create(&mut self, bond: B, amount: u64, finalizer: F) {
        let () = ASSUME_BOND_PRINCIPAL_FIXED_BETWEEN_ACTIONS;
        let shares = self.mint(amount);
        self.bond_shares += shares;
        self.writes += 2;
        self.log_bond(bond);
        self.bonds.insert(bond, Bond { shares, unit: self.unit, fin: finalizer });
        self.record_bond(bond);
        self.change_bonds(finalizer, |x| x.bond_shares += shares);
    }

    pub fn redelegate(&mut self, bond: B, to: F) {
        let Bond { shares, unit, fin: from } = self.bond_now(bond).expect("the workload redelegates only active bonds");
        self.writes += 1;
        self.log_bond(bond);
        self.bonds.insert(bond, Bond { shares, unit, fin: to });
        self.record_bond(bond);
        self.change_bonds(from, |x| x.bond_shares -= shares);
        self.change_bonds(to, |x| x.bond_shares += shares);
    }

    /// Removes an active bond from the pool and settles it: its value in whole zats and its
    /// finalizer.
    fn remove_active(&mut self, bond: B) -> (u64, F) {
        let () = ASSUME_VALUE_FIXED_AT_UNBOND;
        self.log_bond(bond);
        let Bond { shares, fin: f, .. } = self.bond_now(bond).expect("the workload removes only active bonds");
        self.bond_shares -= shares;
        self.bonds.remove(&bond);
        self.record_bond(bond);
        self.writes += 2;
        self.change_bonds(f, |x| x.bond_shares -= shares);
        (self.settle(shares), f)
    }

    fn log_unbonding(&mut self, bond: B) {
        self.changed_bonds.insert(bond);
        self.log(|me| Undo::Unbonding(bond, me.unbondings.get(bond)));
    }

    /// The bond starts unbonding: settled now, its whole zats held until withdrawal.
    pub fn unbond(&mut self, bond: B) -> u64 {
        let () = DECISION_UNBOND_FIXES_WHOLE_ZATS;
        let (value, f) = self.remove_active(bond);
        self.log_unbonding(bond);
        self.unbondings.begin(bond, value, f);
        value
    }

    /// Pays out an unbonding bond's fixed value.
    pub fn withdraw(&mut self, bond: B) -> u64 {
        self.writes += 1;
        self.log_unbonding(bond);
        self.unbondings.take(bond).expect("the workload withdraws only unbonding bonds")
    }

    /// A slash burns the bond, active or unbonding.
    pub fn burn(&mut self, bond: B) -> u64 {
        let () = ASSUME_SLASH_BURNS_WHOLE_BONDS;
        if self.unbondings.get(bond).is_some() {
            self.log_unbonding(bond);
        }
        let value = match self.unbondings.take(bond) {
            Some(value) => {
                self.writes += 1;
                value
            }
            None => self.remove_active(bond).0,
        };
        self.burned += value as u128;
        value
    }

    /// An unbonding bond's fixed value.
    pub fn unbonding(&self, bond: B) -> Option<u64> {
        self.unbondings.get(bond).map(|u| u.value)
    }

    /// `ConvertFinalizerReward`: `amount` zats of `finalizer`'s bank become a new
    /// bond aimed at it. The caller has checked `amount <= self.bank(finalizer)`.
    pub fn convert(&mut self, bond: B, finalizer: F, amount: u64) {
        let () = DECISION_CONVERSION_MOVES_CEIL_SHARES;
        let fb = self.fb();
        let fin = self.fin_now(finalizer);
        let need = (amount as u128) << fb;
        if fin.bank_shares > 0 {
            // Move the bank's shares worth at least `amount` to the bond: the bond reads exactly
            // `amount`, the finalizer's line (and so its stake and rank) does not change, and
            // nothing enters or leaves the pool.
            assert_eq!(fin.idle(fb), 0, "a bank is held as shares or as idle zats, not both");
            let (t, s) = self.price_parts();
            let moved = mul_div_ceil(need, s, t, &mut self.wide);
            assert!(moved <= fin.bank_shares, "the caller checked the bank covers the conversion");
            self.bond_shares += moved;
            self.writes += 2;
            self.log_bond(bond);
            self.bonds.insert(bond, Bond { shares: moved, unit: self.unit, fin: finalizer });
            self.record_bond(bond);
            if fin.in_group {
                // The member's line does not change: shares move from its derived bank to the bond.
                self.update_fin(finalizer, |x| x.bond_shares += moved);
            } else {
                self.update_fin(finalizer, |x| {
                    x.bank_shares -= moved;
                    x.bond_shares += moved;
                });
            }
        } else {
            // An idle bank (or a bank of plain zats) pays `amount`, minted as a deposit.
            assert!(fin.idle(fb) >= need, "the caller checked the bank covers the conversion");
            self.update_fin(finalizer, |x| {
                x.set_idle(x.idle(fb) - need, fb);
            });
            self.create(bond, amount, finalizer);
        }
    }

    /// Roster members (by index in the roster the next block is paid with) that missed its
    /// signature. Participation rules read it; it is cleared by the payout.
    pub fn set_absent(&mut self, roster_indices: impl IntoIterator<Item = u16>) {
        self.absent = roster_indices.into_iter().collect();
    }

    /// Pays one block's PoS total, with the absences given by [`Self::set_absent`].
    pub fn pay(&mut self, pos_total: u64) {
        assert!(
            self.policy.participation == Participation::Ignored || self.absence == Absence::default(),
            "absences by u32 id (set_absence) are read by Model::pay or pay_with; give roster indices with set_absent"
        );
        let absent = std::mem::take(&mut self.absent);
        self.pay_with(pos_total, |i, _| absent.contains(&i));
    }

    /// Pays one block's PoS total; `absent(i, f)` says whether roster member `f`, at index `i`,
    /// missed the block's signature.
    pub fn pay_with(&mut self, pos_total: u64, absent: impl Fn(u16, F) -> bool) {
        let () = ASSUME_POS_TOTAL_INDEPENDENT_OF_BONDS;
        let () = ASSUME_UNIFORM_RATE_ACROSS_BONDS;
        let () = ASSUME_RATE_INDEPENDENT_OF_BOND_AGE_AND_SIZE;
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
        let signed = |i: usize, f: F| self.policy.participation == Participation::Ignored || !absent(u16::try_from(i).expect("a roster has at most 65,536 members"), f);
        let signers: Vec<F> = roster.iter().enumerate().filter(|&(i, &f)| signed(i, f)).map(|(_, &f)| f).collect();
        // The roster index weights by share count, so it needs no integer stakes here.
        let weights: Vec<(F, u128)> = if self.opts.roster_index {
            Vec::new()
        } else {
            signers.iter().map(|&f| (f, if self.policy.commission == Commission::RosterByStake { self.stake_of(f) as u128 } else { 1 })).collect()
        };
        self.convert_banks(&roster);

        // Bond pool: the pool earns as one holder, beside any banks that earn as plain zats.
        let outside: Vec<F> = match (self.opts.banks, self.policy.bank_earns) {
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
            let () = DECISION_COMPOUND_EVERY_BLOCK;
            self.total += (to_pool as u128) << self.opts.total_frac_bits;
            paid += to_pool;
            let dust = payable - paid;
            if self.opts.dust == Dust::ToPool && self.shares > 0 {
                self.total += (dust as u128) << self.opts.total_frac_bits;
            } else {
                let () = DECISION_DUST_BURNED;
                self.burned += dust as u128;
            }
        }
        // Before commission mints at the new price.
        self.rescale_if_needed();

        if self.opts.roster_index {
            self.pay_commission_indexed(fp, &signers);
        } else {
            self.pay_commission(fp, &weights);
        }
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
                unbonding: self.unbondings.total(),
                group_i: self.group_i,
            });
            let () = DECISION_HISTORY_ROSTER_ON_CHANGE_BY_INDEX;
            if h.rosters.last().is_none_or(|(_, r)| *r != self.paid_roster) {
                h.rosters.push((self.blocks_done, self.paid_roster.clone()));
            }
            h.touched.push((Vec::new(), Vec::new()));
        }
        self.blocks_done += 1;
    }

    /// What the pool owes, in whole zats, split the way the node's value pools are: the bonds
    /// together, the banks together (with whatever the pool holds that no holder can read yet,
    /// so it is never less than the banks can read), and the unbonding bonds.
    ///
    /// Each part covers every holder in it: a bond reads `floor(shares · T / S)`, and the floor
    /// of a sum is at least the sum of floors; the banks' part is `floor(T + idle) − delegated`,
    /// which is at least `floor(T + idle − bonds' exact value)` because
    /// `floor(a) − floor(b) ≥ floor(a − b)`. The parts together are at most what entered, since
    /// every settlement paid at most its exact value.
    pub fn pool_values(&self) -> PoolValues {
        let fb = self.fb();
        let delegated = self.worth_with(self.bond_shares, &mut 0) >> fb;
        let held = (self.total + self.idle_total) >> fb;
        PoolValues {
            delegated: u64::try_from(delegated).expect("the pool holds at most MAX_MONEY"),
            banks: u64::try_from(held - delegated).expect("the pool holds at most MAX_MONEY"),
            unbonding: u64::try_from(self.unbondings.total()).expect("the pool holds at most MAX_MONEY"),
        }
    }

    /// The pool's scalars and rosters, for a caller that stores the pool.
    pub fn pool_row(&self) -> PoolRow<F> {
        PoolRow {
            total: self.total,
            burned_frac: self.burned_frac,
            shares: self.shares,
            unit: self.unit,
            group_r: self.group_r,
            group_i: self.group_i,
            group_n: self.group_n,
            burned: self.burned,
            roster: self.roster.clone(),
            paid_roster: self.paid_roster.clone(),
        }
    }

    /// A bond's stored state while it is active (its shares may be in an older unit).
    pub fn bond_row(&self, bond: B) -> Option<Bond<F>> {
        self.bonds.get(&bond).copied()
    }

    /// A finalizer's stored state (its counts may be in an older unit).
    pub fn fin_row(&self, f: F) -> Option<Fin> {
        self.fins.get(&f).copied()
    }

    /// A bond's state while it is unbonding.
    pub fn unbonding_row(&self, bond: B) -> Option<Unbonding<F>> {
        self.unbondings.get(bond)
    }

    /// The bonds and finalizers whose stored state changed since the last call: what a caller
    /// that stores the pool writes (or deletes, where the row is now `None`) after a block.
    pub fn take_changed(&mut self) -> (BTreeSet<B>, BTreeSet<F>) {
        (std::mem::take(&mut self.changed_bonds), std::mem::take(&mut self.changed_fins))
    }

    /// The pool a caller stored with [`Self::pool_row`], [`Self::bond_row`], [`Self::fin_row`]
    /// and [`Self::unbonding_row`]. Everything else (the rank index, the idle set and its
    /// tournament, the totals of bond shares and idle banks) is rebuilt from the rows, so a
    /// stored pool holds nothing that can disagree with them.
    pub fn from_rows(
        policy: Policy,
        opts: Options,
        pool: PoolRow<F>,
        bonds: impl IntoIterator<Item = (B, Bond<F>)>,
        fins: impl IntoIterator<Item = (F, Fin)>,
        unbondings: impl IntoIterator<Item = (B, Unbonding<F>)>,
    ) -> Self {
        let mut me = Self::with_keys(policy, opts);
        let PoolRow { total, burned_frac, shares, unit, group_r, group_i, group_n, burned, roster, paid_roster } = pool;
        (me.total, me.burned_frac, me.shares, me.unit) = (total, burned_frac, shares, unit);
        (me.group_r, me.group_i, me.group_n, me.burned) = (group_r, group_i, group_n, burned);
        (me.roster, me.paid_roster) = (roster, paid_roster);
        for (b, bond) in bonds {
            me.bond_shares += up(bond.shares, bond.unit, me.unit);
            assert!(me.bonds.insert(b, bond).is_none(), "a bond is stored once");
        }
        for (b, u) in unbondings {
            me.unbondings.begin(b, u.value, u.fin);
        }
        for (f, fin) in fins {
            me.set_fin(f, Some(fin));
        }
        assert!(me.bond_shares <= me.shares, "the bonds hold at most the pool's shares");
        me.changed_bonds.clear();
        me.changed_fins.clear();
        me
    }

    /// The rows the oldest block the journal holds left: the pool row as that block ended, and
    /// every bond and finalizer it changed, as it left them (`None` where it removed one). What a
    /// caller that stores the pool writes when it finalizes that block, before
    /// [`Self::forget_oldest_block`].
    ///
    /// A row the block changed is as it left it until a later block changes it, so it is the
    /// value the first later change found (its undo record), or the row now if none changed it.
    pub fn oldest_block_rows(&self) -> BlockRows<B, F> {
        let journal = self.journal.as_ref().expect("journaling is on");
        let oldest = journal.front().expect("a block was recorded");
        let mut bonds: BTreeMap<B, (Option<Bond<F>>, Option<Unbonding<F>>)> = BTreeMap::new();
        let mut fins: BTreeMap<F, Option<Fin>> = BTreeMap::new();
        // Both rows of every bond the block touched: a side it left alone may still have been
        // changed by a later block, and is then read from that block's record like the other.
        let mut keys = BTreeSet::new();
        for undo in &oldest.entries {
            match undo {
                Undo::Bond(b, _) | Undo::Unbonding(b, _) => {
                    keys.insert(*b);
                }
                Undo::Fin(f, _) => {
                    fins.insert(*f, None);
                }
            }
        }
        let (mut bond_done, mut unbonding_done, mut fin_done) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for record in journal.iter().skip(1) {
            for undo in &record.entries {
                match undo {
                    Undo::Bond(b, old) if keys.contains(b) && bond_done.insert(*b) => {
                        bonds.entry(*b).or_insert((None, None)).0 = *old;
                    }
                    Undo::Unbonding(b, old) if keys.contains(b) && unbonding_done.insert(*b) => {
                        bonds.entry(*b).or_insert((None, None)).1 = *old;
                    }
                    Undo::Fin(f, old) if fins.contains_key(f) && fin_done.insert(*f) => {
                        fins.insert(*f, *old);
                    }
                    _ => {}
                }
            }
        }
        // A side no later block changed is as it is now.
        for b in &keys {
            let entry = bonds.entry(*b).or_insert((None, None));
            if !bond_done.contains(b) {
                entry.0 = self.bonds.get(b).copied();
            }
            if !unbonding_done.contains(b) {
                entry.1 = self.unbondings.get(*b);
            }
        }
        for (f, row) in fins.iter_mut() {
            if !fin_done.contains(f) {
                *row = self.fins.get(f).copied();
            }
        }
        let pool = match journal.get(1) {
            Some(next) => PoolRow {
                total: next.total,
                burned_frac: next.burned_frac,
                shares: next.shares,
                unit: next.unit,
                group_r: next.group_r,
                group_i: next.group_i,
                group_n: next.group_n,
                burned: next.burned,
                roster: next.roster.clone(),
                paid_roster: next.paid_roster.clone(),
            },
            None => self.pool_row(),
        };
        BlockRows { pool, bonds: bonds.into_iter().map(|(b, (bond, unbonding))| (b, bond, unbonding)).collect(), fins: fins.into_iter().collect() }
    }

    /// How many blocks the journal holds undo records for.
    pub fn blocks_journaled(&self) -> usize {
        self.journal.as_ref().map_or(0, |journal| journal.len())
    }

    /// Forgets the oldest block's undo record, once that block can no longer be undone.
    pub fn forget_oldest_block(&mut self) {
        let journal = self.journal.as_mut().expect("journaling is on");
        assert!(journal.pop_front().is_some(), "a block to forget was recorded");
    }

    /// A slash burns finalizer `f`'s bank: its value leaves the pool. Returns the whole zats
    /// burned; the fraction is burned with them.
    pub fn burn_bank(&mut self, f: F) -> u64 {
        let () = ASSUME_SLASH_BURNS_WHOLE_BONDS;
        let in_group = self.fins.get(&f).is_some_and(|x| x.in_group);
        if in_group {
            self.group_leave(f);
        }
        let fb = self.fb();
        let fin = self.fin_now(f);
        let mut exact = fin.idle(fb);
        if fin.bank_shares > 0 {
            exact += self.settle_scaled(fin.bank_shares);
        }
        if exact > 0 {
            self.update_fin(f, |x| {
                x.bank_shares = 0;
                x.bank_zats = 0;
                x.bank_frac = 0;
            });
        }
        if in_group && self.fins.get(&f).is_some_and(|x| x.line() > 0) {
            self.group_join(f);
        }
        let whole = exact >> fb;
        self.burned += whole;
        self.burned_frac += exact & ((1u128 << fb) - 1);
        u64::try_from(whole).expect("a bank is within MAX_MONEY")
    }

    /// An active bond's value read from stored rows alone, as [`Self::value`] reads it from the
    /// pool those rows store.
    pub fn value_from_rows(opts: Options, pool: &PoolRow<F>, bond: &Bond<F>) -> u64 {
        assert!(!opts.virtual_offset, "stored rows hold no virtual holder");
        let worth = Self::worth_from_row(pool, up(bond.shares, bond.unit, pool.unit));
        u64::try_from(worth >> opts.total_frac_bits).expect("a bond's value is within MAX_MONEY")
    }

    /// A finalizer's bank read from stored rows alone, as [`Self::bank`] reads it.
    pub fn bank_from_rows(opts: Options, pool: &PoolRow<F>, fin: &Fin) -> u64 {
        assert!(!opts.virtual_offset, "stored rows hold no virtual holder");
        let fin = fin.materialize(pool.group_i, pool.unit);
        let fb = opts.total_frac_bits;
        u64::try_from((Self::worth_from_row(pool, fin.bank_shares) + fin.idle(fb)) >> fb).expect("a bank is within MAX_MONEY")
    }

    /// A finalizer's stake read from stored rows alone, as [`Self::stake`] reads it, under a
    /// policy whose idle banks count (the node's).
    pub fn stake_from_rows(opts: Options, pool: &PoolRow<F>, fin: &Fin) -> u64 {
        assert!(!opts.virtual_offset, "stored rows hold no virtual holder");
        let fin = fin.materialize(pool.group_i, pool.unit);
        let fb = opts.total_frac_bits;
        u64::try_from((Self::worth_from_row(pool, fin.line()) + fin.idle(fb)) >> fb).expect("a stake is within MAX_MONEY")
    }

    fn worth_from_row(pool: &PoolRow<F>, shares: u128) -> u128 {
        if pool.shares == 0 {
            0
        } else {
            mul_div(shares, pool.total, pool.shares, &mut 0)
        }
    }

    /// Puts `zats` into finalizer `f`'s bank from outside the pool, as an idle bank: for a caller
    /// that seeds a pool with a bank a test names. Before any payout only, while no bank is held
    /// as shares.
    pub fn seed_bank(&mut self, f: F, zats: u64) {
        let fb = self.fb();
        let fin = self.fin_now(f);
        assert!(!fin.in_group && fin.bank_shares == 0, "a seeded bank is idle");
        self.update_fin(f, |x| x.set_idle(x.idle(fb) + ((zats as u128) << fb), fb));
    }

    /// Finalizer `f`'s stake (voting power) now: its bonds and bank, rounded down once.
    pub fn stake(&self, f: F) -> u64 {
        self.stake_of(f)
    }

    pub fn value(&self, bond: B) -> u64 {
        u64::try_from(self.worth_ro(self.bond_now(bond).expect("an active bond").shares)).expect("a bond's value is within MAX_MONEY")
    }

    pub fn bank(&self, finalizer: F) -> u64 {
        let fin = self.fin_now(finalizer);
        u64::try_from((self.worth_with(fin.bank_shares, &mut 0) + fin.idle(self.fb())) >> self.fb()).expect("a bank is within MAX_MONEY")
    }

    pub fn stakes(&self) -> Vec<(F, u64)> {
        self.fins.keys().map(|&f| (f, self.stake_of(f))).collect()
    }

    pub fn roster(&self, n: usize) -> Vec<F> {
        if self.opts.banks == BankRep::Shares && !self.opts.roster_index {
            self.rank_index.iter().rev().take(n).map(|&(_, f)| f).collect()
        } else {
            rank(self.stakes(), n)
        }
    }

    pub fn ledger(&self) -> Ledger {
        let banks: Vec<Fin> = self.fins.values().copied().collect();
        let mut ledger = self.ledger_of(self.total, self.burned, self.burned_frac, &banks);
        ledger.held += self.unbondings.total();
        ledger
    }

    pub fn pay_work(&self) -> u64 {
        self.work
    }

    pub fn wide_ops(&self) -> u64 {
        self.wide
    }

    pub fn writes(&self) -> u64 {
        self.writes
    }

    /// Absences by the workload's `u32` ids, read by [`Model::pay`] (keyed callers use
    /// [`Self::set_absent`] with roster indices).
    pub fn set_absence(&mut self, absence: Absence) {
        self.absence = absence;
    }

    pub fn counters(&self) -> String {
        let bits = format!("S≤2^{} T≤2^{}", self.max_bits.0, self.max_bits.1);
        let bits = if self.opts.rescale_bits > 0 { format!("{bits}, rescales {} (E = {})", self.rescales, self.unit) } else { bits };
        let bits = if self.opts.roster_index { format!("{bits}, index rebases {}", self.index_rebases) } else { bits };
        match self.opts.banks {
            BankRep::RosterShares => format!("{bits}, conversions {}, idle banks {}", self.conversions, self.idle.len()),
            _ => bits,
        }
    }
}

impl SharePool {
    /// A pool keyed by the workload's `u32` ids.
    pub fn new(policy: Policy, opts: Options) -> Self {
        Self::with_keys(policy, opts)
    }

    pub fn new_simple(policy: Policy, dust: Dust, share_bits: u32) -> Self {
        let banks = if policy.bank_earns == BankEarns::Always { BankRep::Shares } else { BankRep::Zats };
        Self::new(policy, Options::new(share_bits, dust, banks))
    }
}

impl Model for SharePool {
    fn name(&self) -> String {
        SharePool::name(self)
    }
    fn create(&mut self, bond: BondId, amount: u64, finalizer: FinId) {
        SharePool::create(self, bond, amount, finalizer)
    }
    fn redelegate(&mut self, bond: BondId, to: FinId) {
        SharePool::redelegate(self, bond, to)
    }
    fn unbond(&mut self, bond: BondId) -> u64 {
        SharePool::unbond(self, bond)
    }
    fn withdraw(&mut self, bond: BondId) -> u64 {
        SharePool::withdraw(self, bond)
    }
    fn burn(&mut self, bond: BondId) -> u64 {
        SharePool::burn(self, bond)
    }
    fn convert(&mut self, bond: BondId, finalizer: FinId, amount: u64) {
        SharePool::convert(self, bond, finalizer, amount)
    }
    fn pay(&mut self, pos_total: u64) {
        let absence = self.absence;
        SharePool::pay_with(self, pos_total, move |_, f| absence.absent(f))
    }
    fn set_absence(&mut self, absence: Absence) {
        SharePool::set_absence(self, absence)
    }
    fn value(&self, bond: BondId) -> u64 {
        SharePool::value(self, bond)
    }
    fn unbonding(&self, bond: BondId) -> Option<u64> {
        SharePool::unbonding(self, bond)
    }
    fn bank(&self, finalizer: FinId) -> u64 {
        SharePool::bank(self, finalizer)
    }
    fn stakes(&self) -> Vec<(FinId, u64)> {
        SharePool::stakes(self)
    }
    fn ledger(&self) -> Ledger {
        SharePool::ledger(self)
    }
    fn pay_work(&self) -> u64 {
        SharePool::pay_work(self)
    }
    fn wide_ops(&self) -> u64 {
        SharePool::wide_ops(self)
    }
    fn writes(&self) -> u64 {
        SharePool::writes(self)
    }
    fn counters(&self) -> String {
        SharePool::counters(self)
    }
    fn roster(&self, n: usize) -> Vec<FinId> {
        SharePool::roster(self, n)
    }
}
