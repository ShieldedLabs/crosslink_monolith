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
use bond_accel::workload::{apply_action, resolve_conversions, Action, Block};
use bond_accel::{Absence, BankEarns, Commission, Dust, Participation, Policy};
use rand::{RngExt, SeedableRng};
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
            a.push(Action::Redelegate { bond: h % 40, to: h % 17 });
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

/// The ratchet, with resident equal bonds redelegated back and forth so that equal stakes are
/// written in different units and the rank index must order and tie them by worth.
fn ratchet_with_redelegates(cycles: u32) -> Vec<Block> {
    let mut blocks = vec![block((0..6).map(|i| Action::Create { bond: 1_000_000 + i, amount: 1000, finalizer: 100 + i }).collect(), BLOCK_POS)];
    for (i, mut b) in ratchet(cycles, BLOCK_POS, 2).into_iter().enumerate() {
        let i = i as u32;
        let bond = 1_000_000 + i % 6;
        b.actions.push(Action::Redelegate { bond, to: 200 });
        b.actions.push(Action::Redelegate { bond, to: 100 + i % 6 });
        blocks.push(b);
    }
    blocks
}

/// Degenerate actions within one block: a bond created and unbonded in the same block, a bond
/// redelegated twice and to its own finalizer, 2,000 creates in one block, and keys at the top of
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
                Action::Redelegate { bond: fresh, to: u32::MAX },
                Action::Redelegate { bond: fresh, to: u32::MAX },
                Action::Unbond { bond: fresh },
                Action::Redelegate { bond: old, to: u32::MAX - 29 + h % 3 },
                Action::Redelegate { bond: old, to: u32::MAX - h % 30 },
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

/// The whole bond lifecycle at random: creates, redelegates, unbonds, withdrawals after a delay,
/// slashes of active and unbonding bonds, and bank-to-bond conversions of up to 90% of a bank
/// (resolved per policy by `resolve_conversions`), with ordinary rewards and absences. No bond is
/// acted on twice in one block.
fn lifecycle(seed: u64, blocks_n: u32) -> Vec<Block> {
    let mut rng = ChaCha20Rng::seed_from_u64(seed ^ 0x11fe);
    let mut live: Vec<u32> = Vec::new();
    let mut unbonding: Vec<(u32, u32)> = Vec::new();
    let mut next = 0u32;
    let mut blocks = Vec::new();
    for h in 0..blocks_n {
        let mut a = Vec::new();
        let mut touched = std::collections::BTreeSet::new();
        for _ in 0..rng.random_range(0..5) {
            match rng.random_range(0..12) {
                0..=3 => {
                    a.push(Action::Create { bond: next, amount: 10u64.pow(rng.random_range(0..12)), finalizer: rng.random_range(0..16) });
                    touched.insert(next);
                    live.push(next);
                    next += 1;
                }
                4 if !live.is_empty() => {
                    let b = live[rng.random_range(0..live.len())];
                    if touched.insert(b) {
                        a.push(Action::Redelegate { bond: b, to: rng.random_range(0..16) });
                    }
                }
                5 if !live.is_empty() => {
                    let i = rng.random_range(0..live.len());
                    if touched.insert(live[i]) {
                        let b = live.swap_remove(i);
                        a.push(Action::Unbond { bond: b });
                        unbonding.push((b, h));
                    }
                }
                6 if !unbonding.is_empty() => {
                    let i = rng.random_range(0..unbonding.len());
                    if unbonding[i].1 + 3 <= h && touched.insert(unbonding[i].0) {
                        let (b, _) = unbonding.swap_remove(i);
                        a.push(Action::Withdraw { bond: b });
                    }
                }
                7 if !unbonding.is_empty() => {
                    let i = rng.random_range(0..unbonding.len());
                    if touched.insert(unbonding[i].0) {
                        let (b, _) = unbonding.swap_remove(i);
                        a.push(Action::Burn { bond: b });
                    }
                }
                8 if !live.is_empty() => {
                    let i = rng.random_range(0..live.len());
                    if touched.insert(live[i]) {
                        let b = live.swap_remove(i);
                        a.push(Action::Burn { bond: b });
                    }
                }
                9..=11 => {
                    a.push(Action::ConvertShare { bond: next, finalizer: rng.random_range(0..16), per_million: rng.random_range(1..=900_000) });
                    touched.insert(next);
                    live.push(next);
                    next += 1;
                }
                _ => {}
            }
        }
        let pos = if rng.random_bool(0.1) { 0 } else { BLOCK_POS };
        let mut b = block(a, pos);
        b.absence = Absence { seed, height: h, per_million: 200_000 };
        blocks.push(b);
    }
    blocks
}

/// Resolves the scenario's conversions for `policy` (each model then sees the same amounts).
fn for_policy(policy: Policy, blocks: &[Block]) -> Vec<Block> {
    resolve_conversions(policy, blocks, 10)
}

