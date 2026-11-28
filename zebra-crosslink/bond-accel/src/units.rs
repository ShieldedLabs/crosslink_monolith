//! Share counts with a unit exponent, for pools that rescale.
//!
//! A pool that multiplies every share count by `2^Δ` when its price leaves a band does it
//! lazily: it keeps a unit exponent `E`, and each holder keeps the `E` its count was written in.
//! A count moves to a later unit by a left shift, which is exact.

use std::cmp::Ordering;

/// `shares` written in unit `from`, re-expressed in unit `to` (a later, larger unit exponent).
/// Exact: a count only ever moves to a finer unit, and a holder's count in the current unit is
/// at most the pool's, which fits u128.
pub fn up(shares: u128, from: u64, to: u64) -> u128 {
    assert!(to >= from, "a count is never read in a unit older than the one it was written in");
    if shares == 0 {
        return 0;
    }
    u32::try_from(to - from)
        .ok()
        .and_then(|d| shares.checked_shl(d).filter(|x| x >> d == shares))
        .expect("a holder's shares in the current unit are at most the pool's, which fit u128")
}

/// A share count with its unit, ordered by what it is worth, `shares · 2^-unit`, whatever unit
/// it was written in: a rescale does not reorder an index of counts, so it need not touch it.
#[derive(Clone, Copy, Debug)]
pub struct Count {
    pub shares: u128,
    pub unit: u64,
}

impl Ord for Count {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.shares == 0, other.shares == 0) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            _ => {}
        }
        // Compare magnitudes `bits − unit` first; equal magnitudes shift into the same width.
        let mag = |c: &Count| (128 - c.shares.leading_zeros()) as i128 - c.unit as i128;
        match mag(self).cmp(&mag(other)) {
            Ordering::Equal => {
                let u = self.unit.max(other.unit);
                up(self.shares, self.unit, u).cmp(&up(other.shares, other.unit, u))
            }
            o => o,
        }
    }
}
impl PartialOrd for Count {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Count {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Count {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_order_by_worth_across_units() {
        let c = |shares, unit| Count { shares, unit };
        assert_eq!(c(1, 0), c(2, 1));
        assert_eq!(c(3 << 40, 47), c(3, 7));
        assert!(c(3, 0) > c(5, 1));
        assert!(c(3, 0) < c(7, 1));
        assert!(c(1, 0) > c(u128::MAX >> 1, 200));
        assert!(c(0, 0) < c(1, 1000));
        assert_eq!(c(0, 5), c(0, 9));
        // Exhaustive on small values: the order is worth, `shares / 2^unit`, compared exactly.
        for a in 0..64u128 {
            for ua in 0..5u64 {
                for b in 0..64u128 {
                    for ub in 0..5u64 {
                        let exact = (a << (8 - ua)).cmp(&(b << (8 - ub)));
                        assert_eq!(c(a, ua).cmp(&c(b, ub)), exact, "{a}/2^{ua} vs {b}/2^{ub}");
                    }
                }
            }
        }
    }
}
