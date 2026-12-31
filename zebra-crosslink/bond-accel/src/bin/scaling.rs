//! How each model's cost grows with bonds and finalizers. No reference: this times the models.
//!
//! For each (bonds B, finalizers F), B bonds of 10^6..10^11 zats are spread uniformly over F
//! finalizers; 20 warm-up blocks let banks form; then 200 timed blocks each pay the PoS total
//! and apply 5 creates, 5 unbonds and 10 redelegates.
//!
//! `cargo run -p bond-accel --profile release-iter --bin scaling -- [--max-bonds N]`
//!
//! `--roster-index` instead compares the pencilled share pool with its roster-index variant at
//! N = 12 and N = 100: quiet blocks (payout only) and busy ones (20 actions and the payout).

use std::time::Instant;

use bond_accel::eager::Eager;
use bond_accel::hybrid::Hybrid;
use bond_accel::index::Index;
use bond_accel::share_pool::{BankRep, Options, SharePool};
use bond_accel::workload::ILLUSTRATIVE_POS_TOTAL;
use bond_accel::{BankEarns, Dust, Model, Policy};
use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha20Rng;

fn models() -> Vec<(&'static str, Box<dyn Fn() -> Box<dyn Model>>)> {
    let always = Policy { bank_earns: BankEarns::Always, ..Policy::NODE };
    vec![
        ("eager (today, FU1)", Box::new(|| Box::new(Eager::new(Policy::NODE, Dust::ToBiggest)) as Box<dyn Model>)),
        ("eager (per-bond rule)", Box::new(|| Box::new(Eager::new(Policy::PER_BOND, Dust::ToBiggest)) as Box<dyn Model>)),
        ("share pool, banks as zats, scan", Box::new(|| Box::new(SharePool::new(Policy::NODE, Options::new(40, Dust::Burn, BankRep::Zats))) as Box<dyn Model>)),
        (
            "share pool, current rule (roster banks as shares)",
            Box::new(|| {
                Box::new(SharePool::new(Policy::NODE, Options { commission_in_shares: true, ..Options::new(40, Dust::Burn, BankRep::RosterShares) }))
                    as Box<dyn Model>
            }),
        ),
        (
            "share pool, all banks earn (ordered index)",
            Box::new(move || {
                Box::new(SharePool::new(always, Options { commission_in_shares: true, ..Options::new(40, Dust::Burn, BankRep::Shares) }))
                    as Box<dyn Model>
            }),
        ),
        (
            "share pool, idle banks uncounted",
            Box::new(|| {
                let p = Policy { idle_bank_counts: false, ..Policy::NODE };
                Box::new(SharePool::new(p, Options { commission_in_shares: true, ..Options::new(40, Dust::Burn, BankRep::RosterShares) })) as Box<dyn Model>
            }),
        ),
        ("index q64", Box::new(|| Box::new(Index::new(Policy::NODE, Dust::Burn, 64)) as Box<dyn Model>)),
        ("hybrid (per-bond rule)", Box::new(|| Box::new(Hybrid::new(Policy::PER_BOND, Dust::Burn, 40)) as Box<dyn Model>)),
    ]
}

struct Timing {
    writes_per_block: f64,
    pay_ns: f64,
    action_ns: f64,
    work_per_block: f64,
    setup_ms: f64,
}

fn run(model: &mut dyn Model, bonds: u32, finalizers: u32, seed: u64) -> Timing {
    let mut rng = ChaCha20Rng::seed_from_u64(seed);
    let mut active: Vec<u32> = Vec::with_capacity(bonds as usize);
    let t = Instant::now();
    for b in 0..bonds {
        model.create(b, 10u64.pow(rng.random_range(6..=11)), rng.random_range(0..finalizers));
        active.push(b);
    }
    let setup_ms = t.elapsed().as_secs_f64() * 1e3;
    let mut next = bonds;
    for _ in 0..20 {
        model.pay(ILLUSTRATIVE_POS_TOTAL);
    }
    let work_before = model.pay_work();
    let writes_before = model.writes();
    let (mut pay, mut act, mut actions) = (0.0f64, 0.0f64, 0u64);
    const BLOCKS: u32 = 200;
    for _ in 0..BLOCKS {
        let t = Instant::now();
        for _ in 0..5 {
            model.create(next, 10u64.pow(rng.random_range(6..=11)), rng.random_range(0..finalizers));
            active.push(next);
            next += 1;
        }
        for _ in 0..5 {
            let i = rng.random_range(0..active.len());
            model.unbond(active.swap_remove(i));
        }
        for _ in 0..10 {
            let i = rng.random_range(0..active.len());
            model.redelegate(active[i], rng.random_range(0..finalizers));
        }
        act += t.elapsed().as_secs_f64();
        actions += 20;
        let t = Instant::now();
        model.pay(ILLUSTRATIVE_POS_TOTAL);
        pay += t.elapsed().as_secs_f64();
    }
    Timing {
        pay_ns: pay * 1e9 / BLOCKS as f64,
        action_ns: act * 1e9 / actions as f64,
        work_per_block: (model.pay_work() - work_before) as f64 / BLOCKS as f64,
        writes_per_block: (model.writes() - writes_before) as f64 / BLOCKS as f64,
        setup_ms,
    }
}