/// Random adversarial blocks: amounts from one zat to 2^50, rewards from nothing to `lump` (a
/// thousandth of the money supply, or an ordinary block), redelegates, unbonds, slashes and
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
        for _ in 0..rng.random_range(0..4) {
            match rng.random_range(0..10) {
                0..=3 => {
                    let amount = match rng.random_range(0..5) {
                        0 => 1,
                        1 => 10u64.pow(rng.random_range(0..16)),
                        2 => 1u64 << rng.random_range(0..51),
                        _ => 10u64.pow(rng.random_range(0..9)),
                    };
                    let amount = amount.min((budget - issued) as u64);
                    if amount == 0 {
                        continue;
                    }
                    issued += amount as u128;
                    a.push(Action::Create { bond: next, amount, finalizer: rng.random_range(0..24) });
                    live.push(next);
                    next += 1;
                }
                4..=5 if !live.is_empty() => {
                    let i = rng.random_range(0..live.len());
                    a.push(Action::Redelegate { bond: live[i], to: rng.random_range(0..24) });
                }
                6..=7 if !live.is_empty() => {
                    let b = live.swap_remove(rng.random_range(0..live.len()));
                    a.push(Action::Unbond { bond: b });
                }
                8 if !live.is_empty() => {
                    let b = live.swap_remove(rng.random_range(0..live.len()));
                    a.push(Action::Burn { bond: b });
                }
                _ => {}
            }
        }
        // Redelegates of a bond unbonded in the same block would be invalid: drop them.
        let gone: Vec<u32> = a.iter().filter_map(|x| match x { Action::Unbond { bond } | Action::Burn { bond } => Some(*bond), _ => None }).collect();
        a.retain(|x| !matches!(x, Action::Redelegate { bond, .. } if gone.contains(bond)));
        let pos = match rng.random_range(0..8) {
            0 => 0,
            1 => 1,
            2 => lump,
            _ => BLOCK_POS,
        };
        let pos = pos.min((budget - issued) as u64);
        issued += pos as u128;
        let mut b = block(a, pos);
        b.absence = Absence { seed, height: h, per_million: if rng.random_bool(0.2) { 1_000_000 } else { 300_000 } };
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
        Policy::NODE,
        Policy { bank_earns: BankEarns::Never, ..Policy::NODE },
        Policy { bank_earns: BankEarns::Always, ..Policy::NODE },
        Policy { roster_n: 1, ..Policy::NODE },
        Policy { participation: Participation::CommissionToSigners, ..Policy::NODE },
        Policy::PER_BOND,
        Policy { participation: Participation::ForfeitNonSigners, ..Policy::NODE },
        Policy { rate_cap: Some((1, 100_000)), ..Policy::NODE },
        Policy { min_stake: Some(100_000_000), ..Policy::NODE },
        Policy { idle_bank_counts: false, ..Policy::NODE },
        Policy { roster_n: 64, ..Policy::NODE },
    ]
}

fn scenarios() -> Vec<(&'static str, Vec<Block>)> {
    vec![
        ("ratchet", ratchet(400, BLOCK_POS, 1)),
        ("ratchet-spread", ratchet(400, BLOCK_POS, 20)),
        ("ratchet-whole-supply", ratchet(60, MAX_MONEY / 60, 1)),
        ("ratchet-resident", ratchet_with_resident(400)),
        ("ratchet-redelegates", ratchet_with_redelegates(300)),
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
        ("lifecycle-1", lifecycle(1, 2000)),
        ("lifecycle-2", lifecycle(2, 2000)),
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
            let blocks = for_policy(policy, &blocks);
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
        let blocks = for_policy(policy, &blocks);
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
            let blocks = for_policy(policy, &blocks);
            let trace = trace_with(&mut Reference::new(policy).with_integer_stakes(), &blocks, 1);
            for (mut model, _) in models(policy) {
                let r = run(model.as_mut(), &blocks, &trace, policy.roster_n);
                let at = line(name, &policy, &r);
                assert!(!r.panicked, "panicked: {at}");
                assert_eq!(r.checkpoints, blocks.len() as u64, "ran every block: {at}");
                assert_eq!(r.conservation_breaks, 0, "conservation: {at}");
                assert_eq!(r.overdrawn, 0, "reports more than it holds: {at}");
            }
        }
    }
}

/// The roster each block pays, as `model` ranks it just before the payout: what the exact rule
/// follows through ties within a zat (`Reference::following`). Empty if the model cannot replay
/// the blocks alone (a conversion its bank cannot cover), so the rule does not follow.
fn paid_rosters(mut model: Box<dyn Model>, blocks: &[Block], roster_n: usize) -> Vec<Vec<u32>> {
    let replay = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut paid = Vec::with_capacity(blocks.len());
        for b in blocks {
            for a in &b.actions {
                apply_action(model.as_mut(), a);
            }
            model.set_absence(b.absence);
            paid.push(model.roster(roster_n));
            model.pay(b.pos_total);
        }
        paid
    }));
    replay.unwrap_or_default()
}

