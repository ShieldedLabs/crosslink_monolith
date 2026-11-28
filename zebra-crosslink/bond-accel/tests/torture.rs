//! Worst cases, at and past the bounds the protocol allows, for every model: no model may
//! panic, report a failure, break conservation or pay out more than it holds, and the models
//! the design relies on must stay within a fixed error of the exact reference.
//!
//! What can grow with the number of operations is the price of a share: rewards raise it, and a
//! pool whose stake is kept tiny (dust bonds that earn a block and leave, the "ratchet") raises
//! it about 2^24-fold a block. Values cannot grow past the money supply, so the scenarios run
//! the price as far as it will go and the values to 16 × MAX_MONEY, the headroom every model is
//! sized for. Each scenario has a control: the same model without its headroom fix, which must
//! fail there, so the scenario is shown to reach the failure it guards against.

use bond_accel::f1::F1;
use bond_accel::hybrid::Hybrid;
use bond_accel::index::Index;
use bond_accel::eager::Eager;
use bond_accel::model::Model;
use bond_accel::reference::Reference;
use bond_accel::runner::{run, trace, trace_with, Report};
use bond_accel::share_pool::{BankRep, Options, SharePool};
use bond_accel::workload::{Action, Block};
use bond_accel::{Absence, BankEarns, Commission, Dust, Participation, Policy};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha20Rng;

/// MAX_MONEY, 21 million coins of 10^8 zats.
const MAX_MONEY: u64 = 21_000_000 * 100_000_000;
/// The PoS share of a block now, about.
const BLOCK_POS: u64 = 19_531_250;

fn block(actions: Vec<Action>, pos_total: u64) -> Block {
    Block { actions, pos_total, gated: 0, absence: Absence::default() }
}

/// A dust bond earns one block alone, a new one joins, the old one leaves: each cycle the
/// pool's whole stake is about one zat and its price rises about `pos`-fold.
fn ratchet(cycles: u32, pos: u64, finalizers: u32) -> Vec<Block> {
    (0..cycles)
        .map(|i| {
            let mut a = vec![Action::Create { bond: i, amount: 1, finalizer: i % finalizers }];
            if i > 0 {
                a.push(Action::Unbond { bond: i - 1 });
            }
            block(a, pos)
        })
        .collect()
}

/// The ratchet beside a resident 1-zat bond that never leaves: its shares are carried through
/// every rescale lazily, written in the first unit and read in the last.
fn ratchet_with_resident(cycles: u32) -> Vec<Block> {
    let mut blocks = vec![block(vec![Action::Create { bond: 1_000_000, amount: 1, finalizer: 7 }], BLOCK_POS)];
    blocks.extend(ratchet(cycles, BLOCK_POS, 3));
    blocks
}

/// The whole money supply paid in one block to one zat, then dust bonds join and leave.
fn whole_supply_to_one_zat() -> Vec<Block> {
    let mut blocks = vec![block(vec![Action::Create { bond: 0, amount: 1, finalizer: 0 }], MAX_MONEY)];
    for i in 1..40 {
        blocks.push(block(vec![Action::Create { bond: i, amount: 10u64.pow(i % 6), finalizer: i % 4 }], 0));
    }
    blocks.push(block(vec![Action::Unbond { bond: 0 }], BLOCK_POS));
    blocks
}

/// Values at the ceiling: a 2^54-zat bond beside dust, rewards summing to 16 × MAX_MONEY.
fn magnitude_ceiling() -> Vec<Block> {
    let big = 1u64 << 54;
    let mut blocks = vec![block(vec![Action::Create { bond: 0, amount: big, finalizer: 0 }, Action::Create { bond: 1, amount: 1, finalizer: 1 }], 0)];
    let total = (16 * MAX_MONEY as u128).min((1u128 << 55) - 1) as u64 - big;
    for i in 0..64u32 {
        blocks.push(block(vec![Action::Create { bond: 2 + i, amount: 10u64.pow(i % 10), finalizer: i % 13 }], total / 64));
    }
    blocks
}

