//! Seeded, deterministic workloads: a stream of blocks, each a list of staking actions and the
//! PoS total it pays. Every model and the reference run the same stream.

use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha20Rng;

use crate::model::{BondId, FinId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Create { bond: BondId, amount: u64, finalizer: FinId },
    Redelegate { bond: BondId, to: FinId },
    /// The bond starts unbonding: its value is fixed and it stops earning.
    Unbond { bond: BondId },
    /// An unbonding bond's fixed value is paid out.
    Withdraw { bond: BondId },
    /// One bond, active or unbonding, burned by a slash (a slash of a finalizer is expanded into
    /// its bonds).
    Burn { bond: BondId },
    /// `ConvertFinalizerReward`: `amount` zats of `finalizer`'s bank become bond
    /// `bond`, aimed at `finalizer`.
    Convert { bond: BondId, finalizer: FinId, amount: u64 },
    /// A conversion of `per_million` of the bank as the exact rule has it then. Not runnable:
    /// [`resolve_conversions`] turns it into a [`Action::Convert`] of a fixed amount, so every model
    /// sees the same transaction, as every node would.
    ConvertShare { bond: BondId, finalizer: FinId, per_million: u32 },
}

impl Action {
    /// The bond the action names.
    pub fn bond(&self) -> BondId {
        match *self {
            Action::Create { bond, .. }
            | Action::Redelegate { bond, .. }
            | Action::Unbond { bond }
            | Action::Withdraw { bond }
            | Action::Burn { bond }
            | Action::Convert { bond, .. }
            | Action::ConvertShare { bond, .. } => bond,
        }
    }
}

/// Applies one action to a model.
pub fn apply_action<M: crate::model::Model + ?Sized>(model: &mut M, action: &Action) {
    match *action {
        Action::Create { bond, amount, finalizer } => model.create(bond, amount, finalizer),
        Action::Redelegate { bond, to } => model.redelegate(bond, to),
        Action::Unbond { bond } => {
            model.unbond(bond);
        }
        Action::Withdraw { bond } => {
            model.withdraw(bond);
        }
        Action::Burn { bond } => {
            model.burn(bond);
        }
        Action::Convert { bond, finalizer, amount } => model.convert(bond, finalizer, amount),
        Action::ConvertShare { .. } => panic!("resolve conversions with `resolve_conversions` before running blocks"),
    }
}

/// Turns every [`Action::ConvertShare`] into an [`Action::Convert`] of `per_million` of the bank's
/// integer value under the exact rule (ranked and weighted by integer stakes, as the node does)
/// at that point. A conversion of under `min_amount` zats is dropped, with every later action on
/// its bond, so a model a zat below the exact bank can still cover every conversion that remains.
pub fn resolve_conversions(policy: crate::policy::Policy, blocks: &[Block], min_amount: u64) -> Vec<Block> {
    resolve_conversions_with(crate::reference::Reference::new(policy).with_integer_stakes(), blocks, min_amount)
}

/// As [`resolve_conversions`], against a given reference (for a rule other than the node's,
/// such as the roster index's exact-stake weights).
pub fn resolve_conversions_with(mut r: crate::reference::Reference, blocks: &[Block], min_amount: u64) -> Vec<Block> {
    use crate::reference::Ideal;
    let mut unbonding = std::collections::BTreeSet::new();
    let mut dropped = std::collections::BTreeSet::new();
    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        let mut actions = Vec::with_capacity(block.actions.len());
        for a in &block.actions {
            if dropped.contains(&a.bond()) {
                continue;
            }
            let a = match *a {
                Action::ConvertShare { bond, finalizer, per_million } => {
                    let bank = r.bank(finalizer).whole;
                    let amount = (bank as u128 * per_million as u128 / 1_000_000) as u64;
                    if amount < min_amount.max(1) {
                        dropped.insert(bond);
                        continue;
                    }
                    Action::Convert { bond, finalizer, amount }
                }
                other => other,
            };
            match a {
                Action::Create { bond, amount, finalizer } => r.create(bond, amount, finalizer),
                Action::Redelegate { bond, to } => r.redelegate(bond, to),
                Action::Unbond { bond } => {
                    r.remove(bond);
                    unbonding.insert(bond);
                }
                Action::Withdraw { bond } => {
                    unbonding.remove(&bond);
                }
                Action::Burn { bond } => {
                    if !unbonding.remove(&bond) {
                        r.remove(bond);
                    }
                }
                Action::Convert { bond, finalizer, amount } => r.convert(bond, finalizer, amount),
                Action::ConvertShare { .. } => unreachable!("resolved above"),
            }
            actions.push(a);
        }
        r.set_absence(block.absence);
        r.pay(block.pos_total);
        out.push(Block { actions, ..block.clone() });
    }
    out
}