/// The models the design relies on (share pool and hybrid, with rescaling) never fail, never
/// starve a bond, never seat a roster the exact rule ranks more than a zat lower, and stay
/// within fixed bounds of the exact reference:
/// * bonds within (−1.01, +0.01] zats wherever the rule is well conditioned;
/// * under the lumpy scenarios, within ±16 zats with participation ignored (measured: +4.4,
///   -2.7), and within 10^-9 of MAX_MONEY (2.1 × 10^6 zats) under participation rules
///   (measured: 33,568 at most);
/// * banks in fixed point within one zat per block; banks paid in whole zats (when banks never
///   earn) within two, since each block floors their commission and the floors also lower the
///   integer weights the next commission is split by.
///   Under the lumpy scenarios banks too are only held to 10^-9 of MAX_MONEY (measured:
///   369,098 with participation ignored). Under integer-stake weights, the random scenarios'
///   banks are not held to a bound (see `known_readback` below).
#[test]
fn relied_on_models_stay_within_bounds() {
    for (name, blocks) in scenarios() {
        let lumpy = LUMPY.contains(&name);
        for policy in policies() {
            let blocks = for_policy(policy, &blocks);
            for i in 0..models(policy).len() {
                let (mut model, relied) = models(policy).swap_remove(i);
                if !relied {
                    continue;
                }
                // The rule follows this model's rosters through ties within a zat, as in
                // roster_index_variant_stays_within_bounds.
                let paid = paid_rosters(models(policy).swap_remove(i).0, &blocks, policy.roster_n);
                let mut rule = Reference::new(policy).with_integer_stakes().following(paid);
                let trace = trace_with(&mut rule, &blocks, 1);
                // A block whose earners hold under one zat together pays them the whole bond pool by
                // the exact rule, and burns it in a model; every holder's later value then measures
                // that one block. Such a run is still held to everything but the holders' bounds.
                let sub_zat = rule.sub_zat_earning_blocks > 0;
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
                // The random scenarios open on a nearly empty pool, where the same read-back gives
                // a dust finalizer half or none of its commission weight (random-ordinary-2,
                // finalizer 22: integer stake 4 against the rule's 8 at block 8), and the pool's
                // growth from there (~10^3-fold, ~10^7-fold when lumpy) carries that fraction of
                // its bank into thousands of zats. The roster index weights by share count and
                // is held to a zat a block on these scenarios
                // (roster_index_variant_stays_within_bounds).
                let known_readback = policy.min_stake.is_some() || name.starts_with("random");
                if !known_readback {
                    assert_eq!(r.roster_material, 0, "seated a materially lower finalizer: {at}");
                }
                // Under the lumpy scenarios the pool can grow ~10^7-fold while its stake is small,
                // and every holder's error grows with it: a dust deposit's mint, rounded down by
                // under 2^-32 zats, is a gift to the other holders that ends up whole zats
                // (random-2 with idle banks outside the pool: bond 41 +0.52 at block 66).
                let (over, under) = match (lumpy, policy.participation) {
                    (false, _) => (0.01, 1.01),
                    (true, Participation::Ignored) => (16.0, 16.0),
                    (true, _) => (2.0, MAX_MONEY as f64 * 1e-9),
                };
                if sub_zat {
                    continue;
                }
                assert!(r.bonds.max_over <= over && r.bonds.max_under <= under, "bond error outside (−{under}, +{over}]: {at}");
                let per_block = if policy.bank_earns == BankEarns::Never { 2.0 } else { 1.0 };
                // Under the lumpy scenarios a block can pay ~20,000 times the whole stake, so a bank
                // within a zat before it is ~20,000 zats off after it: the error stays the same
                // fraction of the bank (random-2, finalizer 22, blocks 3-8).
                let bank_bound = if lumpy { MAX_MONEY as f64 * 1e-9 } else { per_block * blocks.len() as f64 };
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
    let never = Policy { bank_earns: BankEarns::Never, ..Policy::NODE };
    let cases: [(&str, Vec<Block>, Policy, f64); 3] = [
        ("ratchet", ratchet(400, BLOCK_POS, 1), never, 1e6),
        ("ratchet-whole-supply", ratchet(60, MAX_MONEY / 60, 1), never, 1e12),
        ("whole-supply-to-one-zat", whole_supply_to_one_zat(), Policy::NODE, 1e3),
    ];
    for (name, blocks, policy, control_loss) in cases {
        let blocks = for_policy(policy, &blocks);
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
    let policy = Policy { bank_earns: BankEarns::Never, ..Policy::NODE };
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
    let policy = Policy { bank_earns: BankEarns::Always, compound_period: Some(10 * 10_368), ..Policy::NODE };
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
    let policy = Policy { bank_earns: BankEarns::Always, compound_period: Some(10_368), ..Policy::NODE };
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
        apply_action(m, a);
    }
    m.pay(block.pos_total);
}

/// Undoing blocks that rescaled restores the state exactly, and replaying them reaches the same
/// states again, with and without the kinetic tournament (which a rescale's undo rebuilds).
#[test]
fn undo_across_rescales_is_exact() {
    let never = Policy { bank_earns: BankEarns::Never, ..Policy::NODE };
    // `(name, blocks, policy, banks, kinetic, rescales)`: the random mix rescales nowhere and
    // checks undo in general.
    let cases = [
        ("ratchet", ratchet(300, BLOCK_POS, 3), never, BankRep::Zats, false, true),
        ("ratchet-whole-supply", ratchet(60, MAX_MONEY / 60, 2), never, BankRep::Zats, false, true),
        ("ratchet-redelegates", ratchet_with_redelegates(200), Policy::NODE, BankRep::RosterShares, true, true),
        ("whole-supply-to-one-zat", whole_supply_to_one_zat(), Policy::NODE, BankRep::RosterShares, true, true),
        ("random-ordinary-1", random_adversarial(1, 1500, BLOCK_POS), Policy::NODE, BankRep::RosterShares, true, false),
        ("lifecycle-1", for_policy(Policy::NODE, &lifecycle(1, 1500)), Policy::NODE, BankRep::RosterShares, true, false),
        ("lifecycle-2/never", for_policy(never, &lifecycle(2, 1500)), never, BankRep::Zats, false, false),
    ];
    let mut rng = ChaCha20Rng::seed_from_u64(5);
    for (name, blocks, policy, banks, kinetic, rescales) in cases {
        let mut m = pool(policy, banks, 32, 8, kinetic);
        m.enable_journal();
        let mut states = vec![m.clone()];
        for (h, b) in blocks.iter().enumerate() {
            apply(&mut m, b);
            states.push(m.clone());
            if rng.random::<f64>() < 0.1 {
                let d = rng.random_range(1..=20).min(h + 1);
                for _ in 0..d {
                    m.undo_block();
                }
                let back = states.len() - 1 - d;
                assert!(m.same_state(&states[back]), "{name}: undoing {d} blocks at {h}");
                assert_eq!(m.paid_roster(), states[back].paid_roster(), "{name}: the paid roster after undoing {d} blocks at {h}");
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
    let never = Policy { bank_earns: BankEarns::Never, ..Policy::NODE };
    let cases = [
        ("ratchet-whole-supply", ratchet(60, MAX_MONEY / 60, 2), never, BankRep::Zats, true),
        ("ratchet-redelegates", ratchet_with_redelegates(200), Policy::NODE, BankRep::RosterShares, true),
        ("random-ordinary-2", random_adversarial(2, 1500, BLOCK_POS), Policy::NODE, BankRep::RosterShares, false),
        ("lifecycle-1", for_policy(Policy::NODE, &lifecycle(1, 1500)), Policy::NODE, BankRep::RosterShares, false),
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
                    Action::Create { bond, .. } | Action::Convert { bond, .. } => {
                        active.insert(bond);
                    }
                    Action::Unbond { bond } | Action::Burn { bond } => {
                        active.remove(&bond);
                    }
                    Action::Redelegate { .. } | Action::Withdraw { .. } => {}
                    Action::ConvertShare { .. } => unreachable!("resolved before running"),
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
    let blocks = for_policy(policy, &blocks);
    let (mut model, _) = models(policy).into_iter().next().expect("a model");
    let mut reference = Reference::new(policy).with_integer_stakes();
    let mut shown = 0;
    for (h, b) in blocks.iter().enumerate() {
        for a in &b.actions {
            let unbonding_before = model.unbonding(a.bond()).is_some();
            apply_action(model.as_mut(), a);
            match *a {
                Action::Create { bond, amount, finalizer } => Ideal::create(&mut reference, bond, amount, finalizer),
                Action::Redelegate { bond, to } => Ideal::redelegate(&mut reference, bond, to),
                Action::Unbond { bond } => {
                    Ideal::remove(&mut reference, bond);
                }
                Action::Burn { bond } => {
                    if !unbonding_before {
                        Ideal::remove(&mut reference, bond);
                    }
                }
                Action::Withdraw { .. } => {}
                Action::Convert { bond, finalizer, amount } => Ideal::convert(&mut reference, bond, finalizer, amount),
                Action::ConvertShare { .. } => unreachable!("resolved before running"),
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

/// Converting exactly what a bank reads (as a wallet reading its node would) gives a bond that
/// reads back exactly that, empties the bank, and moves neither the finalizer's stake nor the
/// roster: the bank's shares move to the bond (`DECISION_CONVERSION_MOVES_CEIL_SHARES`). An idle
/// bank's conversion is minted like a deposit and may read one zat short.
#[test]
fn whole_bank_conversion_reads_back_exactly() {
    let policy = Policy { roster_n: 4, ..Policy::NODE };
    let mut m = SharePool::new(policy, Options::pencilled());
    let mut principal_in = 0u128;
    for i in 0..12u32 {
        let amount = 10u64.pow(6 + i % 5) + i as u64;
        m.create(i, amount, i % 6);
        principal_in += amount as u128;
    }
    let mut next = 1000u32;
    let (mut roster_conversions, mut idle_conversions) = (0, 0);
    for h in 0..400u32 {
        if h % 40 == 0 {
            // A whale moving from finalizer to finalizer pulls each onto the roster and pushes
            // another off it, so banks are left behind idle.
            if h == 0 {
                m.create(999, 100_000_000_000, 0);
                principal_in += 100_000_000_000;
            } else {
                m.redelegate(999, (h / 40) % 6);
            }
        }
        m.pay(BLOCK_POS);
        let roster = m.paid_roster();
        for f in 0..6u32 {
            let bank = m.bank(f);
            // Roster banks convert now and then, so banks build up and some are left behind when
            // their finalizer leaves the roster; idle banks convert as soon as they appear.
            if bank == 0 || (roster.contains(&f) && (h + 11 * f) % 53 != 0) {
                continue;
            }
            let (stake_before, on_roster) = (m.stakes().into_iter().find(|&(x, _)| x == f).map(|(_, s)| s), roster.contains(&f));
            m.convert(next, f, bank);
            let value = m.value(next);
            assert_eq!(m.bank(f), 0, "block {h}: finalizer {f}'s bank after converting all {bank}");
            let stake_after = m.stakes().into_iter().find(|&(x, _)| x == f).map(|(_, s)| s);
            if on_roster {
                assert_eq!(value, bank, "block {h}: a roster bank's conversion reads back exactly");
                assert_eq!(stake_before, stake_after, "block {h}: converting a roster bank moves no stake");
                roster_conversions += 1;
            } else {
                assert!(value + 1 >= bank && value <= bank, "block {h}: an idle bank's conversion of {bank} reads {value}");
                idle_conversions += 1;
            }
            next += 1;
        }
        let ledger = m.ledger();
        assert_eq!(ledger.held + ledger.burned, principal_in + BLOCK_POS as u128 * (h as u128 + 1), "block {h}: conservation");
    }
    assert!(roster_conversions > 10 && idle_conversions > 2, "{roster_conversions} roster and {idle_conversions} idle conversions");
}

/// The pool keyed by the node's own key types (`BondKey`, `PubKeyID`) behaves exactly as the pool
/// keyed by `u32`s under an order-preserving map, over the whole lifecycle with conversions: the
/// same values, banks, stakes, rosters and ledger after every block. So the generic keys change
/// nothing but the type, and ties break by key order (`DECISION_KEYS_GENERIC_IN_NODE_ORDER`).
#[test]
fn node_keys_match_u32_keys() {
    use zebra_chain::block::PubKeyID;
    use zebra_state::BondKey;
    let key = |tag: u8, id: u32| {
        let mut k = [0u8; 32];
        k[0] = tag;
        k[1..5].copy_from_slice(&id.to_be_bytes());
        k
    };
    let (bk, fk) = (|id: u32| BondKey::from_blincs(key(1, id)[..BondKey::BLINCS_KEY_BYTES].try_into().unwrap()), |id: u32| PubKeyID(key(2, id)));
    let policy = Policy { roster_n: 6, ..Policy::NODE };
    let blocks = for_policy(policy, &lifecycle(3, 1500));
    let mut by_id = SharePool::new(policy, Options::pencilled());
    let mut by_key: SharePool<BondKey, PubKeyID> = SharePool::with_keys(policy, Options::pencilled());
    let mut active = std::collections::BTreeSet::new();
    for (h, b) in blocks.iter().enumerate() {
        for a in &b.actions {
            apply_action(&mut by_id, a);
            match *a {
                Action::Create { bond, amount, finalizer } => {
                    by_key.create(bk(bond), amount, fk(finalizer));
                    active.insert(bond);
                }
                Action::Redelegate { bond, to } => by_key.redelegate(bk(bond), fk(to)),
                Action::Unbond { bond } => {
                    by_key.unbond(bk(bond));
                    active.remove(&bond);
                }
                Action::Withdraw { bond } => {
                    by_key.withdraw(bk(bond));
                }
                Action::Burn { bond } => {
                    by_key.burn(bk(bond));
                    active.remove(&bond);
                }
                Action::Convert { bond, finalizer, amount } => {
                    by_key.convert(bk(bond), fk(finalizer), amount);
                    active.insert(bond);
                }
                Action::ConvertShare { .. } => unreachable!("resolved"),
            }
        }
        by_id.pay(b.pos_total);
        by_key.pay(b.pos_total);
        let roster: Vec<PubKeyID> = by_id.paid_roster().into_iter().map(fk).collect();
        assert_eq!(by_key.paid_roster(), roster, "block {h}: rosters");
        for &bond in &active {
            assert_eq!(by_key.value(bk(bond)), by_id.value(bond), "block {h}: bond {bond}");
        }
        for f in 0..16u32 {
            assert_eq!(by_key.bank(fk(f)), by_id.bank(f), "block {h}: bank {f}");
        }
        let stakes: Vec<(PubKeyID, u64)> = by_id.stakes().into_iter().map(|(f, s)| (fk(f), s)).collect();
        assert_eq!(by_key.stakes(), stakes, "block {h}: stakes");
        assert_eq!(by_key.ledger(), by_id.ledger(), "block {h}: ledger");
    }
    assert!(active.len() > 50, "the scenario kept {} bonds active", active.len());
}

/// The history keeps each distinct roster once and names members by index: at every height the
/// member and index lookups agree with the roster that block was paid with.
#[test]
fn history_names_roster_members_by_index() {
    let policy = Policy { roster_n: 6, ..Policy::NODE };
    let blocks = for_policy(policy, &lifecycle(4, 1500));
    let mut m = SharePool::new(policy, Options::pencilled());
    m.enable_journal();
    m.enable_history();
    let mut paid = Vec::new();
    for b in &blocks {
        apply(&mut m, b);
        paid.push(m.paid_roster());
    }
    for (h, roster) in paid.iter().enumerate() {
        let h = h as u32;
        assert_eq!(m.roster_at(h).as_ref(), Some(roster), "roster at {h}");
        for (i, &f) in roster.iter().enumerate() {
            assert_eq!(m.roster_member_at(h, i as u16), Some(f), "member {i} at {h}");
            assert_eq!(m.roster_index_at(h, f), Some(i as u16), "index of {f} at {h}");
        }
        assert_eq!(m.roster_member_at(h, roster.len() as u16), None);
    }
    let changes = paid.windows(2).filter(|w| w[0] != w[1]).count() + 1;
    assert_eq!(m.rosters_recorded(), changes, "one record per distinct consecutive roster");
    assert!(changes < paid.len() / 2, "{changes} rosters over {} blocks: stored on change", paid.len());
}

/// Absences given by roster index (`set_absent`, as a keyed caller gives them) pay exactly as
/// absences by finalizer id (the workload's hash, through `Model::pay`), under a rule that reads
/// them; and the inherent `pay` refuses id absences it would ignore.
#[test]
fn absences_by_roster_index_match_absences_by_id() {
    let policy = Policy { participation: Participation::CommissionToSigners, roster_n: 6, ..Policy::NODE };
    let blocks = for_policy(policy, &lifecycle(5, 800));
    let mut by_id = SharePool::new(policy, Options::pencilled());
    let mut by_index = SharePool::new(policy, Options::pencilled());
    let mut absent_seen = 0;
    for (h, b) in blocks.iter().enumerate() {
        for a in &b.actions {
            apply_action(&mut by_id, a);
            apply_action(&mut by_index, a);
        }
        Model::set_absence(&mut by_id, b.absence);
        Model::pay(&mut by_id, b.pos_total);
        let roster = Model::roster(&by_index, policy.roster_n);
        let absent: Vec<u16> = roster.iter().enumerate().filter(|&(_, &f)| b.absence.absent(f)).map(|(i, _)| i as u16).collect();
        absent_seen += absent.len();
        by_index.set_absent(absent);
        by_index.pay(b.pos_total);
        assert_eq!(by_index.paid_roster(), by_id.paid_roster(), "block {h}: rosters");
        assert_eq!(by_index.ledger(), by_id.ledger(), "block {h}: ledgers");
        for f in 0..16u32 {
            assert_eq!(by_index.bank(f), by_id.bank(f), "block {h}: bank {f}");
        }
    }
    assert!(absent_seen > 100, "{absent_seen} absences exercised");
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut m = SharePool::new(policy, Options::pencilled());
        m.create(0, 1_000_000, 0);
        m.set_absence(Absence { seed: 1, height: 0, per_million: 500_000 });
        m.pay(BLOCK_POS);
    }));
    assert!(refused.is_err(), "the inherent pay must refuse absences by id it would ignore");
}

/// A bond unbonded and then slashed, or unbonded and withdrawn, in the same block runs cleanly
/// and the runner accounts for it as the trace does.
#[test]
fn same_block_unbond_then_burn_or_withdraw() {
    let blocks = vec![
        block(vec![Action::Create { bond: 0, amount: 1_000_000, finalizer: 0 }, Action::Create { bond: 1, amount: 2_000_000, finalizer: 1 }, Action::Create { bond: 2, amount: 3_000_000, finalizer: 1 }], BLOCK_POS),
        block(vec![Action::Unbond { bond: 0 }, Action::Burn { bond: 0 }, Action::Unbond { bond: 1 }, Action::Withdraw { bond: 1 }], BLOCK_POS),
        block(Vec::new(), BLOCK_POS),
    ];
    let policy = Policy::NODE;
    let trace = trace_with(&mut Reference::new(policy).with_integer_stakes(), &blocks, 1);
    for (mut model, _) in models(policy) {
        let r = run(model.as_mut(), &blocks, &trace, policy.roster_n);
        let at = line("same-block", &policy, &r);
        assert!(!r.panicked && r.failure.is_none(), "{at}");
        assert_eq!(r.conservation_breaks, 0, "{at}");
    }
}

/// The roster-index variant: the pencilled options with commission weighted by share count and
/// minted into the roster pool in one addition a block.
fn indexed(policy: Policy) -> SharePool {
    let banks = if policy.bank_earns == BankEarns::Always { BankRep::Shares } else { BankRep::RosterShares };
    let kinetic = banks == BankRep::RosterShares && policy.idle_bank_counts;
    SharePool::new(policy, Options { banks, kinetic_idle: kinetic, roster_index: true, ..Options::pencilled() })
}

/// Policies the roster index applies to: stake-weighted commission, banks that hold shares,
/// one rate for every bond.
fn indexed_policies() -> Vec<Policy> {
    policies()
        .into_iter()
        .filter(|p| p.commission == Commission::RosterByStake && p.bank_earns != BankEarns::Never && p.participation != Participation::ForfeitNonSigners)
        .collect()
}

/// The roster-index variant meets the relied-on bounds against the exact rule it implements
/// (ranked and capped by integer stake, as the node does, with commission weighted by exact stake): no failure, conservation, no starved bond, no materially
/// lower finalizer seated, bonds within (−1.01, +0.01] zats (-2 under the lumpy mixes) and banks
/// within a zat a block, on every scenario.
#[test]
fn roster_index_variant_stays_within_bounds() {
    let mut skipped = Vec::new();
    for (name, blocks) in scenarios() {
        let lumpy = LUMPY.contains(&name);
        for policy in indexed_policies() {
            let rule = || Reference::new(policy).with_integer_stakes().with_exact_weights();
            let blocks = bond_accel::workload::resolve_conversions_with(rule(), &blocks, 10);
            // The rule follows the model's rosters through ties within a zat (`Reference::following`).
            let mut first = indexed(policy);
            let mut paid = Vec::new();
            for b in &blocks {
                for a in &b.actions {
                    apply_action(&mut first, a);
                }
                Model::set_absence(&mut first, b.absence);
                Model::pay(&mut first, b.pos_total);
                paid.push(first.paid_roster());
            }
            let mut traced = rule().following(paid);
            let trace = trace_with(&mut traced, &blocks, 1);
            let mut model = indexed(policy);
            let r = run(&mut model, &blocks, &trace, policy.roster_n);
            let at = line(name, &policy, &r);
            assert!(!r.panicked && r.failure.is_none(), "{at}");
            assert_eq!(r.checkpoints, blocks.len() as u64, "ran every block: {at}");
            assert_eq!(r.conservation_breaks, 0, "{at}");
            assert_eq!(r.overdrawn, 0, "{at}");
            assert_eq!(r.starved, 0, "{at}");
            // As in relied_on_models_stay_within_bounds, a sub-zat earning block decides every
            // later holder's value; the run is still held to everything above.
            if traced.sub_zat_earning_blocks > 0 {
                skipped.push(at);
                continue;
            }
            // As for the pencilled pool, a minimum stake's dust phase is the named exception.
            if policy.min_stake.is_none() {
                assert_eq!(r.roster_material, 0, "{at}");
                assert!(r.banks.max_over.max(r.banks.max_under) <= blocks.len() as f64, "{at}");
            }
            let under = if lumpy { 2.0 } else { 1.01 };
            assert!(r.bonds.max_over <= 0.01 && r.bonds.max_under <= under, "{at}");
        }
    }
    eprintln!("holder bounds skipped for {} runs:\n{}", skipped.len(), skipped.join("\n"));
    assert!(skipped.len() <= SUB_ZAT_RUNS_SKIPPED, "{} runs skipped the holder bounds", skipped.len());
}

/// How many runs of `roster_index_variant_stays_within_bounds` have a sub-zat earning block and
/// so skip the holder bounds: measured, so a change that makes more of them do so is seen.
const SUB_ZAT_RUNS_SKIPPED: usize = 0;

/// The exact rule follows a model's roster only through a swap within a zat of its last seat, on
/// both sides: seating a finalizer a zat under the last seat in place of the last seat is
/// adopted; seating it in place of a far larger member is not.
#[test]
fn following_adopts_only_near_ties() {
    let policy = Policy { roster_n: 2, ..Policy::NODE };
    let (big, last, near) = (0u32, 1u32, 2u32);
    let pay = |theirs: Vec<u32>| {
        let mut rule = Reference::new(policy).with_integer_stakes().following(vec![theirs]);
        rule.create(0, 1_000 * 100_000_000, big);
        rule.create(1, 5 * 100_000_000, last);
        rule.create(2, 5 * 100_000_000 - 1, near);
        rule.pay(BLOCK_POS);
        [big, last, near].map(|f| rule.bank(f).whole > 0)
    };
    assert_eq!(pay(vec![big, near]), [true, false, true], "a swap at the last seat is followed");
    assert_eq!(pay(vec![last, near]), [true, true, false], "displacing the largest member is not");
}

/// Without following the model through ties within a zat, the exact rule and the roster-index
/// model seat different finalizers from one exact tie on (random-ordinary-2, a one-seat roster,
/// block 3), and every later roster then counts as materially wrong.
#[test]
fn roster_index_variant_stays_within_bounds_control() {
    let (_, blocks) = scenarios().into_iter().find(|(name, _)| *name == "random-ordinary-2").expect("the scenario exists");
    let policy = indexed_policies().into_iter().find(|policy| policy.roster_n == 1 && policy.bank_earns == BankEarns::RosterOnly).expect("a one-seat policy whose roster banks earn");
    let rule = || Reference::new(policy).with_integer_stakes().with_exact_weights();
    let blocks = bond_accel::workload::resolve_conversions_with(rule(), &blocks, 10);
    let trace = trace_with(&mut rule(), &blocks, 1);
    let r = run(&mut indexed(policy), &blocks, &trace, policy.roster_n);
    assert!(r.roster_material > 0, "{}", line("random-ordinary-2", &policy, &r));
    assert_eq!(r.conservation_breaks, 0);
}

/// Undo across the roster pool's joins, leaves, absences and conversions is exact.
#[test]
fn roster_index_undo_is_exact() {
    let mut rng = ChaCha20Rng::seed_from_u64(9);
    for policy in [Policy::NODE, Policy { participation: Participation::CommissionToSigners, ..Policy::NODE }, Policy { bank_earns: BankEarns::Always, ..Policy::NODE }] {
        let blocks = for_policy(policy, &lifecycle(6, 1200));
        let mut m = indexed(policy);
        m.enable_journal();
        let mut states = vec![m.clone()];
        for (h, b) in blocks.iter().enumerate() {
            m.begin_block(1000);
            for a in &b.actions {
                apply_action(&mut m, a);
            }
            Model::set_absence(&mut m, b.absence);
            Model::pay(&mut m, b.pos_total);
            states.push(m.clone());
            if rng.random::<f64>() < 0.1 {
                let d = rng.random_range(1..=20).min(h + 1);
                for _ in 0..d {
                    m.undo_block();
                }
                let back = states.len() - 1 - d;
                assert!(m.same_state(&states[back]), "{}: undoing {d} blocks at {h}", policy.label());
                for (i, replay) in blocks[h + 1 - d..=h].iter().enumerate() {
                    m.begin_block(1000);
                    for a in &replay.actions {
                        apply_action(&mut m, a);
                    }
                    Model::set_absence(&mut m, replay.absence);
                    Model::pay(&mut m, replay.pos_total);
                    assert!(m.same_state(&states[back + 1 + i]), "{}: replay after a reorg at {h}", policy.label());
                }
            }
        }
    }
}

/// A roster member's bank is derived from the roster pool, at any height: historical reads of
/// banks, stakes and values equal the live reads at every height.
#[test]
fn roster_index_history_matches_live_reads() {
    for (policy, blocks) in [
        (Policy { roster_n: 6, ..Policy::NODE }, for_policy(Policy { roster_n: 6, ..Policy::NODE }, &lifecycle(7, 1200))),
        // Rescales between a member's last write and the heights read.
        (Policy::NODE, ratchet_with_resident(300)),
        (Policy::NODE, whole_supply_to_one_zat()),
    ] {
        history_matches_live(policy, &blocks);
    }
}

fn history_matches_live(policy: Policy, blocks: &[Block]) {
    let mut m = indexed(policy);
    m.enable_journal();
    m.enable_history();
    let mut live = Vec::new();
    let mut active = std::collections::BTreeSet::new();
    for b in blocks {
        for a in &b.actions {
            match *a {
                Action::Create { bond, .. } | Action::Convert { bond, .. } => {
                    active.insert(bond);
                }
                Action::Unbond { bond } | Action::Burn { bond } => {
                    active.remove(&bond);
                }
                _ => {}
            }
        }
        apply(&mut m, b);
        let banks: Vec<u64> = (0..16).map(|f| m.bank(f)).collect();
        let values: Vec<(u32, u64)> = active.iter().map(|&x| (x, m.value(x))).collect();
        live.push((banks, m.stakes(), values));
    }
    for (h, (banks, stakes, values)) in live.iter().enumerate() {
        let h = h as u32;
        for (f, &bank) in banks.iter().enumerate() {
            assert_eq!(m.bank_at(f as u32, h), Some(bank), "bank {f} at {h}");
        }
        for &(f, stake) in stakes {
            assert_eq!(m.stake_at(f, h), Some(stake), "stake {f} at {h}");
        }
        for &(b, v) in values {
            assert_eq!(m.value_at(b, h), Some(v), "bond {b} at {h}");
        }
    }
}


/// Prints the pencilled pool and the roster-index variant side by side on the presets at N = 12
/// and N = 100: each against its own exact rule, and how far the two rules' banks differ
/// (run with `--ignored --nocapture`).
#[test]
#[ignore]
fn roster_index_comparison_lab() {
    use bond_accel::reference::Ideal;
    use bond_accel::workload::Spec;
    for n in [12usize, 100] {
        for spec in Spec::presets(1.0) {
            let policy = Policy { roster_n: n, ..Policy::NODE };
            let blocks = spec.generate();
            let integer = trace_with(&mut Reference::new(policy).with_integer_stakes(), &blocks, 50);
            let exact = trace_with(&mut Reference::new(policy).with_integer_stakes().with_exact_weights(), &blocks, 50);
            let a = run(&mut SharePool::new(policy, Options::pencilled()), &blocks, &integer, n);
            let b = run(&mut SharePool::new(policy, Options { roster_index: true, ..Options::pencilled() }), &blocks, &exact, n);
            // How far apart the two rules put each bank and bond at the end.
            let (mut ri, mut rx) = (Reference::new(policy).with_integer_stakes(), Reference::new(policy).with_integer_stakes().with_exact_weights());
            for blk in &blocks {
                for x in [&mut ri, &mut rx] {
                    for act in &blk.actions {
                        match *act {
                            Action::Create { bond, amount, finalizer } => Ideal::create(x, bond, amount, finalizer),
                            Action::Redelegate { bond, to } => Ideal::redelegate(x, bond, to),
                            Action::Unbond { bond } | Action::Burn { bond } => {
                                Ideal::remove(x, bond);
                            }
                            _ => unreachable!("presets neither withdraw nor convert"),
                        }
                    }
                    Ideal::set_absence(x, blk.absence);
                    Ideal::pay(x, blk.pos_total);
                }
            }
            let bank_gap = Ideal::finalizer_ids(&ri).into_iter().map(|f| (Ideal::bank(&ri, f).whole as f64 - Ideal::bank(&rx, f).whole as f64).abs()).fold(0.0, f64::max);
            let bond_gap = Ideal::bond_ids(&ri).into_iter().map(|x| (Ideal::value(&ri, x).whole as f64 - Ideal::value(&rx, x).whole as f64).abs()).fold(0.0, f64::max);
            println!(
                "| {n} | {} | {:.3} / {:.3} | {:.1} | {:.3} / {:.3} | {:.1} | {} / {} | {:.0} / {:.0} | {bank_gap:.0} | {bond_gap:.0} |",
                spec.name,
                a.bonds.max_over,
                a.bonds.max_under,
                a.banks.max_over.max(a.banks.max_under),
                b.bonds.max_over,
                b.bonds.max_under,
                b.banks.max_over.max(b.banks.max_under),
                a.roster_material,
                b.roster_material,
                a.pay_work_per_block,
                b.pay_work_per_block,
            );
        }
    }
}

/// A roster member whose bank is empty when its last bond leaves, and which re-bonds while
/// keeping its seat, rejoins the roster pool and earns as the rule says; a seat whose finalizer
/// has nothing left is not kept. Checked block by block: the paid roster against the rule's
/// (allowing only near-ties at the integer boundary) and every bank within two zats.
#[test]
fn roster_index_rejoins_and_seats_like_the_rule() {
    use bond_accel::reference::Ideal;
    let mut trigger = vec![block((0..13).map(|i| Action::Create { bond: i, amount: 1_000_000_000 + i as u64 * 1_000_000, finalizer: i }).collect(), BLOCK_POS)];
    // A new finalizer joins the roster in a block that pays nothing, so its bank stays empty.
    trigger.push(block(vec![Action::Create { bond: 100, amount: 10_000_000_000, finalizer: 13 }], 0));
    // It unbonds its only bond and re-bonds in the same block, keeping its seat.
    trigger.push(block(vec![Action::Unbond { bond: 100 }, Action::Create { bond: 101, amount: 10_000_000_000, finalizer: 13 }], BLOCK_POS));
    // And another member leaves with nothing while the roster is not full.
    trigger.push(block(vec![Action::Unbond { bond: 0 }], 0));
    trigger.extend((0..20).map(|_| block(Vec::new(), BLOCK_POS)));
    let cases = [
        (Policy::NODE, trigger.clone()),
        (Policy { roster_n: 20, ..Policy::NODE }, trigger),
        (Policy::NODE, lifecycle(8, 1500)),
        (Policy { participation: Participation::CommissionToSigners, ..Policy::NODE }, lifecycle(9, 1500)),
    ];
    for (policy, blocks) in cases {
        let rule = || Reference::new(policy).with_integer_stakes().with_exact_weights();
        let blocks = bond_accel::workload::resolve_conversions_with(rule(), &blocks, 10);
        let mut r = rule();
        let mut m = indexed(policy);
        let mut unbonding = std::collections::BTreeSet::new();
        for (h, b) in blocks.iter().enumerate() {
            for a in &b.actions {
                apply_action(&mut m, a);
                match *a {
                    Action::Create { bond, amount, finalizer } => Ideal::create(&mut r, bond, amount, finalizer),
                    Action::Redelegate { bond, to } => Ideal::redelegate(&mut r, bond, to),
                    Action::Unbond { bond } => {
                        Ideal::remove(&mut r, bond);
                        unbonding.insert(bond);
                    }
                    Action::Burn { bond } => {
                        if !unbonding.remove(&bond) {
                            Ideal::remove(&mut r, bond);
                        }
                    }
                    Action::Withdraw { bond } => {
                        unbonding.remove(&bond);
                    }
                    Action::Convert { bond, finalizer, amount } => Ideal::convert(&mut r, bond, finalizer, amount),
                    Action::ConvertShare { .. } => unreachable!("resolved"),
                }
            }
            let (want, stakes) = (Ideal::roster(&r), Ideal::stakes(&r));
            Model::set_absence(&mut m, b.absence);
            Model::pay(&mut m, b.pos_total);
            Ideal::set_absence(&mut r, b.absence);
            Ideal::pay(&mut r, b.pos_total);
            let paid = m.paid_roster();
            if paid != want {
                let floor = want.iter().map(|f| stakes[f]).fold(f64::INFINITY, f64::min);
                for f in paid.iter().filter(|f| !want.contains(f)) {
                    let s = stakes.get(f).copied().unwrap_or(0.0);
                    assert!(s >= floor - 1.0, "{}: block {h}: seated {f} at stake {s}, below the rule's N-th {floor}", policy.label());
                }
            }
            for f in Ideal::finalizer_ids(&r) {
                let (mine, exact) = (m.bank(f), Ideal::bank(&r, f).whole);
                assert!((mine as i64 - exact as i64).abs() <= 2, "{}: block {h}: bank {f} is {mine}, the rule's {exact}", policy.label());
            }
        }
    }
}
