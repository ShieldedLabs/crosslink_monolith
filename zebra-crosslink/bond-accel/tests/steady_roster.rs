//! With no bond actions, the node's pool pays every roster finalizer's stake the same rate (its
//! bonds and roster bank earn as shares, and commission is weighted by share count), and pays an
//! off-roster finalizer no more than that (its idle bank earns nothing). So the roster never
//! changes and no finalizer overtakes another by more than a zat's rounding.

use bond_accel::share_pool::{Options, SharePool};
use bond_accel::Policy;

const BLOCK_POS: u64 = 19_531_250;

/// 30 finalizers with distinct stakes and a 31st tied exactly with the largest, then three roster
/// members moved out so their banks go idle, then a 32nd entered a zat or two under the last
/// seat, then `steady` blocks with no actions. Returns the roster changes and the order
/// inversions larger than `slack` zats seen in the steady blocks; asserts the idle banks never
/// earn and that the near ties it set up are there.
fn steady(steady: u32, roster_index: bool, slack: u64, moved_at: Option<u32>) -> (u32, u32) {
    let policy = Policy { roster_n: 12, ..Policy::NODE };
    let options = Options { roster_index, ..Options::node() };
    let mut pool = SharePool::new(policy, options);
    for f in 0..30u32 {
        pool.create(f, (f as u64 + 1) * 100_000_000 + f as u64 * 12_345, f);
    }
    pool.create(30, 30 * 100_000_000 + 29 * 12_345, 30);
    for _ in 0..200 {
        pool.pay(BLOCK_POS);
    }
    // Three roster members lose their bonds to finalizers outside the roster, leaving their banks.
    for (from, to) in [(28u32, 0u32), (25, 1), (21, 2)] {
        pool.redelegate(from, to);
    }
    pool.pay(BLOCK_POS);
    let idle: Vec<(u32, u64)> = [28u32, 25, 21].map(|f| (f, pool.bank(f))).to_vec();
    assert!(idle.iter().all(|&(f, bank)| bank > 0 && !pool.paid_roster().contains(&f)), "{idle:?}");
    // One more finalizer enters just under the last seat.
    let last_seat = pool.paid_roster().into_iter().map(|f| pool.stakes().into_iter().find(|s| s.0 == f).unwrap().1).min().unwrap();
    // A zat under, so no tie break can seat it. It is measured before the next payout, after which
    // the last seat's commission, which an outsider does not earn, widens the gap every block.
    let roster = pool.paid_roster();
    pool.create(31, last_seat - 1, 31);
    let start: Vec<(u32, u64)> = pool.stakes();
    let stake = |f: u32| start.iter().find(|s| s.0 == f).unwrap().1;
    assert_eq!(stake(29), stake(30), "the exact tie");
    let (inside, outside): (Vec<&(u32, u64)>, Vec<&(u32, u64)>) = start.iter().partition(|s| roster.contains(&s.0));
    let gap = inside.iter().map(|s| s.1).min().unwrap() as i128 - outside.iter().map(|s| s.1).max().unwrap() as i128;
    assert!((1..=2).contains(&gap), "the best outsider is a zat or two under the last seat: {gap}");
    let (mut roster_changes, mut inversions) = (0, 0);
    for h in 0..steady {
        if moved_at == Some(h) {
            pool.redelegate(27, 3);
        }
        pool.pay(BLOCK_POS);
        if moved_at.is_none() {
            for &(f, bank) in &idle {
                assert_eq!(pool.bank(f), bank, "the idle bank of {f} earned");
            }
        }
        if pool.paid_roster() != roster {
            roster_changes += 1;
        }
        let now: std::collections::BTreeMap<u32, u64> = pool.stakes().into_iter().collect();
        for &(a, sa) in &start {
            for &(b, sb) in &start {
                if sa > sb + slack && now[&a] + slack < now[&b] {
                    inversions += 1;
                }
            }
        }
    }
    (roster_changes, inversions)
}

#[test]
fn roster_and_order_hold_with_no_actions() {
    assert_eq!(steady(20_000, true, 1, None), (0, 0));
}

#[test]
fn roster_and_order_hold_with_no_actions_integer_weights() {
    assert_eq!(steady(20_000, false, 1, None), (0, 0));
}

/// One bond moved halfway through is seen: the roster changes and the order inverts.
#[test]
fn roster_and_order_hold_with_no_actions_control() {
    let (roster_changes, inversions) = steady(2_000, true, 1, Some(1_000));
    assert!(roster_changes > 0 && inversions > 0, "{roster_changes} {inversions}");
}