#[derive(Clone, Debug)]
pub struct Block {
    pub actions: Vec<Action>,
    /// Zats this block pays to PoS; zero when the payout is withheld or deferred to a lump.
    pub pos_total: u64,
    /// Zats this block's PoS share burned before reaching any model (a payout gate).
    pub gated: u64,
    /// Which roster finalizers missed this block.
    pub absence: crate::policy::Absence,
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub name: &'static str,
    pub seed: u64,
    pub blocks: u32,
    pub finalizers: u32,
    /// Finalizer popularity is Zipf with this exponent (0 is uniform).
    pub zipf: f64,
    pub initial_bonds: u32,
    /// Bond amounts are `10^e` zats for `e` uniform in this inclusive range.
    pub denom_exp: (u32, u32),
    pub creates_per_block: f64,
    pub unbonds_per_block: f64,
    pub redelegates_per_block: f64,
    /// Every this many blocks, a finalizer (by popularity) is slashed: all its bonds burn.
    pub slash_every: Option<u32>,
    pub pos_total: u64,
    /// Pay the accumulated PoS total only every this many blocks.
    pub lump_every: Option<u32>,
    /// Each block's payout is withheld (burned) with this probability.
    pub gate_burn: f64,
    /// Creates and unbonds only in the first `window` blocks of each `period`.
    pub staking_days: Option<(u32, u32)>,
    /// One 1-zat bond alone for this many blocks, then `initial_bonds` and normal activity: the
    /// first-depositor case, where the price per share has run far ahead before others join.
    pub lone_first: Option<u32>,
    /// The first this-many bonds created redelegate to a new finalizer in every block.
    pub hoppers: u32,
    /// One bond of this many zats that redelegates to a brand-new finalizer every block: each
    /// one it lands on joins the roster for a block, gets commission, and leaves an idle bank.
    pub cycler: Option<u64>,
    /// How the PoS total varies from block to block (independent of any bond).
    pub pos_pattern: PosPattern,
    /// Each roster finalizer misses each block with this probability, per million.
    pub absent_per_million: u32,
}

/// Per-block variation of the PoS total. Drawn from its own random stream, so presets with a
/// constant total generate exactly the blocks they did before patterns existed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PosPattern {
    Constant,
    /// Uniform in [0, 2) times the base: fee noise.
    Noise,
    /// 1% of blocks pay 100 times the base (fee spikes), the rest the base.
    Spikes,
    /// The base halves at each quarter of the run.
    Halvings,
    /// 90% of blocks pay nothing, the rest ten times the base (gated payouts that bunch up).
    Sparse,
}

/// About one block's PoS share at 25 s spacing after the second halving: 3.125 ZEC per 75 s,
/// halved, scaled to 25 s, less 20% dev fund, halved again. Illustrative only; a scenario that
/// needs the featurenet's figure should read it from `zebra_chain`'s `pos_subsidy`.
pub const ILLUSTRATIVE_POS_TOTAL: u64 = 20_833_333;

impl Spec {
    pub fn base(name: &'static str) -> Spec {
        Spec {
            name,
            seed: 1,
            blocks: 2_000,
            finalizers: 40,
            zipf: 1.0,
            initial_bonds: 300,
            denom_exp: (6, 11),
            creates_per_block: 0.3,
            unbonds_per_block: 0.2,
            redelegates_per_block: 0.1,
            slash_every: None,
            pos_total: ILLUSTRATIVE_POS_TOTAL,
            lump_every: None,
            gate_burn: 0.0,
            staking_days: None,
            lone_first: None,
            hoppers: 0,
            cycler: None,
            pos_pattern: PosPattern::Constant,
            absent_per_million: 0,
        }
    }