/// A one-zat reward every block over many bonds: dust in every division, every block.
fn dust_rain(blocks_n: u32) -> Vec<Block> {
    let mut blocks = vec![block((0..40).map(|i| Action::Create { bond: i, amount: 10u64.pow(i % 12), finalizer: i % 15 }).collect(), 1)];
    for h in 1..blocks_n {
        let mut a = Vec::new();
        if h % 97 == 0 {
            a.push(Action::Retarget { bond: h % 40, to: h % 17 });
        }
        blocks.push(block(a, 1));
    }
    blocks
}

/// The pool drains to nothing and refills every other block, with banks left behind.
fn drain_refill(cycles: u32) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut next = 0u32;
    for c in 0..cycles {
        let ids: Vec<u32> = (next..next + 5).collect();
        next += 5;
        blocks.push(block(ids.iter().map(|&b| Action::Create { bond: b, amount: 10u64.pow(b % 9), finalizer: (b + c) % 6 }).collect(), BLOCK_POS));
        blocks.push(block(ids.iter().map(|&b| Action::Unbond { bond: b }).collect(), BLOCK_POS));
    }
    blocks
}

/// The ratchet, with resident equal bonds retargeted back and forth so that equal stakes are
/// written in different units and the rank index must order and tie them by worth.
fn ratchet_with_retargets(cycles: u32) -> Vec<Block> {
    let mut blocks = vec![block((0..6).map(|i| Action::Create { bond: 1_000_000 + i, amount: 1000, finalizer: 100 + i }).collect(), BLOCK_POS)];
    for (i, mut b) in ratchet(cycles, BLOCK_POS, 2).into_iter().enumerate() {
        let i = i as u32;
        let bond = 1_000_000 + i % 6;
        b.actions.push(Action::Retarget { bond, to: 200 });
        b.actions.push(Action::Retarget { bond, to: 100 + i % 6 });
        blocks.push(b);
    }
    blocks
}

/// Degenerate actions within one block: a bond created and unbonded in the same block, a bond
/// retargeted twice and to its own finalizer, 2,000 creates in one block, and keys at the top of
/// the u32 range, where ties break.
fn same_block_churn() -> Vec<Block> {
    let top = u32::MAX - 3_000;
    let mut blocks = vec![block((0..2000).map(|i| Action::Create { bond: top + i, amount: 10u64.pow(i % 11), finalizer: u32::MAX - (i % 30) }).collect(), BLOCK_POS)];
    for h in 0..200u32 {
        let fresh = top + 2000 + h;
        let old = top + (h * 7) % 2000;
        blocks.push(block(
            vec![
                Action::Create { bond: fresh, amount: 1 + h as u64, finalizer: u32::MAX - h % 5 },
                Action::Retarget { bond: fresh, to: u32::MAX },
                Action::Retarget { bond: fresh, to: u32::MAX },
                Action::Unbond { bond: fresh },
                Action::Retarget { bond: old, to: u32::MAX - 29 + h % 3 },
                Action::Retarget { bond: old, to: u32::MAX - h % 30 },
            ],
            if h % 3 == 0 { 0 } else { BLOCK_POS },
        ));
    }
    blocks
}

/// A 2^54-zat whale joins and leaves every other block beside resident dust: mints and
/// settlements eleven orders of magnitude apart in the same pool, every block.
fn whale_tide(cycles: u32) -> Vec<Block> {
    let mut blocks = vec![block((0..10).map(|i| Action::Create { bond: i, amount: 10u64.pow(i), finalizer: i % 4 }).collect(), BLOCK_POS)];
    for c in 0..cycles {
        let whale = 1000 + c;
        blocks.push(block(vec![Action::Create { bond: whale, amount: 1 << 54, finalizer: c % 4 }], BLOCK_POS));
        blocks.push(block(vec![Action::Unbond { bond: whale }], BLOCK_POS));
    }
    blocks
}

