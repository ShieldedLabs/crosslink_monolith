//! Domain and column evaluation for the checked standalone verifier.
//! The shared merge verifier's Subspace and induced_weight stay independent.

use crate::field::{E, K};

fn sq(mut x: K, mut n: u32) -> K {
    while n != 0 {
        x = x.square();
        n -= 1;
    }
    x
}

/// K::inv's exact chain. The explicit loop above avoids a Range iterator
/// in the extracted call graph. This includes the zero input.
fn inverse(t1: K) -> K {
    let t2 = sq(t1, 1) * t1;
    let t3 = sq(t2, 1) * t1;
    let t6 = sq(t3, 3) * t3;
    let t12 = sq(t6, 6) * t6;
    let t24 = sq(t12, 12) * t12;
    let t48 = sq(t24, 24) * t24;
    let t60 = sq(t48, 12) * t12;
    let t63 = sq(t60, 3) * t3;
    sq(t63, 1)
}

/// For each beta_i = 2^i, apply the previously computed W_j in order.
/// Keep the final root at i = mu, just as Subspace::new does.
fn normalizers(mu: usize) -> Vec<(K, K)> {
    assert!(mu < 64);
    let mut rows: Vec<(K, K)> = Vec::with_capacity(mu + 1);
    let mut i = 0;
    while i <= mu {
        let mut x = K(1 << i);
        let mut j = 0;
        while j < rows.len() {
            x = x.square() + rows[j].0 * x;
            j += 1;
        }
        rows.push((x, inverse(x)));
        i += 1;
    }
    rows
}

/// Fuse Subspace::at with the consuming zip, keeping the zip's shorter
/// length. The running product starts with this occurrence's own weight.
fn column(rows: &[(K, K)], mut acc: E, query: u64, point: &[E]) -> E {
    let mut x = K(query);
    let mut i = 0;
    while i < point.len() && i < rows.len() {
        let (root, inv) = rows[i];
        let value = x * inv;
        acc = acc * (E::ONE + point[i] * (K::ONE + value));
        x = x.square() + root * x;
        i += 1;
    }
    acc
}

pub(super) fn induced_weight(mu: usize, queries: &[u64], weights: &[E], point: &[E]) -> E {
    let rows = normalizers(mu);
    let mut total = E::ZERO;
    let mut i = 0;
    while i < queries.len() && i < weights.len() {
        total = total + column(&rows, weights[i], queries[i], point);
        i += 1;
    }
    total
}

#[cfg(test)]
mod tests {
    use super::super::super::{Subspace, induced_weight as oracle};
    use super::*;
    use crate::field::random_e;

    #[test]
    fn checked_normalizers_match_shared_roots_and_inverse() {
        for x in [0, 1, 2, 1 << 63, u64::MAX] {
            assert_eq!(inverse(K(x)), K(x).inv());
        }
        for mu in 0..64 {
            let subspace = Subspace::new(mu);
            let rows = normalizers(mu);
            assert_eq!(rows.len(), mu + 1);
            assert_eq!(
                rows,
                subspace.roots.into_iter().zip(subspace.inverses).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn checked_induced_matches_shared_including_repeated_and_truncated_zips() {
        let mut random = random_e(0x5148_29fc_d255_9131);
        let mut queries: Vec<_> = (0..226).map(|_| random().c0).collect();
        queries[..4].copy_from_slice(&[0, u64::MAX, 0, u64::MAX]);
        let weights: Vec<_> = (0..226).map(|_| random()).collect();
        let xs: Vec<_> = (0..65).map(|_| random()).collect();
        for mu in [0, 1, 5, 17, 25, 30, 63] {
            for len in [0, mu, mu + 1, mu + 2] {
                let point = &xs[..len];
                for (qn, wn) in [(0, 0), (0, 1), (3, 1), (4, 4), (7, 9), (226, 226)] {
                    let (qs, ws) = (&queries[..qn], &weights[..wn]);
                    assert_eq!(induced_weight(mu, qs, ws, point), oracle(mu, qs, ws, point));
                }
            }
        }
    }
}
