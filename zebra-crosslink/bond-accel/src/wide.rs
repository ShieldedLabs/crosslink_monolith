//! `floor(a * b / c)` with a u128 fast path and a wide fallback, counted so the survey can show
//! how often a representation needs more than 128 bits.

use num_bigint::BigUint;
use num_traits::ToPrimitive;

/// `floor(a * b / c)`. Takes the wide path, and counts it, only when `a * b` overflows u128.
pub fn mul_div(a: u128, b: u128, c: u128, wide_ops: &mut u64) -> u128 {
    checked_mul_div(a, b, c, wide_ops)
        .expect("a result above u128 means a pool holds more than u128 zats or shares, which the model's bounds rule out")
}

/// `ceil(a * b / c)`. Panics if the result does not fit u128.
pub fn mul_div_ceil(a: u128, b: u128, c: u128, wide_ops: &mut u64) -> u128 {
    assert!(c != 0, "callers divide by a pool's non-zero total or share count");
    match a.checked_mul(b) {
        Some(p) => p.div_ceil(c),
        None => {
            *wide_ops += 1;
            let c = BigUint::from(c);
            ((BigUint::from(a) * BigUint::from(b) + &c - 1u32) / c).to_u128().expect("the result is at most a pool's share count")
        }
    }
}

/// `floor(a * b / c)`, or `None` if it does not fit u128.
pub fn checked_mul_div(a: u128, b: u128, c: u128, wide_ops: &mut u64) -> Option<u128> {
    assert!(c != 0, "callers divide by a pool's non-zero total or share count");
    match a.checked_mul(b) {
        Some(p) => Some(p / c),
        None => {
            *wide_ops += 1;
            (BigUint::from(a) * BigUint::from(b) / BigUint::from(c)).to_u128()
        }
    }
}
