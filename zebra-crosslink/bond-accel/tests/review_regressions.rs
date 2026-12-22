//! Regressions for findings of the 2026-11-28 review.

use bond_accel::f1::F1;
use bond_accel::kinetic::Kinetic;
use bond_accel::model::rank;
use bond_accel::share_pool::{BankRep, Options, SharePool};
use bond_accel::workload::ILLUSTRATIVE_POS_TOTAL;
use bond_accel::{BankEarns, Dust, Model, Policy};

/// Under today's rule the paid roster is the integer-stake ranking (ties to the larger key),
/// even when a finalizer outside the top lines ties the N-th stake.
#[test]
fn paid_roster_is_the_integer_stake_ranking() {
    let policy = Policy { roster_n: 1, ..Policy::NODE };
    for kinetic in [false, true] {
        for b in 21_833_330u64..21_833_340 {
            let opts = Options { commission_in_shares: true, kinetic_idle: kinetic, ..Options::new(40, Dust::Burn, BankRep::RosterShares) };
            let mut m = SharePool::new(policy, opts);
            m.create(0, 1_000_000, 10);
            m.pay(ILLUSTRATIVE_POS_TOTAL);
            m.create(1, b, 5);
            let by_integer = rank(m.stakes(), 1);
            assert_eq!(m.roster(1), by_integer, "kinetic={kinetic} b={b}: the model's reported roster");
            m.pay(ILLUSTRATIVE_POS_TOTAL);
            assert_eq!(m.paid_roster(), by_integer, "kinetic={kinetic} b={b}: the roster the block was paid with");
        }
    }
}

/// F1's accumulator overflowed u128 within a period when a tiny stake earned a full reward (at
/// 96 fractional bits, in about 228 blocks). With 72 it is bounded by the period's reward, so a
/// lone 1-zat earner runs a whole period without failure (`tests/torture.rs` runs it to the
/// money supply, and past it).
#[test]
fn f1_lone_dust_earner_does_not_overflow() {
    let policy = Policy { bank_earns: BankEarns::Always, compound_period: Some(10_368), ..Policy::NODE };
    let mut m = F1::new(policy);
    m.create(0, 1, 0);
    for _ in 0..10_368 {
        m.pay(ILLUSTRATIVE_POS_TOTAL);
    }
    assert_eq!(m.failure(), None, "a period of a lone 1-zat earner stays within ρ's bound");
}

/// The kinetic tournament's certificate heap stays proportional to the tree, however many
/// updates it sees.
#[test]
fn kinetic_heap_stays_bounded() {
    let mut k = Kinetic::new();
    let sh: u128 = 1 << 40;
    let mut t: u128 = 1 << 40;
    k.advance(t, sh);
    for i in 0..200_000u64 {
        let f = (i % 20) as u32;
        k.upsert(f, (i * 7919 % 4096) as u128, (i * 104_729) as u128 % (1 << 60));
        t += 1 << 20;
        k.advance(t, sh);
    }
    assert!(k.pending_events() < 4 * 2 * 32 + 64 + 64, "{} certificates pending for 20 lines", k.pending_events());
}
