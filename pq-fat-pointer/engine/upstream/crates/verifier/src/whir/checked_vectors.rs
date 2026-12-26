//! Vector operations for the checked WHIR controller.

use crate::field::E;

/// Matches the production flat basis helper. Its source is checked during extraction.
pub(super) fn claim_eq(left: &[E], right: &[E]) -> E {
    assert_eq!(left.len(), right.len());
    let mut result = E::ONE;
    let mut i = 0;
    while i < left.len() {
        result *= E::ONE + left[i] + right[i];
        i += 1;
    }
    result
}

pub(super) fn extend(xs: &mut Vec<E>, ys: &[E]) -> usize {
    let mut i = 0;
    while i < ys.len() {
        xs.push(ys[i]);
        i += 1;
    }
    xs.len()
}

pub(super) fn concat(xs: &[E], ys: &[E]) -> Vec<E> {
    let mut out = Vec::with_capacity(xs.len() + ys.len());
    extend(&mut out, xs);
    extend(&mut out, ys);
    out
}

pub(super) fn rotate(xs: &[E], lane: usize) -> Vec<E> {
    concat(&xs[lane..], &xs[..lane])
}

pub(super) fn suffix(xs: &[E], start: usize) -> &[E] {
    &xs[start..]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::field::random_e;
    use crate::multilinear::eq_eval;

    #[test]
    fn vectors_match_slice_operations_on_all_checked_dimensions() {
        let mut random = random_e(0x5148_29fc_d255_9131);
        let left: Vec<_> = (0..30).map(|_| random()).collect();
        let right: Vec<_> = (0..30).map(|_| random()).collect();
        for n in 0..=30 {
            for lane in 0..=n {
                let mut stored = left[..lane].to_vec();
                assert_eq!(extend(&mut stored, &right[lane..n]), n);
                let expected = [&left[..lane], &right[lane..n]].concat();
                assert_eq!(stored, expected);
                assert_eq!(concat(&left[..lane], &right[lane..n]), expected);
                assert_eq!(rotate(&left[..n], lane), [&left[lane..n], &left[..lane]].concat());
                let tail = suffix(&left[..n], lane);
                assert_eq!(tail, &left[lane..n]);
                assert_eq!(
                    claim_eq(tail, &right[lane..n]),
                    eq_eval(&left[lane..n], &right[lane..n])
                );
            }
        }
    }

    #[test]
    #[should_panic]
    fn ood_point_must_have_the_matching_length() {
        claim_eq(&[], &[E::ONE]);
    }
}