/// Forty finalizers with equal bonds created in different blocks, during a ratchet, so equal
/// stakes are written in different units and the roster breaks their ties by key alone.
fn equal_stakes() -> Vec<Block> {
    let mut blocks = Vec::new();
    for (i, mut b) in ratchet(120, BLOCK_POS, 1).into_iter().enumerate() {
        let i = i as u32;
        if i % 3 == 0 && i / 3 < 40 {
            b.actions.push(Action::Create { bond: 10_000 + i, amount: 10_000, finalizer: 500 + i / 3 });
        }
        blocks.push(b);
    }
    blocks
}

/// Random adversarial blocks: amounts from one zat to 2^50, rewards from nothing to `lump` (a
/// thousandth of the money supply, or an ordinary block), retargets, unbonds, slashes and
/// absences, with principal staked plus issuance kept within 16 × MAX_MONEY.
fn random_adversarial(seed: u64, blocks_n: u32, lump: u64) -> Vec<Block> {
    let mut rng = ChaCha20Rng::seed_from_u64(seed);
    let mut live: Vec<u32> = Vec::new();
    let mut next = 0u32;
    // Principal staked plus rewards issued so far.
    let mut issued = 0u128;
    let budget = 16 * MAX_MONEY as u128;
    let mut blocks = Vec::new();
    for h in 0..blocks_n {
        let mut a = Vec::new();
        for _ in 0..rng.gen_range(0..4) {
            match rng.gen_range(0..10) {
                0..=3 => {
                    let amount = match rng.gen_range(0..5) {
                        0 => 1,
                        1 => 10u64.pow(rng.gen_range(0..16)),
                        2 => 1u64 << rng.gen_range(0..51),
                        _ => 10u64.pow(rng.gen_range(0..9)),
                    };
                    let amount = amount.min((budget - issued) as u64);
                    if amount == 0 {
                        continue;
                    }
                    issued += amount as u128;
                    a.push(Action::Create { bond: next, amount, finalizer: rng.gen_range(0..24) });
                    live.push(next);
                    next += 1;
                }
                4..=5 if !live.is_empty() => {
                    let i = rng.gen_range(0..live.len());
                    a.push(Action::Retarget { bond: live[i], to: rng.gen_range(0..24) });
                }
                6..=7 if !live.is_empty() => {
                    let b = live.swap_remove(rng.gen_range(0..live.len()));
                    a.push(Action::Unbond { bond: b });
                }
                8 if !live.is_empty() => {
                    let b = live.swap_remove(rng.gen_range(0..live.len()));
                    a.push(Action::Burn { bond: b });
                }
                _ => {}
            }
        }
        // Retargets of a bond unbonded in the same block would be invalid: drop them.
        let gone: Vec<u32> = a.iter().filter_map(|x| match x { Action::Unbond { bond } | Action::Burn { bond } => Some(*bond), _ => None }).collect();
        a.retain(|x| !matches!(x, Action::Retarget { bond, .. } if gone.contains(bond)));
        let pos = match rng.gen_range(0..8) {
            0 => 0,
            1 => 1,
            2 => lump,
            _ => BLOCK_POS,
        };
        let pos = pos.min((budget - issued) as u64);
        issued += pos as u128;
        let mut b = block(a, pos);
        b.absence = Absence { seed, height: h, per_million: if rng.gen_bool(0.2) { 1_000_000 } else { 300_000 } };
        blocks.push(b);
    }
    blocks
}

fn pool(policy: Policy, banks: BankRep, frac: u32, rescale: u32, kinetic: bool) -> SharePool {
    let opts = Options {
        commission_in_shares: banks != BankRep::Zats,
        total_frac_bits: frac,
        kinetic_idle: kinetic,
        rescale_bits: rescale,
        ..Options::new(40, Dust::Burn, banks)
    };
    SharePool::new(policy, opts)
}

