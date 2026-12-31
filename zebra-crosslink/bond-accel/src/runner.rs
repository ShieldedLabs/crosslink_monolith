//! Runs models over a workload beside the reference and measures them.
//!
//! The reference runs once per workload and policy, recording the exact value of every bond as
//! it leaves (unbond or burn), every bond and bank at the end, and the roster at checkpoints.
//! Each model then replays the same blocks and is compared against that record.

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Instant;

use crate::model::{BondId, FinId, Model};
use crate::policy::Policy;
use crate::reference::{Exact, Ideal, Reference};
use crate::workload::{Action, Block};

pub struct Trace {
    /// Exact value of each bond as it left, in action order.
    removals: Vec<Exact>,
    end_values: BTreeMap<BondId, Exact>,
    end_banks: BTreeMap<FinId, Exact>,
    /// Roster and exact stakes after every `check_every`-th block.
    rosters: Vec<(Vec<FinId>, BTreeMap<FinId, f64>)>,
    check_every: u32,
}

pub fn trace(policy: Policy, blocks: &[Block], check_every: u32) -> Trace {
    trace_with(&mut Reference::new(policy), blocks, check_every)
}

/// As [`trace`], with any ideal: the brute-force [`Reference`] or the faster
/// [`crate::fast_reference::FastReference`].
pub fn trace_with(r: &mut dyn Ideal, blocks: &[Block], check_every: u32) -> Trace {
    let mut removals = Vec::new();
    let mut rosters = Vec::new();
    let mut unbonding = std::collections::BTreeSet::new();
    for (h, block) in blocks.iter().enumerate() {
        for a in &block.actions {
            match *a {
                Action::Create { bond, amount, finalizer } => r.create(bond, amount, finalizer),
                Action::Redelegate { bond, to } => r.redelegate(bond, to),
                Action::Unbond { bond } => {
                    removals.push(r.remove(bond));
                    unbonding.insert(bond);
                }
                // An unbonding bond's value was fixed (and recorded) when it unbonded.
                Action::Burn { bond } => {
                    if !unbonding.remove(&bond) {
                        removals.push(r.remove(bond));
                    }
                }
                Action::Withdraw { bond } => {
                    unbonding.remove(&bond);
                }
                Action::Convert { bond, finalizer, amount } => r.convert(bond, finalizer, amount),
                Action::ConvertShare { .. } => panic!("resolve conversions with `workload::resolve_conversions` first"),
            }
        }
        r.set_absence(block.absence);
        r.pay(block.pos_total);
        if (h as u32 + 1) % check_every == 0 {
            rosters.push((r.roster(), r.stakes()));
        }
    }
    let end_values = r.bond_ids().into_iter().map(|b| (b, r.value(b))).collect();
    let end_banks = r.finalizer_ids().into_iter().map(|f| (f, r.bank(f))).collect();
    Trace { removals, end_values, end_banks, rosters, check_every }
}

#[derive(Clone, Debug, Default)]
pub struct ErrStats {
    pub n: u64,
    /// Largest overpayment against the reference, zats (0 if none).
    pub max_over: f64,
    /// Largest underpayment, zats, as a positive number (0 if none).
    pub max_under: f64,
    pub sum_abs: f64,
    /// Sum of signed error: what the model paid in total beyond the reference.
    pub sum: f64,
}

impl ErrStats {
    fn add(&mut self, e: f64) {
        self.n += 1;
        self.max_over = self.max_over.max(e);
        self.max_under = self.max_under.max(-e);
        self.sum_abs += e.abs();
        self.sum += e;
    }

    pub fn mean_abs(&self) -> f64 {
        if self.n == 0 {
            0.0
        } else {
            self.sum_abs / self.n as f64
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub model: String,
    pub bonds: ErrStats,
    pub banks: ErrStats,
    /// Bonds the reference paid at least one zat of reward and the model paid none.
    pub starved: u64,
    /// Checkpoints where `held + burned + paid_out != principal_in + issued`.
    pub conservation_breaks: u64,
    /// Checkpoints where the values the model reports sum to more than it holds.
    pub overdrawn: u64,
    /// Checkpoints where the model's roster differs from the reference's at all.
    pub roster_mismatches: u64,
    /// Checkpoints where the model seats a finalizer the reference ranks more than one zat
    /// below one it left out: a difference that is not a near-tie.
    pub roster_material: u64,
    pub checkpoints: u64,
    pub burned: u128,
    pub pay_work_per_block: f64,
    pub wide_ops: u64,
    pub millis: f64,
    pub failure: Option<String>,
    /// The model panicked (its message is in `failure`), as opposed to reporting a failure.
    pub panicked: bool,
    pub counters: String,
}

pub fn run(model: &mut dyn Model, blocks: &[Block], trace: &Trace, roster_n: usize) -> Report {
    let mut report = Report { model: model.name(), ..Report::default() };
    let outcome = catch_unwind(AssertUnwindSafe(|| run_inner(model, blocks, trace, roster_n, &mut report)));
    if let Err(panic) = outcome {
        let msg = panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()));
        report.failure = Some(msg.unwrap_or_else(|| "panicked".into()));
        report.panicked = true;
    }
    report
}

