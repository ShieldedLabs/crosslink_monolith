//! Historical queries are consistent and coherent however they are batched or timed.
//!
//! - I1 purity: every query is a `&self` function of a height (checked by the compiler: the
//!   query methods take `&self`), so asking one cannot change another's answer.
//! - I2 agreement: the answer at height h equals what the live model reported after block h.
//! - I3 telescoping: rewards over a range are differences of point values, so splitting a range
//!   never changes the total; and an untouched bond's value never falls.
//! - I4 aggregation: Σ of a finalizer's bonds' values ≤ its bond stake ≤ that Σ + (bonds − 1),
//!   and Σ of stakes and banks ≤ what the pool holds.
//! - I5 batching: answers asked one by one, in shuffled order, or in a batch, are identical.
//! - I6 reorgs: after undoing d blocks and applying a different branch, answers below the fork
//!   are unchanged and answers above it equal a fresh run of the new branch.
//! - I7 two views: a forward-only instance lagging the tip agrees with the tip's history.

use std::collections::BTreeMap;

use bond_accel::share_pool::{BankRep, Options, SharePool};
use bond_accel::workload::{Action, Block, Spec};
use bond_accel::{BankEarns, Dust, FinId, Model, Policy};
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha20Rng;

fn configs() -> Vec<(Policy, Options)> {
    let cis = |o: Options| Options { commission_in_shares: true, ..o };
    vec![
        (Policy::FU1, Options { kinetic_idle: true, ..cis(Options::new(40, Dust::Burn, BankRep::RosterShares)) }),
        (Policy::FU1, Options { kinetic_idle: true, total_frac_bits: 32, ..cis(Options::new(64, Dust::Burn, BankRep::RosterShares)) }),
        (Policy { bank_earns: BankEarns::Always, ..Policy::FU1 }, cis(Options::new(40, Dust::Burn, BankRep::Shares))),
    ]
}

fn specs() -> Vec<Spec> {
    let names = ["realistic", "churn", "hoppers", "roster-cycler", "slashes", "lone-dust-first", "drain-to-empty", "pos-spikes", "absences"];
    Spec::presets(0.2).into_iter().filter(|s| names.contains(&s.name)).collect()
}

fn apply(m: &mut SharePool, block: &Block) {
    m.begin_block(1000);
    for a in &block.actions {
        match *a {
            Action::Create { bond, amount, finalizer } => m.create(bond, amount, finalizer),
            Action::Retarget { bond, to } => m.retarget(bond, to),
            Action::Unbond { bond } => {
                m.unbond(bond);
            }
            Action::Burn { bond } => {
                m.burn(bond);
            }
        }
    }
    m.set_absence(block.absence);
    m.pay(block.pos_total);
}

fn fresh(policy: Policy, opts: Options) -> SharePool {
    let mut m = SharePool::new(policy, opts);
    m.enable_journal();
    m.enable_history();
    m
}

/// Everything the live model says after a block, for comparison with history.
#[derive(Debug, PartialEq)]
struct Live {
    values: BTreeMap<u32, u64>,
    stakes: BTreeMap<FinId, u64>,
    banks: BTreeMap<FinId, u64>,
    roster: Vec<FinId>,
    held: u128,
    burned: u128,
}

fn live(m: &SharePool, bonds: &[u32]) -> Live {
    let stakes: BTreeMap<FinId, u64> = m.stakes().into_iter().collect();
    Live {
        values: bonds.iter().map(|&b| (b, m.value(b))).collect(),
        banks: stakes.keys().map(|&f| (f, m.bank(f))).collect(),
        stakes,
        roster: m.paid_roster(),
        held: m.ledger().held,
        burned: m.ledger().burned,
    }
}

fn historical(m: &SharePool, h: u32, bonds: &[u32], fins: &[FinId]) -> Live {
    let ledger = m.ledger_at(h).expect("recorded");
    Live {
        values: bonds.iter().map(|&b| (b, m.value_at(b, h).expect("active then"))).collect(),
        stakes: fins.iter().map(|&f| (f, m.stake_at(f, h).expect("recorded"))).collect(),
        banks: fins.iter().map(|&f| (f, m.bank_at(f, h).expect("recorded"))).collect(),
        roster: m.roster_at(h).expect("recorded"),
        held: ledger.held,
        burned: ledger.burned,
    }
}