    /// The preset scenarios, scaled by `scale` in length.
    pub fn presets(scale: f64) -> Vec<Spec> {
        let len = |n: u32| ((n as f64 * scale).round() as u32).max(10);
        vec![
            Spec { blocks: len(2_000), ..Spec::base("realistic") },
            Spec { blocks: len(2_000), denom_exp: (0, 3), initial_bonds: 400, ..Spec::base("dust-flood") },
            Spec { blocks: len(2_000), denom_exp: (0, 13), ..Spec::base("whale-and-dust") },
            Spec { blocks: len(2_000), lone_first: Some(len(200)), ..Spec::base("lone-dust-first") },
            Spec { blocks: len(2_000), creates_per_block: 3.0, unbonds_per_block: 3.0, ..Spec::base("churn") },
            Spec { blocks: len(2_000), redelegates_per_block: 20.0, ..Spec::base("redelegate-storm") },
            Spec { blocks: len(2_000), hoppers: 30, ..Spec::base("hoppers") },
            Spec { blocks: len(2_000), cycler: Some(10_000_000_000_000), ..Spec::base("roster-cycler") },
            Spec { blocks: len(2_000), pos_pattern: PosPattern::Noise, ..Spec::base("pos-noise") },
            Spec { blocks: len(2_000), pos_pattern: PosPattern::Spikes, ..Spec::base("pos-spikes") },
            Spec { blocks: len(2_000), pos_pattern: PosPattern::Halvings, ..Spec::base("pos-halvings") },
            Spec { blocks: len(2_000), pos_pattern: PosPattern::Sparse, ..Spec::base("pos-sparse") },
            Spec { blocks: len(2_000), pos_pattern: PosPattern::Spikes, denom_exp: (0, 13), ..Spec::base("pos-spikes-whale-dust") },
            Spec { blocks: len(2_000), absent_per_million: 200_000, ..Spec::base("absences") },
            Spec { blocks: len(2_000), absent_per_million: 200_000, finalizers: 300, zipf: 0.0, ..Spec::base("absences-flat") },
            Spec { blocks: len(2_000), finalizers: 300, zipf: 0.0, ..Spec::base("finalizer-per-bond") },
            Spec { blocks: len(2_000), slash_every: Some(len(400)), ..Spec::base("slashes") },
            Spec { blocks: len(2_000), lump_every: Some(len(100)), ..Spec::base("lump-payouts") },
            Spec { blocks: len(2_000), gate_burn: 0.3, ..Spec::base("gated-payouts") },
            Spec { blocks: len(2_000), staking_days: Some((len(300), len(100))), ..Spec::base("staking-days") },
            Spec {
                blocks: len(2_000),
                initial_bonds: 3,
                creates_per_block: 0.0,
                unbonds_per_block: 0.01,
                ..Spec::base("drain-to-empty")
            },
        ]
    }

    /// Long runs, `blocks` each, with slow activity so the bond count stays modest.
    pub fn long_presets(blocks: u32) -> Vec<Spec> {
        let slow = Spec { blocks, creates_per_block: 0.002, unbonds_per_block: 0.002, redelegates_per_block: 0.01, ..Spec::base("") };
        vec![
            // Total stake around 10^15 zats: a per-block rate near 2e-8, as on a busy mainnet.
            Spec { name: "long-mainnet-stake", denom_exp: (10, 13), ..slow.clone() },
            // Total stake around 10^13 zats: a rate near 3e-6, so the price grows by orders of magnitude.
            Spec { name: "long-small-stake", ..slow.clone() },
            Spec { name: "long-lone-start", lone_first: Some(2_000), denom_exp: (10, 13), ..slow },
        ]
    }