/// The pencilled pool, or its roster-index variant, at roster size `n`.
fn pencilled(n: usize, roster_index: bool) -> SharePool {
    SharePool::new(Policy { roster_n: n, ..Policy::NODE }, Options { roster_index, ..Options::pencilled() })
}

/// Quiet blocks: the payout alone, `(µs per block, state writes per block, work per block)`.
fn quiet(model: &mut dyn Model, bonds: u32, finalizers: u32, seed: u64) -> (f64, f64, f64) {
    let mut rng = ChaCha20Rng::seed_from_u64(seed);
    for b in 0..bonds {
        model.create(b, 10u64.pow(rng.random_range(6..=11)), rng.random_range(0..finalizers));
    }
    for _ in 0..20 {
        model.pay(ILLUSTRATIVE_POS_TOTAL);
    }
    let (w, k) = (model.writes(), model.pay_work());
    const BLOCKS: u32 = 500;
    let t = Instant::now();
    for _ in 0..BLOCKS {
        model.pay(ILLUSTRATIVE_POS_TOTAL);
    }
    let us = t.elapsed().as_secs_f64() * 1e6 / BLOCKS as f64;
    (us, (model.writes() - w) as f64 / BLOCKS as f64, (model.pay_work() - k) as f64 / BLOCKS as f64)
}

fn roster_index_comparison() {
    println!("| roster N | design | bonds | finalizers | quiet: pay µs | quiet: writes/block | quiet: work/block | busy: pay µs | busy: µs/action | busy: writes/block |");
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for n in [12usize, 100] {
        for &(b, f) in &[(10_000u32, 1_000u32), (100_000, 1_000), (1_000_000, 1_000), (1_000_000, 100_000)] {
            for index in [false, true] {
                let (qus, qw, qk) = quiet(&mut pencilled(n, index), b, f, 7);
                let busy = run(&mut pencilled(n, index), b, f, 7);
                let design = if index { "roster index" } else { "pencilled (N bank writes)" };
                println!(
                    "| {n} | {design} | {b} | {f} | {qus:.1} | {qw:.1} | {qk:.0} | {:.1} | {:.2} | {:.0} |",
                    busy.pay_ns / 1e3,
                    busy.action_ns / 1e3,
                    busy.writes_per_block
                );
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--roster-index") {
        roster_index_comparison();
        return;
    }
    let max_bonds: u32 = args.iter().position(|a| a == "--max-bonds").and_then(|i| args.get(i + 1)).map_or(1_000_000, |s| s.parse().expect("a number"));
    let grid: Vec<(u32, u32)> = [1_000u32, 10_000, 100_000, 1_000_000]
        .into_iter()
        .filter(|&b| b <= max_bonds)
        .flat_map(|b| [40u32, 1_000, 100_000].into_iter().filter(move |&f| f <= b).map(move |f| (b, f)))
        .collect();
    println!("| model | bonds | finalizers | pay µs/block | µs/action | work/block | writes/block (20 actions) | setup ms |");
    println!("|---|---|---|---|---|---|---|---|");
    for (name, make) in models() {
        for &(b, f) in &grid {
            let mut m = make();
            let t = run(m.as_mut(), b, f, 7);
            println!(
                "| {name} | {b} | {f} | {:.1} | {:.2} | {:.0} | {:.0} | {:.0} |",
                t.pay_ns / 1e3,
                t.action_ns / 1e3,
                t.work_per_block,
                t.writes_per_block,
                t.setup_ms
            );
        }
    }
}
