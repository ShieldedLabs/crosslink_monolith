//! The checked v5 standalone opening uses the same transcript, row access,
//! field operations and delayed weights as the shared merge verifier.
use self::checked_claims::Claim as GluedClaim;
use super::checked::Reader;
use crate::field::{E, K};
use crate::hash::Digest;
use crate::transcript::{Transcript, sumcheck};
use crate::{VerifierError, require};

pub(super) struct Host<'a, 'b> {
    pub(super) transcript: &'a mut Transcript<'b>,
    pub(super) evaluate_basis: &'a dyn Fn(&[E]) -> E,
    pub(super) folds: Vec<E>,
    pub(super) glued: Vec<GluedClaim>,
}

#[path = "checked_claims.rs"]
mod checked_claims;
#[path = "checked_domain.rs"]
mod checked_domain;
#[path = "checked_reads.rs"]
mod checked_reads;
#[path = "checked_vectors.rs"]
mod checked_vectors;

#[cfg(test)]
fn lanes(first: bool, row: &[K]) -> Vec<E> {
    if first {
        row.iter().rev().map(|&word| E::from(word)).collect()
    } else {
        super::ext_row(row)
    }
}

impl super::checked_rows::Row for Host<'_, '_> {
    fn folded(first: bool, words: &[K], alphas: &[E]) -> E {
        super::checked_fold::folded(first, words, alphas)
    }
}

impl Reader for Host<'_, '_> {
    type Error = VerifierError;
    type Scalar = E;
    type Point = Vec<E>;
    type Root = Digest;
    type Indices = Vec<u64>;
    type Rows = Vec<Vec<K>>;

    fn sumcheck(&mut self, claim: E, count: usize, vars: usize) -> Result<(Vec<E>, E), VerifierError> {
        if count == 3 {
            checked_reads::quadratic(self.transcript, claim, vars)
        } else {
            sumcheck(self.transcript, claim, count, &vec![None; vars])
        }
    }
    fn extend(&mut self, xs: &Vec<E>) -> usize {
        checked_vectors::extend(&mut self.folds, xs)
    }
    fn next_digest(&mut self) -> Result<Digest, VerifierError> {
        self.transcript.next_digest()
    }
    fn samples(&mut self, n: usize) -> Vec<E> {
        self.transcript.samples(n)
    }
    fn next_scalar(&mut self) -> Result<E, VerifierError> {
        self.transcript.next_scalar()
    }
    fn next_scalars(&mut self, n: usize) -> Result<Vec<E>, VerifierError> {
        self.transcript.next_scalars(n)
    }
    fn grind_check(&mut self, bits: u32) -> Result<(), VerifierError> {
        self.transcript.grind_check(bits)
    }
    fn sample_queries(&mut self, depth: usize, count: usize) -> Vec<u64> {
        checked_reads::queries(self.transcript, depth, count)
    }
    fn sample(&mut self) -> E {
        self.transcript.sample()
    }
    fn powers(lambda: &E, qs: &Vec<u64>) -> Vec<E> {
        super::checked_rows::powers(*lambda, qs.len())
    }
    fn merkle(
        &mut self,
        root: Digest,
        depth: usize,
        qs: &Vec<u64>,
        row_words: usize,
        leaf_words: usize,
    ) -> Result<Vec<Vec<K>>, VerifierError> {
        self.transcript.merkle(root, depth, qs, row_words, leaf_words)
    }
    fn batch(first: bool, words: Vec<Vec<K>>, alphas: &Vec<E>, weights: &Vec<E>) -> E {
        super::checked_rows::batch::<Self>(first, &words, alphas, weights)
    }
    fn glue_ood(&mut self, scalar: E, start: usize, z: Vec<E>) {
        checked_claims::push_ood(&mut self.glued, scalar, start, z);
    }
    fn glue_queries(&mut self, scalar: E, start: usize, mu: usize, qs: Vec<u64>, weights: Vec<E>) {
        checked_claims::push_queries(&mut self.glued, scalar, start, mu, qs, weights);
    }
    fn check_rows(
        first: bool,
        mu: usize,
        residual: &Vec<E>,
        alphas: &Vec<E>,
        qs: Vec<u64>,
        words: Vec<Vec<K>>,
    ) -> Result<(), VerifierError> {
        require(
            super::checked_fold::check_rows(first, mu, residual, alphas, &qs, &words),
            VerifierError::WhirFinalQuery,
        )
    }
    fn full_point(&self, tail: &Vec<E>) -> Vec<E> {
        checked_vectors::concat(&self.folds, tail)
    }
    fn basis(&self, point: &Vec<E>, lane_folds: usize) -> E {
        (self.evaluate_basis)(&checked_vectors::rotate(point, lane_folds))
    }
    fn glue_count(&self) -> usize {
        checked_claims::count(&self.glued)
    }
    fn weight(&self, index: usize, point: &Vec<E>) -> (E, E) {
        checked_claims::weight(&self.glued, index, point)
    }
    fn eval(residual: &Vec<E>, tail: &Vec<E>) -> Result<E, VerifierError> {
        super::checked_fold::eval(residual, tail).ok_or(VerifierError::MultilinearSize)
    }
    fn add(a: &E, b: &E) -> E {
        *a + *b
    }
    fn mul(a: &E, b: &E) -> E {
        *a * *b
    }
    fn terminal(value: E, claim: E) -> Result<(), VerifierError> {
        require(value == claim, VerifierError::WhirTerminal)
    }
}