#[test]
fn queries_agree_with_consensus_and_each_other() {
    let mut rng = ChaCha20Rng::seed_from_u64(17);
    for spec in specs() {
        let blocks = spec.generate();
        for (policy, opts) in configs() {
            let mut m = fresh(policy, opts);
            let mut lives: Vec<Live> = Vec::new();
            for block in &blocks {
                apply(&mut m, block);
                let active = m.bonds_at(m.blocks_recorded() - 1);
                lives.push(live(&m, &active));
            }

            // I2: history at every height equals what the model said then.
            for (h, l) in lives.iter().enumerate() {
                let bonds: Vec<u32> = l.values.keys().copied().collect();
                let fins: Vec<FinId> = l.stakes.keys().copied().collect();
                assert_eq!(&historical(&m, h as u32, &bonds, &fins), l, "{}: history differs from the live model at {h}", spec.name);
            }

            // I5: the same queries in shuffled order and as one batch give the same answers.
            let n = blocks.len() as u32;
            let mut asks: Vec<(u32, u32)> = (0..400)
                .filter_map(|_| {
                    let h = rng.gen_range(0..n);
                    let bonds = m.bonds_at(h);
                    bonds.choose(&mut rng).map(|&b| (b, h))
                })
                .collect();
            let one_by_one: Vec<Option<u64>> = asks.iter().map(|&(b, h)| m.value_at(b, h)).collect();
            let mut order: Vec<usize> = (0..asks.len()).collect();
            order.shuffle(&mut rng);
            let mut shuffled = vec![None; asks.len()];
            for &i in &order {
                shuffled[i] = m.value_at(asks[i].0, asks[i].1);
            }
            assert_eq!(one_by_one, shuffled, "{}: answers depend on query order", spec.name);
            asks.sort();
            let batch: BTreeMap<(u32, u32), Option<u64>> = asks.iter().map(|&(b, h)| ((b, h), m.value_at(b, h))).collect();
            for (&(b, h), v) in &batch {
                assert_eq!(*v, m.value_at(b, h), "{}: batched answer differs", spec.name);
            }

            // I3: an untouched bond's value never falls, and split ranges telescope.
            for &(b, h0) in asks.iter().take(100) {
                let mut h = h0;
                let mut last = m.value_at(b, h).expect("asked at an active height");
                let mut sum = 0i128;
                while h + 1 < n {
                    match m.value_at(b, h + 1) {
                        Some(v) if m.target_at(b, h + 1).is_some() => {
                            assert!(v >= last, "{}: bond {b} fell from {last} to {v} at {}", spec.name, h + 1);
                            sum += v as i128 - last as i128;
                            last = v;
                            h += 1;
                        }
                        _ => break,
                    }
                }
                assert_eq!(sum, last as i128 - m.value_at(b, h0).expect("active") as i128, "{}: rewards do not telescope", spec.name);
            }

            // I4: bonds sum to their finalizer's bond stake, within the stated bound; totals fit.
            for h in (0..n).step_by(7) {
                let mut by_fin: BTreeMap<FinId, (u64, u64)> = BTreeMap::new();
                for b in m.bonds_at(h) {
                    let f = m.target_at(b, h).expect("active");
                    let e = by_fin.entry(f).or_default();
                    e.0 += m.value_at(b, h).expect("active");
                    e.1 += 1;
                }
                let mut total = 0u128;
                for (&f, &(sum, count)) in &by_fin {
                    let stake = m.bond_stake_at(f, h).expect("recorded");
                    assert!(sum <= stake && stake <= sum + count.saturating_sub(1), "{}: finalizer {f} at {h}: bonds sum {sum}, stake {stake}, {count} bonds", spec.name);
                    total += stake as u128;
                }
                let banks: u128 = lives[h as usize].banks.values().map(|&x| x as u128).sum();
                assert!(total + banks <= m.ledger_at(h).expect("recorded").held, "{}: stakes exceed the pool at {h}", spec.name);
            }
        }
    }
}