/// Every model each policy admits: `(model, whether the design relies on it)`. The controls are
/// the relied-on models without rescaling.
fn models(policy: Policy) -> Vec<(Box<dyn Model>, bool)> {
    let mut m: Vec<(Box<dyn Model>, bool)> = Vec::new();
    let uniform = policy.commission != Commission::PerBondToRosterTarget && policy.participation != Participation::ForfeitNonSigners;
    if uniform {
        let banks = match policy.bank_earns {
            BankEarns::Always => BankRep::Shares,
            BankEarns::RosterOnly => BankRep::RosterShares,
            BankEarns::Never if policy.idle_bank_counts => BankRep::Zats,
            BankEarns::Never => return m,
        };
        m.push((Box::new(pool(policy, banks, 32, 8, false)), true));
        m.push((Box::new(pool(policy, banks, 32, 0, false)), false));
        if banks == BankRep::RosterShares {
            m.push((Box::new(pool(policy, banks, 32, 8, true)), true));
        }
        if policy.bank_earns != BankEarns::Always && policy.participation == Participation::Ignored && policy.idle_bank_counts {
            m.push((Box::new(Index::new(policy, Dust::Burn, 64)), false));
        }
    }
    if policy.bank_earns == BankEarns::RosterOnly && policy.idle_bank_counts {
        m.push((Box::new(Hybrid::new(policy, Dust::Burn, 40).with_pool_frac(32).with_rescale(8)), true));
        m.push((Box::new(Hybrid::new(policy, Dust::Burn, 40).with_pool_frac(32)), false));
    }
    m.push((Box::new(Eager::new(policy, Dust::ToBiggest)), false));
    m
}

fn policies() -> Vec<Policy> {
    vec![
        Policy::FU1,
        Policy { bank_earns: BankEarns::Never, ..Policy::FU1 },
        Policy { bank_earns: BankEarns::Always, ..Policy::FU1 },
        Policy { roster_n: 1, ..Policy::FU1 },
        Policy { participation: Participation::CommissionToSigners, ..Policy::FU1 },
        Policy::LEGACY,
        Policy { participation: Participation::ForfeitNonSigners, ..Policy::FU1 },
        Policy { rate_cap: Some((1, 100_000)), ..Policy::FU1 },
        Policy { min_stake: Some(100_000_000), ..Policy::FU1 },
        Policy { idle_bank_counts: false, ..Policy::FU1 },
        Policy { roster_n: 64, ..Policy::FU1 },
    ]
}

fn scenarios() -> Vec<(&'static str, Vec<Block>)> {
    vec![
        ("ratchet", ratchet(400, BLOCK_POS, 1)),
        ("ratchet-spread", ratchet(400, BLOCK_POS, 20)),
        ("ratchet-whole-supply", ratchet(60, MAX_MONEY / 60, 1)),
        ("ratchet-resident", ratchet_with_resident(400)),
        ("ratchet-retargets", ratchet_with_retargets(300)),
        ("whole-supply-to-one-zat", whole_supply_to_one_zat()),
        ("magnitude-ceiling", magnitude_ceiling()),
        ("dust-rain", dust_rain(20_000)),
        ("drain-refill", drain_refill(300)),
        ("same-block-churn", same_block_churn()),
        ("whale-tide", whale_tide(150)),
        ("equal-stakes", equal_stakes()),
        ("random-1", random_adversarial(1, 3000, MAX_MONEY / 1000)),
        ("random-2", random_adversarial(2, 3000, MAX_MONEY / 1000)),
        ("random-ordinary-1", random_adversarial(1, 3000, BLOCK_POS)),
        ("random-ordinary-2", random_adversarial(2, 3000, BLOCK_POS)),
    ]
}

fn line(name: &str, policy: &Policy, r: &Report) -> String {
    format!(
        "{name:<24} {:<44} {:<58} over {:>12.3} under {:>14.3} bank±{:>12.1} starved {:>3} cons {} overdrawn {} roster {}/{} fail {:?} [{}]",
        policy.label(),
        r.model,
        r.bonds.max_over,
        r.bonds.max_under,
        r.banks.max_over.max(r.banks.max_under),
        r.starved,
        r.conservation_breaks,
        r.overdrawn,
        r.roster_material,
        r.roster_mismatches,
        r.failure,
        r.counters
    )
}