fn run_inner(model: &mut dyn Model, blocks: &[Block], trace: &Trace, roster_n: usize, report: &mut Report) {
    let mut principal: BTreeMap<BondId, u64> = BTreeMap::new();
    // Unbonding bonds' fixed values, as the model reported them at unbond.
    let mut unbonding: BTreeMap<BondId, u64> = BTreeMap::new();
    // Bonds whose conversion the model's bank could not cover, and which of those the trace has
    // since unbonded; the run continues without them.
    let mut skipped: std::collections::BTreeSet<BondId> = std::collections::BTreeSet::new();
    let mut skipped_unbonding: std::collections::BTreeSet<BondId> = std::collections::BTreeSet::new();
    let (mut principal_in, mut issued, mut paid_out) = (0u128, 0u128, 0u128);
    let mut removal = 0usize;
    let mut elapsed = 0.0f64;
    let starved = |principal: u64, model: u64, exact: &Exact| exact.whole >= principal + 1 && model == principal;

    for (h, block) in blocks.iter().enumerate() {
        let t = Instant::now();
        // (bond, value, kind): kind 0 unbond, 1 burn of an active bond, 2 a removal the trace
        // recorded for a bond this model skipped (keeps the trace's removals aligned).
        let mut removed: Vec<(BondId, u64, u8)> = Vec::new();
        for a in &block.actions {
            if skipped.contains(&a.bond()) {
                // The model could not cover this bond's conversion; skip what follows on it.
                match *a {
                    Action::Unbond { bond } => {
                        removed.push((bond, 0, 2));
                        skipped_unbonding.insert(bond);
                    }
                    Action::Burn { bond } if !skipped_unbonding.remove(&bond) => removed.push((bond, 0, 2)),
                    _ => {}
                }
                continue;
            }
            match *a {
                Action::Create { bond, amount, finalizer } => {
                    model.create(bond, amount, finalizer);
                    principal.insert(bond, amount);
                    principal_in += amount as u128;
                }
                Action::Redelegate { bond, to } => model.redelegate(bond, to),
                Action::Unbond { bond } => {
                    // Held until withdrawn; recorded now so a burn or withdrawal later in the same
                    // block takes the fixed-value path, as the trace does.
                    let value = model.unbond(bond);
                    unbonding.insert(bond, value);
                    removed.push((bond, value, 0));
                }
                Action::Burn { bond } => match unbonding.remove(&bond) {
                    Some(fixed) => {
                        let burned = model.burn(bond);
                        if burned != fixed {
                            report.failure.get_or_insert(format!("bond {bond} burned {burned} while unbonding at {fixed}"));
                        }
                    }
                    None => removed.push((bond, model.burn(bond), 1)),
                },
                Action::Withdraw { bond } => {
                    let paid = model.withdraw(bond);
                    let fixed = unbonding.remove(&bond).expect("the workload withdraws only unbonding bonds");
                    if paid != fixed {
                        report.failure.get_or_insert(format!("bond {bond} withdrew {paid} after unbonding at {fixed}"));
                    }
                    paid_out += paid as u128;
                }
                Action::Convert { bond, finalizer, amount } => {
                    // The node's check: a conversion the bank cannot cover makes the block invalid
                    // to this node, which then stalls (#436's symptom). A model the reference's
                    // integer bank covers must cover it too.
                    let bank = model.bank(finalizer);
                    if bank < amount {
                        report.failure.get_or_insert(format!("finalizer {finalizer}'s bank {bank} cannot cover a conversion of {amount}"));
                        skipped.insert(bond);
                        continue;
                    }
                    model.convert(bond, finalizer, amount);
                    principal.insert(bond, amount);
                }
                Action::ConvertShare { .. } => panic!("resolve conversions with `workload::resolve_conversions` first"),
            }
        }
        model.set_absence(block.absence);
        model.pay(block.pos_total);
        elapsed += t.elapsed().as_secs_f64();
        issued += block.pos_total as u128;

        for (bond, value, kind) in removed {
            let exact = &trace.removals[removal];
            removal += 1;
            if kind == 2 {
                continue;
            }
            report.bonds.add(exact.error_of(value));
            let p = principal.remove(&bond).expect("removed bonds were created");
            report.starved += u64::from(starved(p, value, exact));
        }

        if (h as u32 + 1) % trace.check_every == 0 {
            let k = (h as u32 + 1) / trace.check_every - 1;
            report.checkpoints += 1;
            let ledger = model.ledger();
            if ledger.held + ledger.burned + paid_out != principal_in + issued {
                report.conservation_breaks += 1;
            }
            let mut finalizers: std::collections::BTreeSet<FinId> = model.stakes().into_iter().map(|(f, _)| f).collect();
            finalizers.extend(trace.end_banks.keys().copied());
            let values: u128 = principal.keys().map(|&b| model.value(b) as u128).sum::<u128>()
                + finalizers.into_iter().map(|f| model.bank(f) as u128).sum::<u128>()
                + unbonding.values().map(|&v| v as u128).sum::<u128>();
            if values > ledger.held {
                report.overdrawn += 1;
            }
            let (ref_roster, ref_stakes) = &trace.rosters[k as usize];
            let roster = model.roster(roster_n);
            if &roster != ref_roster {
                report.roster_mismatches += 1;
                let floor = ref_roster.iter().map(|f| ref_stakes[f]).fold(f64::INFINITY, f64::min);
                if roster.iter().any(|f| !ref_roster.contains(f) && ref_stakes.get(f).copied().unwrap_or(0.0) < floor - 1.0) {
                    report.roster_material += 1;
                }
            }
        }
    }

    let debug = std::env::var_os("BOND_ACCEL_DEBUG").is_some();
    for (&bond, exact) in &trace.end_values {
        if skipped.contains(&bond) {
            continue;
        }
        let value = model.value(bond);
        if debug && exact.error_of(value).abs() > 50.0 {
            eprintln!("{}: bond {bond} principal {} exact {} model {value}", report.model, principal[&bond], exact.whole);
        }
        report.bonds.add(exact.error_of(value));
        report.starved += u64::from(starved(principal[&bond], value, exact));
    }
    for (&f, exact) in &trace.end_banks {
        if debug && exact.error_of(model.bank(f)).abs() > 50.0 {
            eprintln!("{}: bank {f} exact {} model {}", report.model, exact.whole, model.bank(f));
        }
        report.banks.add(exact.error_of(model.bank(f)));
    }
    report.burned = model.ledger().burned;
    report.pay_work_per_block = model.pay_work() as f64 / blocks.len() as f64;
    report.wide_ops = model.wide_ops();
    report.failure = report.failure.take().or(model.failure());
    report.counters = model.counters();
    report.millis = elapsed * 1e3;
}

