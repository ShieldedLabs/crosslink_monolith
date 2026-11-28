//! What a fresh deposit reads back as, before any reward: today, one zat short.
//!
//! A mint rounds its shares down so the pool never owes more than it holds (as ERC-4626 vaults
//! do), and a read floors the claim to whole zats. Into a pool that already holds value, the
//! claim lands just under the principal, so a deposit reads, counts and unbonds one zat short:
//! a 1-zat bond reads 0 and carries no voting power or commission weight. The node's eager rule
//! returns the principal exactly. This test pins the behaviour so a change to the rounding rule
//! (for example a per-holder rounding credit) has to update it.

use bond_accel::share_pool::{BankRep, Options, SharePool};
use bond_accel::{Dust, Model, Policy};

#[test]
fn fresh_deposits_read_back_one_zat_short() {
    let opts = Options { commission_in_shares: true, total_frac_bits: 32, rescale_bits: 8, ..Options::new(40, Dust::Burn, BankRep::RosterShares) };
    let mut m = SharePool::new(Policy::FU1, opts);
    // Into an empty pool a mint is exact.
    m.create(0, 1_000_003, 0);
    assert_eq!(m.value(0), 1_000_003);
    m.pay(19_531_250);
    for (i, amount) in [1u64, 10, 100, 1000, 7, 123_457].into_iter().enumerate() {
        let b = 1 + i as u32;
        m.create(b, amount, 1);
        assert_eq!(m.value(b), amount - 1, "a deposit of {amount} reads back");
        assert_eq!(m.unbond(b), amount - 1, "a deposit of {amount} unbonds to");
    }
}