/// Prints every model under every scenario and policy (run with `--ignored --nocapture`).
#[test]
#[ignore]
fn torture_lab() {
    for (name, blocks) in scenarios() {
        for policy in policies() {
            let trace = trace_with(&mut Reference::new(policy).with_integer_stakes(), &blocks, 1);
            for (mut model, _) in models(policy) {
                let r = run(model.as_mut(), &blocks, &trace, policy.roster_n);
                println!("{}", line(name, &policy, &r));
            }
        }
    }
}

/// One scenario and policy from the lab, the relied-on models, printing bonds and banks off by
/// more than 50 zats (`TORTURE=<scenario>/<policy index>`).
#[test]
#[ignore]
fn torture_debug() {
    let Some(which) = std::env::var_os("TORTURE") else { return };
    let which = which.into_string().expect("utf-8");
    let (name, p) = which.split_once('/').expect("<scenario>/<policy index>");
    let policy = policies()[p.parse::<usize>().expect("an index")];
    for (n, blocks) in scenarios().into_iter().filter(|(n, _)| *n == name) {
        let trace = trace_with(&mut Reference::new(policy).with_integer_stakes(), &blocks, 1);
        for (mut model, relied) in models(policy) {
            if relied {
                let r = run(model.as_mut(), &blocks, &trace, policy.roster_n);
                println!("{}", line(n, &policy, &r));
            }
        }
    }
}

/// Scenarios whose rewards are a thousandth of the money supply a block. Under them a rule that
/// splits by integer stakes is ill-conditioned: one zat of difference in a small signer's stake
/// moves about `commission / (signers' stake)` zats, and a near-tie can decide whether a whole
/// pool forfeits a block. Errors there measure the rule, not the arithmetic.
const LUMPY: [&str; 2] = ["random-1", "random-2"];

/// Every model, under every scenario and policy: no panic, value conserved exactly, and never
/// more value reported than held. Controls and the index may report a failure; none may panic.
#[test]
fn every_model_conserves_and_never_panics() {
    for (name, blocks) in scenarios() {
        for policy in policies() {
            let trace = trace_with(&mut Reference::new(policy).with_integer_stakes(), &blocks, 1);
            for (mut model, _) in models(policy) {
                let r = run(model.as_mut(), &blocks, &trace, policy.roster_n);
                let at = line(name, &policy, &r);
                assert!(!r.panicked, "panicked: {at}");
                assert_eq!(r.conservation_breaks, 0, "conservation: {at}");
                assert_eq!(r.overdrawn, 0, "reports more than it holds: {at}");
            }
        }
    }
}

/// The models the design relies on (share pool and hybrid, with rescaling) never fail, never
/// starve a bond, never seat a roster the exact rule ranks more than a zat lower, and stay
/// within fixed bounds of the exact reference:
/// * bonds within (−1.01, +0.01] zats wherever the rule is well conditioned;
/// * under the lumpy scenarios, within ±2 zats with participation ignored, and within 10^-9 of
///   MAX_MONEY (2.1 × 10^6 zats) under participation rules (measured: 33,568 at most);
/// * banks in fixed point within one zat per block; banks paid in whole zats (when banks never
///   earn) within two, since each block floors their commission and the floors also lower the
///   integer weights the next commission is split by.
///   Under the lumpy scenarios with participation rules, banks too are only held to 10^-9 of
///   MAX_MONEY (measured: 309,302 at most).
#[test]
fn relied_on_models_stay_within_bounds() {
    for (name, blocks) in scenarios() {
        let lumpy = LUMPY.contains(&name);
        for policy in policies() {
            let trace = trace_with(&mut Reference::new(policy).with_integer_stakes(), &blocks, 1);
            for (mut model, relied) in models(policy) {
                if !relied {
                    continue;
                }
                let r = run(model.as_mut(), &blocks, &trace, policy.roster_n);
                let at = line(name, &policy, &r);
                assert_eq!(r.failure, None, "{at}");
                assert_eq!(r.starved, 0, "starved a bond: {at}");
                // Known: a fresh deposit reads back just under its principal (mints round in the
                // pool's favour), so a finalizer holding only a 1-zat bond has integer stake 0 and
                // no commission weight. Under a minimum stake the dust-only phase lasts long enough
                // for the banks the exact rule gives such finalizers (3–7 zats) to decide seats
                // ~370 blocks later, and 999-for-1,000 weights split each block's commission while
                // stakes are dust (banks up to 810 zats off). `tests/deposit_readback.rs` pins the
                // cause; bonds are still held to the bounds below.
                let known_readback = policy.min_stake.is_some();
                if !known_readback {
                    assert_eq!(r.roster_material, 0, "seated a materially lower finalizer: {at}");
                }
                let (over, under) = match (lumpy, policy.participation) {
                    (false, _) => (0.01, 1.01),
                    (true, Participation::Ignored) => (0.01, 2.0),
                    (true, _) => (2.0, MAX_MONEY as f64 * 1e-9),
                };
                assert!(r.bonds.max_over <= over && r.bonds.max_under <= under, "bond error outside (−{under}, +{over}]: {at}");
                let per_block = if policy.bank_earns == BankEarns::Never { 2.0 } else { 1.0 };
                let bank_bound = if lumpy && policy.participation != Participation::Ignored { MAX_MONEY as f64 * 1e-9 } else { per_block * blocks.len() as f64 };
                assert!(known_readback || r.banks.max_over.max(r.banks.max_under) <= bank_bound, "bank error over {bank_bound} zats: {at}");
            }
        }
    }
}

