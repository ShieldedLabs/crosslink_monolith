//! Checked standalone controller. No recursive mode and no side channel for
//! supplying query answers. The host owns the transcript and the delayed weights.
use super::QUERY_GRINDING_BITS;

pub(super) trait Reader {
    type Error;
    type Scalar;
    type Point;
    type Root;
    type Indices;
    type Rows;

    fn sumcheck(
        &mut self,
        claim: Self::Scalar,
        count: usize,
        vars: usize,
    ) -> Result<(Self::Point, Self::Scalar), Self::Error>;
    fn extend(&mut self, xs: &Self::Point) -> usize;
    fn next_digest(&mut self) -> Result<Self::Root, Self::Error>;
    fn samples(&mut self, n: usize) -> Self::Point;
    fn next_scalar(&mut self) -> Result<Self::Scalar, Self::Error>;
    fn next_scalars(&mut self, n: usize) -> Result<Self::Point, Self::Error>;
    fn grind_check(&mut self, bits: u32) -> Result<(), Self::Error>;
    fn sample_queries(&mut self, depth: usize, count: usize) -> Self::Indices;
    fn sample(&mut self) -> Self::Scalar;
    fn powers(lambda: &Self::Scalar, qs: &Self::Indices) -> Self::Point;
    fn merkle(
        &mut self,
        root: Self::Root,
        depth: usize,
        qs: &Self::Indices,
        row_words: usize,
        leaf_words: usize,
    ) -> Result<Self::Rows, Self::Error>;
    fn batch(first: bool, words: Self::Rows, alphas: &Self::Point, weights: &Self::Point) -> Self::Scalar;
    fn glue_ood(&mut self, scalar: Self::Scalar, start: usize, z: Self::Point);
    fn glue_queries(&mut self, scalar: Self::Scalar, start: usize, mu: usize, qs: Self::Indices, weights: Self::Point);
    fn check_rows(
        first: bool,
        mu: usize,
        residual: &Self::Point,
        alphas: &Self::Point,
        qs: Self::Indices,
        words: Self::Rows,
    ) -> Result<(), Self::Error>;
    fn full_point(&self, tail: &Self::Point) -> Self::Point;
    fn basis(&self, point: &Self::Point, lane_folds: usize) -> Self::Scalar;
    fn glue_count(&self) -> usize;
    fn weight(&self, index: usize, point: &Self::Point) -> (Self::Scalar, Self::Scalar);
    fn eval(residual: &Self::Point, tail: &Self::Point) -> Result<Self::Scalar, Self::Error>;
    fn add(a: &Self::Scalar, b: &Self::Scalar) -> Self::Scalar;
    fn mul(a: &Self::Scalar, b: &Self::Scalar) -> Self::Scalar;
    fn terminal(value: Self::Scalar, claim: Self::Scalar) -> Result<(), Self::Error>;
}

macro_rules! read {
    ($call:expr) => {
        match $call {
            Ok(value) => value,
            Err(error) => return Err(error),
        }
    };
}

// Keep the order of both GLUE updates, including the common lambda².
#[inline]
fn update<R: Reader>(
    folded: R::Scalar,
    lambda: &R::Scalar,
    ood: R::Scalar,
    batched: R::Scalar,
) -> (R::Scalar, R::Scalar) {
    let first = R::add(&folded, &R::mul(lambda, &ood));
    let lambda2 = R::mul(lambda, lambda);
    let claim = R::add(&first, &R::mul(&lambda2, &batched));
    (claim, lambda2)
}

#[inline]
fn terminal_weight<R: Reader>(r: &R, point: &R::Point, lane_folds: usize) -> R::Scalar {
    let mut weight = r.basis(point, lane_folds);
    let mut i = 0;
    while i < r.glue_count() {
        let (scalar, at) = r.weight(i, point);
        weight = R::add(&weight, &R::mul(&scalar, &at));
        i += 1;
    }
    weight
}

#[inline]
fn widths(first: bool, lanes: usize, count: usize) -> (usize, usize) {
    let leaf = if first { 1 << count } else { 3 << count };
    (if first { lanes } else { leaf }, leaf)
}

#[inline]
fn advance<R: Reader>(
    r: &mut R,
    claim: R::Scalar,
    root: R::Root,
    log_n: usize,
    lanes: usize,
    first: bool,
    folds: usize,
    rate: usize,
    count: usize,
) -> Result<(R::Scalar, R::Root), R::Error> {
    let (alphas, folded) = read!(r.sumcheck(claim, 3, folds));
    let start = r.extend(&alphas);
    let mu = log_n - start;
    let depth = mu + rate;
    let (row, leaf) = widths(first, lanes, folds);
    let next = read!(r.next_digest());
    let z = r.samples(mu);
    let value = read!(r.next_scalar());
    read!(r.grind_check(QUERY_GRINDING_BITS));
    let qs = r.sample_queries(depth, count);
    let lambda = r.sample();
    let weights = R::powers(&lambda, &qs);
    let words = read!(r.merkle(root, depth, &qs, row, leaf));
    let batched = R::batch(first, words, &alphas, &weights);
    let (claim, lambda2) = update::<R>(folded, &lambda, value, batched);
    r.glue_ood(lambda, start, z);
    r.glue_queries(lambda2, start, mu, qs, weights);
    Ok((claim, next))
}

#[inline]
fn close<R: Reader>(
    r: &mut R,
    claim: R::Scalar,
    root: R::Root,
    log_n: usize,
    lanes: usize,
    first: bool,
    folds: usize,
    rate: usize,
    count: usize,
    lane_folds: usize,
) -> Result<(), R::Error> {
    let (alphas, folded) = read!(r.sumcheck(claim, 3, folds));
    let start = r.extend(&alphas);
    let mu = log_n - start;
    let depth = mu + rate;
    let (row, leaf) = widths(first, lanes, folds);
    let residual = read!(r.next_scalars(1 << mu));
    read!(r.grind_check(QUERY_GRINDING_BITS));
    let qs = r.sample_queries(depth, count);
    let words = read!(r.merkle(root, depth, &qs, row, leaf));
    read!(R::check_rows(first, mu, &residual, &alphas, qs, words));
    let (tail, target) = read!(r.sumcheck(folded, 3, mu));
    let point = r.full_point(&tail);
    let weight = terminal_weight(r, &point, lane_folds);
    let value = read!(R::eval(&residual, &tail));
    R::terminal(R::mul(&weight, &value), target)
}

/// Each slice comes directly from the same nonempty checked WhirConfig.
#[inline]
pub(super) fn run<R: Reader>(
    r: &mut R,
    log_n: usize,
    lanes: usize,
    mut claim: R::Scalar,
    mut root: R::Root,
    folds: &[usize],
    rates: &[usize],
    counts: &[usize],
) -> Result<(), R::Error> {
    let last = folds.len() - 1;
    let mut i = 0;
    while i < last {
        let step = advance(r, claim, root, log_n, lanes, i == 0, folds[i], rates[i], counts[i]);
        (claim, root) = read!(step);
        i += 1;
    }
    close(
        r,
        claim,
        root,
        log_n,
        lanes,
        last == 0,
        folds[last],
        rates[last],
        counts[last],
        folds[0],
    )
}