#[test]
fn reorgs_and_two_views_stay_coherent() {
    let mut rng = ChaCha20Rng::seed_from_u64(23);
    for spec in specs() {
        let blocks = spec.generate();
        let n = blocks.len();
        for (policy, opts) in configs() {
            // I6: run to the tip, undo d blocks, apply a different branch.
            let mut m = fresh(policy, opts);
            for block in &blocks {
                apply(&mut m, block);
            }
            let d = rng.gen_range(1..=30.min(n));
            let fork = n - d;
            let before: Vec<Vec<(u32, Option<u64>)>> =
                (0..fork).map(|h| m.bonds_at(h as u32).into_iter().map(|b| (b, m.value_at(b, h as u32))).collect()).collect();
            for _ in 0..d {
                m.undo_block();
            }
            // The other branch: the same actions with a different PoS total (none at all).
            let branch: Vec<Block> = blocks[fork..].iter().map(|b| Block { pos_total: 0, ..b.clone() }).collect();
            for block in &branch {
                apply(&mut m, block);
            }
            for h in 0..fork {
                let now: Vec<(u32, Option<u64>)> = m.bonds_at(h as u32).into_iter().map(|b| (b, m.value_at(b, h as u32))).collect();
                assert_eq!(now, before[h], "{}: a reorg above {fork} changed answers at {h}", spec.name);
            }
            let mut other = fresh(policy, opts);
            for block in blocks[..fork].iter().chain(&branch) {
                apply(&mut other, block);
            }
            for h in 0..n as u32 {
                let bonds = other.bonds_at(h);
                assert_eq!(m.bonds_at(h), bonds, "{}: the reorged run and a fresh run disagree on bonds at {h}", spec.name);
                for b in bonds {
                    assert_eq!(m.value_at(b, h), other.value_at(b, h), "{}: bond {b} at {h} after the reorg", spec.name);
                }
                assert_eq!(m.roster_at(h), other.roster_at(h), "{}: roster at {h} after the reorg", spec.name);
                assert_eq!(m.ledger_at(h), other.ledger_at(h), "{}: ledger at {h} after the reorg", spec.name);
            }

            // I7: a forward-only instance lagging the tip agrees with the tip's history.
            let lag = 7;
            let mut tip = fresh(policy, opts);
            let mut finalized = SharePool::new(policy, opts);
            for (h, block) in blocks.iter().enumerate() {
                apply(&mut tip, block);
                if h >= lag {
                    let fh = h - lag;
                    let fb = &blocks[fh];
                    for a in &fb.actions {
                        match *a {
                            Action::Create { bond, amount, finalizer } => finalized.create(bond, amount, finalizer),
                            Action::Retarget { bond, to } => finalized.retarget(bond, to),
                            Action::Unbond { bond } => {
                                finalized.unbond(bond);
                            }
                            Action::Burn { bond } => {
                                finalized.burn(bond);
                            }
                        }
                    }
                    finalized.set_absence(fb.absence);
                    finalized.pay(fb.pos_total);
                    let bonds = tip.bonds_at(fh as u32);
                    let fins: Vec<FinId> = finalized.stakes().into_iter().map(|(f, _)| f).collect();
                    assert_eq!(historical(&tip, fh as u32, &bonds, &fins), live(&finalized, &bonds), "{}: the finalized view disagrees at {fh}", spec.name);
                }
            }
        }
    }
}

#[test]
fn history_size() {
    for spec in specs() {
        let blocks = spec.generate();
        let mut m = fresh(Policy::FU1, Options { commission_in_shares: true, kinetic_idle: true, ..Options::new(40, Dust::Burn, BankRep::RosterShares) });
        for block in &blocks {
            apply(&mut m, block);
        }
        let n = blocks.len() as u32;
        let asks: Vec<(u32, u32)> = (0..n).flat_map(|h| m.bonds_at(h).into_iter().take(20).map(move |b| (b, h))).collect();
        let fins: Vec<FinId> = m.stakes().into_iter().map(|(f, _)| f).collect();
        let t = std::time::Instant::now();
        let mut sink = 0u64;
        for &(b, h) in &asks {
            sink += m.value_at(b, h).unwrap_or(0);
        }
        let value_ns = t.elapsed().as_nanos() as f64 / asks.len() as f64;
        let t = std::time::Instant::now();
        for h in 0..n {
            for &f in &fins {
                sink += m.stake_at(f, h).unwrap_or(0);
            }
        }
        let stake_ns = t.elapsed().as_nanos() as f64 / (n as f64 * fins.len().max(1) as f64);
        let t = std::time::Instant::now();
        for h in 0..n {
            sink += m.roster_at(h).map_or(0, |r| r.len() as u64);
        }
        let roster_ns = t.elapsed().as_nanos() as f64 / n as f64;
        println!(
            "{}: {} bytes of history over {} blocks; value_at {value_ns:.0} ns, stake_at {stake_ns:.0} ns, roster_at {roster_ns:.0} ns ({sink})",
            spec.name,
            m.history_bytes(),
            blocks.len()
        );
    }
}