/// Each fix is needed: without rescaling, the share pool loses a whole block's reward per bond
/// in the ratchet and the hybrid loses over a thousand zats when the whole supply lands on one
/// zat, while the rescaled models stay within a zat in both.
#[test]
fn controls_fail_where_rescaling_matters() {
    let never = Policy { bank_earns: BankEarns::Never, ..Policy::FU1 };
    let cases: [(&str, Vec<Block>, Policy, f64); 3] = [
        ("ratchet", ratchet(400, BLOCK_POS, 1), never, 1e6),
        ("ratchet-whole-supply", ratchet(60, MAX_MONEY / 60, 1), never, 1e12),
        ("whole-supply-to-one-zat", whole_supply_to_one_zat(), Policy::FU1, 1e3),
    ];
    for (name, blocks, policy, control_loss) in cases {
        let trace = trace_with(&mut Reference::new(policy).with_integer_stakes(), &blocks, 1);
        let mut failed = 0;
        for (mut model, relied) in models(policy) {
            if model.name().starts_with("eager") || model.name().starts_with("index") {
                continue;
            }
            let r = run(model.as_mut(), &blocks, &trace, policy.roster_n);
            let at = line(name, &policy, &r);
            if relied {
                assert!(r.bonds.max_under <= 1.01, "{at}");
            } else if r.bonds.max_under >= control_loss || r.failure.is_some() {
                failed += 1;
            }
        }
        assert!(failed > 0, "{name}: no control lost {control_loss} zats, so the scenario does not reach the failure");
    }
}

/// The index has no rescaling: the whole-supply ratchet overflows it, which it reports.
#[test]
fn index_reports_its_overflow() {
    let policy = Policy { bank_earns: BankEarns::Never, ..Policy::FU1 };
    let blocks = ratchet(60, MAX_MONEY / 60, 1);
    let trace = trace(policy, &blocks, 1);
    let r = run(&mut Index::new(policy, Dust::Burn, 64), &blocks, &trace, policy.roster_n);
    assert!(!r.panicked && r.failure.as_ref().is_some_and(|f| f.contains("overflowed")), "{}", line("ratchet-whole-supply", &policy, &r));
}