    pub fn generate(&self) -> Vec<Block> {
        let mut rng = ChaCha20Rng::seed_from_u64(self.seed);
        let weights: Vec<f64> = (0..self.finalizers).map(|i| 1.0 / ((i + 1) as f64).powf(self.zipf)).collect();
        let wsum: f64 = weights.iter().sum();
        let pick_finalizer = |rng: &mut ChaCha20Rng| {
            let mut x = rng.random::<f64>() * wsum;
            for (i, w) in weights.iter().enumerate() {
                x -= w;
                if x <= 0.0 {
                    return i as FinId;
                }
            }
            self.finalizers - 1
        };
        let count = |rng: &mut ChaCha20Rng, rate: f64| rate.floor() as u32 + u32::from(rng.random::<f64>() < rate.fract());

        let mut active: Vec<(BondId, FinId)> = Vec::new();
        let mut next_bond: BondId = 0;
        let mut pending_lump = 0u64;
        let mut pos_rng = ChaCha20Rng::seed_from_u64(self.seed ^ 0x9e37_79b9_7f4a_7c15);
        let mut blocks = Vec::with_capacity(self.blocks as usize);
        for h in 0..self.blocks {
            let mut actions = Vec::new();
            let staking_day = self.staking_days.map_or(true, |(period, window)| h % period < window);
            let lone = self.lone_first.is_some_and(|n| h < n);
            let creates = match self.lone_first {
                Some(_) if h == 0 => 1,
                Some(n) if h == n => self.initial_bonds,
                _ if h == 0 => self.initial_bonds,
                _ if lone || !staking_day => 0,
                _ => count(&mut rng, self.creates_per_block),
            };
            for _ in 0..creates {
                let amount = if lone { 1 } else { 10u64.pow(rng.random_range(self.denom_exp.0..=self.denom_exp.1)) };
                let finalizer = pick_finalizer(&mut rng);
                actions.push(Action::Create { bond: next_bond, amount, finalizer });
                active.push((next_bond, finalizer));
                next_bond += 1;
            }
            if h > 0 && !lone {
                for _ in 0..count(&mut rng, self.redelegates_per_block) {
                    if active.is_empty() {
                        break;
                    }
                    let i = rng.random_range(0..active.len());
                    let to = pick_finalizer(&mut rng);
                    active[i].1 = to;
                    actions.push(Action::Redelegate { bond: active[i].0, to });
                }
                for i in 0..active.len() {
                    if active[i].0 < self.hoppers {
                        let to = pick_finalizer(&mut rng);
                        active[i].1 = to;
                        actions.push(Action::Redelegate { bond: active[i].0, to });
                    }
                }
                if let Some(amount) = self.cycler {
                    // The cycler is bond id u32::MAX; finalizer ids above `finalizers` are fresh.
                    let to = self.finalizers + h;
                    if h == 1 {
                        actions.push(Action::Create { bond: u32::MAX, amount, finalizer: to });
                    } else {
                        actions.push(Action::Redelegate { bond: u32::MAX, to });
                    }
                }
                let unbonds = if staking_day { count(&mut rng, self.unbonds_per_block) } else { 0 };
                for _ in 0..unbonds {
                    if active.is_empty() {
                        break;
                    }
                    let i = rng.random_range(0..active.len());
                    actions.push(Action::Unbond { bond: active.swap_remove(i).0 });
                }
                if self.slash_every.is_some_and(|n| h % n == 0) {
                    let victim = pick_finalizer(&mut rng);
                    active.retain(|&(bond, f)| {
                        if f == victim {
                            actions.push(Action::Burn { bond });
                        }
                        f != victim
                    });
                }
            }
            let base = match self.pos_pattern {
                PosPattern::Constant => self.pos_total,
                PosPattern::Noise => (self.pos_total as f64 * pos_rng.random_range(0.0..2.0)) as u64,
                PosPattern::Spikes => {
                    if pos_rng.random::<f64>() < 0.01 {
                        self.pos_total * 100
                    } else {
                        self.pos_total
                    }
                }
                PosPattern::Halvings => self.pos_total >> (4 * h / self.blocks.max(1)),
                PosPattern::Sparse => {
                    if pos_rng.random::<f64>() < 0.1 {
                        self.pos_total * 10
                    } else {
                        0
                    }
                }
            };
            let (pos_total, gated) = if rng.random::<f64>() < self.gate_burn {
                (0, base)
            } else if let Some(n) = self.lump_every {
                pending_lump += base;
                if (h + 1) % n == 0 {
                    (std::mem::take(&mut pending_lump), 0)
                } else {
                    (0, 0)
                }
            } else {
                (base, 0)
            };
            let absence = crate::policy::Absence { seed: self.seed, height: h, per_million: self.absent_per_million };
            blocks.push(Block { actions, pos_total, gated, absence });
        }
        blocks
    }
}