#[cfg(test)]
mod tests {
    use super::super::checked_rows;
    use super::*;
    use crate::field::{powers, random_e};

    #[test]
    fn checked_positions_match_shared_verifier() {
        for depth in 1..=63 {
            let batch = 192 / depth;
            for n in [0, 1, batch - 1, batch, batch + 1, 225, 226] {
                for cached in [false, true] {
                    let new = || {
                        let data = if cached { &[0; 24][..] } else { &[] };
                        let mut t = Transcript::new(data, Digest([7; 32]), Digest([13; 32]), !cached);
                        if cached {
                            t.grind_check(17).unwrap();
                        }
                        t
                    };
                    let (mut old, mut actual) = (new(), new());
                    let expected = super::super::sample_queries(&mut old, depth, n);
                    assert_eq!(checked_reads::queries(&mut actual, depth, n), expected);
                    assert_eq!(old.sample(), actual.sample());
                    assert_eq!(old.finish(), actual.finish());
                }
            }
        }
    }

    #[test]
    fn checked_rounds_match_shared_verifier_including_truncations() {
        let data: Vec<_> = (0..=48 * 6).map(|i| (37 * i + 29) as u8).collect();
        let claim = E::new(75, 0x67ab, u64::MAX);
        for n in 0..=6 {
            for end in 0..=data.len() {
                let new = || Transcript::new(&data[..end], Digest([7; 32]), Digest([13; 32]), true);
                let (mut old, mut actual) = (new(), new());
                let expected = sumcheck(&mut old, claim, 3, &vec![None; n]);
                assert_eq!(checked_reads::quadratic(&mut actual, claim, n), expected);
                assert_eq!(old.scalars_read(), actual.scalars_read());
                assert_eq!(old.sample(), actual.sample());
                assert_eq!(old.finish(), actual.finish());
            }
        }
    }

    #[test]
    fn checked_batch_matches_iterator_order() {
        let mut random = random_e(0xabcd39158ef30621);
        for (initial, width, folds) in [(true, 64, 6), (false, 48, 4)] {
            let alphas: Vec<_> = (0..folds).map(|_| random()).collect();
            for n in [0_usize, 1, 2, 14, 32, 56, 223, 225, 226] {
                let mut rows: Vec<Vec<_>> = (0..n).map(|_| (0..width).map(|_| K(random().c0)).collect()).collect();
                if n > 1 {
                    rows[1] = rows[0].clone();
                }
                if initial {
                    for row in &mut rows {
                        row[..15].fill(K::ZERO);
                    }
                }
                for t in [E::ZERO, E::ONE, random()] {
                    for count in [n.saturating_sub(1), n, n + 1] {
                        let weights = checked_rows::powers(t, count);
                        assert_eq!(weights, powers(t, count));
                        let expected: E = rows
                            .iter()
                            .zip(&weights)
                            .map(|(row, &w)| w * super::super::fold_row(lanes(initial, row), &alphas))
                            .sum();
                        assert_eq!(checked_rows::batch::<Host>(initial, &rows, &alphas, &weights), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn residual_matches_multilinear_and_size_checks() {
        let mut random = random_e(0x31909c11e73a813b);
        for n in [0_usize, 1, 2, 3, 4, 5, 6, 63, 64, 65] {
            let tail: Vec<_> = (0..n).map(|_| random()).collect();
            let size = 1usize << n.min(6);
            for width in [size - 1, size, size + 1] {
                let values: Vec<_> = (0..width).map(|_| random()).collect();
                assert_eq!(
                    Host::eval(&values, &tail),
                    crate::multilinear::multilinear_eval(&values, &tail),
                );
            }
        }
    }

    #[test]
    fn final_check_matches_subspace_oracle_in_order() {
        use super::super::{Subspace, novel_eval};
        let mut random = random_e(0x47c10335e21ceb21);
        for mu in 0..=5 {
            let domain = Subspace::new(mu);
            let coefficients: Vec<_> = (0..1 << mu).map(|_| random()).collect();
            let alphas: Vec<_> = (0..4).map(|_| random()).collect();
            let qs = vec![0, 0, 1, u64::MAX, random().c0, 3, 99];
            let mut rows: Vec<Vec<K>> = qs
                .iter()
                .map(|&q| {
                    let value = novel_eval(&coefficients, &domain.at(K(q)));
                    [K(value.c0), K(value.c1), K(value.c2)].repeat(16)
                })
                .collect();
            let check = |rs| Host::check_rows(false, mu, &coefficients, &alphas, qs.clone(), rs);
            assert_eq!(check(rows.clone()), Ok(()));
            for row in 0..rows.len() {
                for word in rows[row].iter_mut().step_by(3) {
                    word.0 ^= 1;
                }
                assert_eq!(check(rows.clone()), Err(VerifierError::WhirFinalQuery));
                for word in rows[row].iter_mut().step_by(3) {
                    word.0 ^= 1;
                }
            }
        }
    }

    #[test]
    fn checks_the_second_occurrence() {
        let zero = vec![E::ZERO; 4];
        let mut rows = vec![vec![K::ZERO; 48]; 2];
        let check = |rs| Host::check_rows(false, 2, &zero, &zero, vec![1, 1], rs);
        assert_eq!(check(rows.clone()), Ok(()));
        rows[1][0] = K::ONE;
        assert_eq!(check(rows), Err(VerifierError::WhirFinalQuery));
    }
}