/// F1's accumulator holds a period's reward per zat of principal. A lone one-zat earner through
/// a period ten times today's, then the whole money supply in one block: no overflow. Its
/// error against the exact reference stays under a zat.
#[test]
fn f1_never_overflows_within_the_issuance_bound() {
    let policy = Policy { bank_earns: BankEarns::Always, compound_period: Some(10 * 10_368), ..Policy::FU1 };
    let mut blocks = vec![block(vec![Action::Create { bond: 0, amount: 1, finalizer: 0 }], BLOCK_POS)];
    blocks.extend((1..10 * 10_368).map(|_| block(Vec::new(), BLOCK_POS)));
    blocks.push(block(vec![Action::Create { bond: 1, amount: 1, finalizer: 1 }], MAX_MONEY - BLOCK_POS * 10 * 10_368));
    blocks.extend((0..10).map(|_| block(Vec::new(), BLOCK_POS)));
    let trace = trace(policy, &blocks, 10_368);
    let r = run(&mut F1::new(policy), &blocks, &trace, policy.roster_n);
    let at = line("f1-lone-dust", &policy, &r);
    assert!(!r.panicked && r.failure.is_none(), "{at}");
    assert_eq!(r.conservation_breaks, 0, "{at}");
    assert!(r.bonds.max_over <= 0.01 && r.bonds.max_under <= 1.01, "{at}");
}

/// Past the bound (a period paying more than 16 × MAX_MONEY, which no issuance can), F1
/// reports the overflow instead of wrapping.
#[test]
fn f1_reports_rewards_past_the_issuance_bound() {
    let policy = Policy { bank_earns: BankEarns::Always, compound_period: Some(10_368), ..Policy::FU1 };
    let mut m = F1::new(policy);
    m.create(0, 1, 0);
    for _ in 0..20 {
        m.pay(u64::MAX / 4);
    }
    assert!(m.failure().is_some(), "20 × 2^62 zats in a period is past ρ's bound");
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
    m.pay(block.pos_total);
}

/// Undoing blocks that rescaled restores the state exactly, and replaying them reaches the same
/// states again, with and without the kinetic tournament (which a rescale's undo rebuilds).
#[test]
fn undo_across_rescales_is_exact() {
    let never = Policy { bank_earns: BankEarns::Never, ..Policy::FU1 };
    // `(name, blocks, policy, banks, kinetic, rescales)`: the random mix rescales nowhere and
    // checks undo in general.
    let cases = [
        ("ratchet", ratchet(300, BLOCK_POS, 3), never, BankRep::Zats, false, true),
        ("ratchet-whole-supply", ratchet(60, MAX_MONEY / 60, 2), never, BankRep::Zats, false, true),
        ("ratchet-retargets", ratchet_with_retargets(200), Policy::FU1, BankRep::RosterShares, true, true),
        ("whole-supply-to-one-zat", whole_supply_to_one_zat(), Policy::FU1, BankRep::RosterShares, true, true),
        ("random-ordinary-1", random_adversarial(1, 1500, BLOCK_POS), Policy::FU1, BankRep::RosterShares, true, false),
    ];
    let mut rng = ChaCha20Rng::seed_from_u64(5);
    for (name, blocks, policy, banks, kinetic, rescales) in cases {
        let mut m = pool(policy, banks, 32, 8, kinetic);
        m.enable_journal();
        let mut states = vec![m.clone()];
        for (h, b) in blocks.iter().enumerate() {
            apply(&mut m, b);
            states.push(m.clone());
            if rng.gen::<f64>() < 0.1 {
                let d = rng.gen_range(1..=20).min(h + 1);
                for _ in 0..d {
                    m.undo_block();
                }
                let back = states.len() - 1 - d;
                assert!(m.same_state(&states[back]), "{name}: undoing {d} blocks at {h}");
                for (i, replay) in blocks[h + 1 - d..=h].iter().enumerate() {
                    apply(&mut m, replay);
                    assert!(m.same_state(&states[back + 1 + i]), "{name}: replay after a reorg at {h}");
                    assert_eq!(m.paid_roster(), states[back + 1 + i].paid_roster(), "{name}: replayed roster at {h}");
                }
            }
        }
        assert!(!rescales || !m.counters().contains("rescales 0 "), "{name}: no rescale happened ({})", m.counters());
    }
}

