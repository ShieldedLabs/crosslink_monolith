//! Standalone child WHIR checks. Every arithmetic opening below comes
//! from the words authenticated by the in-circuit Merkle computation.
use super::*;
use hash::H;
use transcript::Reader;

struct Subspace(Vec<(F, F)>);

impl Subspace {
    fn new(mu: usize) -> Self {
        Self(
            verifier::subspace_roots(mu)
                .iter()
                .take(mu)
                .map(|r| (F::new(r.0, 0, 0), F::new(F64(r.0).inv().0, 0, 0)))
                .collect(),
        )
    }
    fn at<'a>(&self, mut q: W<'a>) -> Vec<W<'a>> {
        self.0
            .iter()
            .map(|&(root, inverse)| {
                let v = q.scale(inverse);
                q = q * (q + q.builder().k(root));
                v
            })
            .collect()
    }
}

/// Novel-basis evaluation folds as a + b * What, unlike MLE interpolation.
fn novel<'a>(residual: &[W<'a>], what: &[W<'a>]) -> W<'a> {
    let mut row = residual.to_vec();
    assert_eq!(row.len(), 1usize << what.len());
    for &x in what {
        for i in 0..row.len() / 2 {
            row[i] = row[2 * i] + row[2 * i + 1] * x;
        }
        row.truncate(row.len() / 2);
    }
    row[0]
}

struct Round<'a> {
    start: usize,
    ood: Vec<W<'a>>,
    lambda: W<'a>,
    queries: Vec<W<'a>>,
    powers: Vec<W<'a>>,
}

impl<'a> Round<'a> {
    fn weight(&self, b: &'a Builder, terminal: &[W<'a>]) -> W<'a> {
        let x = &terminal[self.start..];
        let space = Subspace::new(x.len());
        let induced = b.sum(self.queries.iter().zip(&self.powers).map(|(&q, &w)| {
            x.iter()
                .zip(space.at(q))
                .fold(w, |p, (&v, y)| p * (b.one() + v * (b.one() + y)))
        }));
        self.lambda * (b.eq_eval(&self.ood, x) + self.lambda * induced)
    }
}

pub(super) fn check<'a>(
    t: &mut Reader<'a, '_>,
    shape: StackShape,
    mut root: H<'a>,
    mut claim: W<'a>,
    basis: impl FnOnce(&[W<'a>]) -> W<'a>,
) -> Result<()> {
    let b = t.b;
    let config = verifier::derive_config(shape.mu, v5::RATE)?;
    let mut point = Vec::with_capacity(shape.mu);
    let mut previous: Vec<Round<'a>> = Vec::new();
    for (level, &count) in config.queries.iter().enumerate() {
        let n = config.folds[level];
        let (folds, folded) = t.reduce(n, claim);
        point.extend_from_slice(&folds);
        let mu = shape.mu - point.len();
        let depth = mu + config.log_inv_rates[level];
        let first = level == 0;
        let words = if first { shape.n_lanes } else { 3 << n };
        if level + 1 == config.queries.len() {
            let residual = t.scalars(1 << mu);
            t.grind();
            let queries = t.queries(depth, count);
            let values = merkle::authenticate(t, root, depth, &queries, words, first, &folds)?;
            let space = Subspace::new(mu);
            for (v, q) in values.into_iter().zip(queries) {
                v.equal(novel(&residual, &space.at(q)));
            }
            let (tail, last) = t.reduce(mu, folded);
            point.extend_from_slice(&tail);
            // Only the initial stack basis rotates past the first lane fold.
            let mut stack = point.clone();
            stack.rotate_left(config.folds[0]);
            let weight = basis(&stack) + b.sum(previous.iter().map(|r| r.weight(b, &point)));
            last.equal(weight * b.mle(residual, &tail));
            return Ok(());
        }
        let next = t.digest();
        let ood = t.samples(mu);
        let value = t.scalar();
        t.grind();
        let queries = t.queries(depth, count);
        let lambda = t.sample();
        let powers = b.powers(lambda, count);
        let values = merkle::authenticate(t, root, depth, &queries, words, first, &folds)?;
        claim = folded + lambda * (value + lambda * b.dot(&values, &powers));
        previous.push(Round {
            start: point.len(),
            ood,
            lambda,
            queries,
            powers,
        });
        root = next;
    }
    anyhow::bail!("missing WHIR terminal level")
}