/// The largest difference between two traces of the same blocks, in zats, over every removal,
/// every final bond and bank, and the number of checkpoints whose rosters differ.
pub fn compare(a: &Trace, b: &Trace) -> (f64, u64) {
    let diff = |x: &Exact, y: &Exact| ((x.whole as i128 - y.whole as i128) as f64 + (x.frac - y.frac)).abs();
    let mut worst = 0.0f64;
    assert_eq!(a.removals.len(), b.removals.len(), "the traces cover the same blocks");
    for (x, y) in a.removals.iter().zip(&b.removals) {
        worst = worst.max(diff(x, y));
    }
    for (k, x) in &a.end_values {
        worst = worst.max(diff(x, &b.end_values[k]));
    }
    for (k, x) in &a.end_banks {
        let zero = Exact { whole: 0, frac: 0.0 };
        worst = worst.max(diff(x, b.end_banks.get(k).unwrap_or(&zero)));
    }
    let rosters = a.rosters.iter().zip(&b.rosters).filter(|(x, y)| x.0 != y.0).count() as u64;
    (worst, rosters)
}

/// As [`compare`], relative: the largest `|a - b| / max(b, 1 zat)` over every removal and every
/// final bond, and the bond value it occurred at.
pub fn compare_relative(a: &Trace, b: &Trace) -> (f64, f64) {
    let value = |x: &Exact| x.whole as f64 + x.frac;
    let mut worst = (0.0f64, 0.0f64);
    let mut consider = |x: &Exact, y: &Exact| {
        let r = (value(x) - value(y)).abs() / value(y).max(1.0);
        if r > worst.0 {
            worst = (r, value(y));
        }
    };
    for (x, y) in a.removals.iter().zip(&b.removals) {
        consider(x, y);
    }
    for (k, x) in &a.end_values {
        consider(x, &b.end_values[k]);
    }
    worst
}