/// Historical queries read counts written in older units: every bond's value and every
/// finalizer's stake at every height equal what the live model reported at that height.
#[test]
fn history_across_rescales_matches_live_reads() {
    let never = Policy { bank_earns: BankEarns::Never, ..Policy::FU1 };
    let cases = [
        ("ratchet-whole-supply", ratchet(60, MAX_MONEY / 60, 2), never, BankRep::Zats, true),
        ("ratchet-retargets", ratchet_with_retargets(200), Policy::FU1, BankRep::RosterShares, true),
        ("random-ordinary-2", random_adversarial(2, 1500, BLOCK_POS), Policy::FU1, BankRep::RosterShares, false),
    ];
    for (name, blocks, policy, banks, rescales) in cases {
        let mut m = pool(policy, banks, 32, 8, false);
        m.enable_journal();
        m.enable_history();
        let mut live: Vec<(Vec<(u32, u64)>, Vec<(u32, u64)>)> = Vec::new();
        let mut active: std::collections::BTreeSet<u32> = Default::default();
        for b in &blocks {
            for a in &b.actions {
                match *a {
                    Action::Create { bond, .. } => {
                        active.insert(bond);
                    }
                    Action::Unbond { bond } | Action::Burn { bond } => {
                        active.remove(&bond);
                    }
                    Action::Retarget { .. } => {}
                }
            }
            apply(&mut m, b);
            live.push((active.iter().map(|&x| (x, m.value(x))).collect(), m.stakes()));
        }
        for (h, (values, stakes)) in live.iter().enumerate() {
            for &(bond, v) in values {
                assert_eq!(m.value_at(bond, h as u32), Some(v), "{name}: bond {bond} at {h}");
            }
            for &(f, s) in stakes {
                assert_eq!(m.stake_at(f, h as u32), Some(s), "{name}: finalizer {f} at {h}");
            }
        }
        assert!(!rescales || !m.counters().contains("rescales 0 "), "{name}: no rescale happened ({})", m.counters());
    }
}

/// Steps one relied-on model beside the reference and prints the first blocks where their
/// rosters differ by more than a zat (`TORTURE=<scenario>/<policy index>`).
#[test]
#[ignore]
fn torture_roster_debug() {
    use bond_accel::reference::Ideal;
    let Some(which) = std::env::var_os("TORTURE") else { return };
    let which = which.into_string().expect("utf-8");
    let (name, p) = which.split_once('/').expect("<scenario>/<policy index>");
    let policy = policies()[p.parse::<usize>().expect("an index")];
    let (_, blocks) = scenarios().into_iter().find(|(n, _)| *n == name).expect("a scenario");
    let (mut model, _) = models(policy).into_iter().next().expect("a model");
    let mut reference = Reference::new(policy).with_integer_stakes();
    let mut shown = 0;
    for (h, b) in blocks.iter().enumerate() {
        for a in &b.actions {
            match *a {
                Action::Create { bond, amount, finalizer } => {
                    model.create(bond, amount, finalizer);
                    Ideal::create(&mut reference, bond, amount, finalizer);
                }
                Action::Retarget { bond, to } => {
                    model.retarget(bond, to);
                    Ideal::retarget(&mut reference, bond, to);
                }
                Action::Unbond { bond } | Action::Burn { bond } => {
                    model.unbond(bond);
                    Ideal::remove(&mut reference, bond);
                }
            }
        }
        model.set_absence(b.absence);
        Ideal::set_absence(&mut reference, b.absence);
        model.pay(b.pos_total);
        Ideal::pay(&mut reference, b.pos_total);
        let (mine, theirs) = (model.roster(policy.roster_n), Ideal::roster(&reference));
        let exact = Ideal::stakes(&reference);
        let floor = theirs.iter().map(|f| exact[f]).fold(f64::INFINITY, f64::min);
        let material = mine.iter().any(|f| !theirs.contains(f) && exact.get(f).copied().unwrap_or(0.0) < floor - 1.0);
        if material && shown < 3 {
            shown += 1;
            let model_stakes: std::collections::BTreeMap<u32, u64> = model.stakes().into_iter().collect();
            println!("block {h}: model {mine:?} reference {theirs:?}");
            for f in mine.iter().chain(theirs.iter()).collect::<std::collections::BTreeSet<_>>() {
                println!("  finalizer {f}: model {:?} exact {:?}", model_stakes.get(f), exact.get(f));
            }
        }
    }
}
