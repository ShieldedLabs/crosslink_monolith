//! Deferred weights of the checked standalone verifier. Store the exact
//! captured arguments for each of the two supported column shapes.
use super::{checked_domain, checked_vectors};
use crate::field::E;

enum Body {
    Ood(Vec<E>),
    Queries(usize, Vec<u64>, Vec<E>),
}

pub(crate) struct Claim {
    factor: E,
    start: usize,
    body: Body,
}

pub(super) fn push_ood(entries: &mut Vec<Claim>, factor: E, start: usize, z: Vec<E>) {
    entries.push(Claim {
        factor,
        start,
        body: Body::Ood(z),
    });
}

pub(super) fn push_queries(
    entries: &mut Vec<Claim>,
    factor: E,
    start: usize,
    mu: usize,
    queries: Vec<u64>,
    weights: Vec<E>,
) {
    entries.push(Claim {
        factor,
        start,
        body: Body::Queries(mu, queries, weights),
    });
}

pub(super) fn count(entries: &[Claim]) -> usize {
    entries.len()
}

fn invoke(claim: &Claim, point: &[E]) -> E {
    let tail = checked_vectors::suffix(point, claim.start);
    match &claim.body {
        Body::Ood(z) => checked_vectors::claim_eq(z, tail),
        Body::Queries(mu, qs, ws) => checked_domain::induced_weight(*mu, qs, ws, tail),
    }
}

pub(super) fn weight(entries: &[Claim], index: usize, point: &[E]) -> (E, E) {
    let claim = &entries[index];
    (claim.factor, invoke(claim, point))
}

#[cfg(test)]
mod tests {
    use super::super::super::induced_weight;
    use super::*;
    use crate::field::random_e;
    use crate::multilinear::eq_eval;

    #[test]
    fn typed_claims_preserve_capture_order_offsets_and_unequal_shapes() {
        let mut random = random_e(0xbcf5_8813_3d19_cc73);
        let point: Vec<_> = (0..30).map(|_| random()).collect();
        let mut entries = Vec::new();
        let mut values = Vec::new();
        for start in [0, 1, 6, 17, 29, 30] {
            let tail = &point[start..];
            let a = random();
            let z: Vec<_> = (0..tail.len()).map(|_| random()).collect();
            values.push((a, eq_eval(&z, tail)));
            push_ood(&mut entries, a, start, z);
            let b = random();
            let qs = vec![0, 11, 11, 0, 1];
            let ws: Vec<_> = (0..qs.len()).map(|_| random()).collect();
            values.push((b, induced_weight(tail.len(), &qs, &ws, tail)));
            push_queries(&mut entries, b, start, tail.len(), qs, ws);
            assert_eq!(count(&entries), values.len());
        }
        for i in (0..values.len()).rev() {
            assert_eq!(weight(&entries, i, &point), values[i]);
        }
    }
}
