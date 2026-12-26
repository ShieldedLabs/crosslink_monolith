//! Opened rows in the checked standalone path. The first level reverses
//! the padded base words. Later levels combine ordered triples.
use crate::field::{E, K};

#[inline]
fn lanes(first: bool, words: &[K]) -> Vec<E> {
    let n = if first { words.len() } else { words.len() / 3 };
    let mut values = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let x = if first {
            E::new(words[n - 1 - i].0, 0, 0)
        } else {
            let j = 3 * i;
            E::new(words[j].0, words[j + 1].0, words[j + 2].0)
        };
        values.push(x);
        i += 1;
    }
    values
}

// Each written index lies before the next unread pair.
#[inline]
fn pairs(mut values: Vec<E>, half: usize, alpha: E) -> Vec<E> {
    let mut i = 0;
    while i < half {
        let a = values[2 * i];
        let b = values[2 * i + 1];
        values[i] = a + alpha * (a + b);
        i += 1;
    }
    values
}

#[inline]
fn reduce(mut values: Vec<E>, alphas: &[E]) -> E {
    let mut active = values.len();
    let mut i = 0;
    while i < alphas.len() {
        active /= 2;
        values = pairs(values, active, alphas[i]);
        i += 1;
    }
    assert!(active == 1, "one round per lane variable");
    values[0]
}

#[inline]
pub(super) fn folded(first: bool, words: &[K], alphas: &[E]) -> E {
    reduce(lanes(first, words), alphas)
}

// In a checked v5 final round the tail has at most five coordinates.
// Use exactly the same adjacent pairs as the row fold, after checking
// the full multilinear size before the shift or any array read.
#[inline]
pub(super) fn eval(residual: &Vec<E>, tail: &[E]) -> Option<E> {
    if tail.len() >= 64 || residual.len() != 1usize << tail.len() {
        return None;
    }
    Some(reduce(residual.clone(), tail))
}

// The standalone final residual has at most 32 coefficients. Keep the
// normalizers and the ordered basis in the same field as the row fold,
// embedding base elements through the low limb. In the final round,
// 2^mu coefficients use exactly the first mu subspace coordinates.
fn inverse(root: E) -> E {
    let mut x = E::ONE;
    let mut i = 0usize;
    while i < 64 {
        x = (x * x) * if i == 63 { E::ONE } else { root };
        i += 1;
    }
    x
}

fn root_at(norm: &[(E, E)], i: usize) -> E {
    let mut x = E::new(1u64 << i, 0, 0);
    let mut j = 0;
    while j < norm.len() {
        x = x * (x + norm[j].0);
        j += 1;
    }
    x
}

fn normalizers(mu: usize) -> Vec<(E, E)> {
    let mut norm = Vec::with_capacity(mu);
    let mut i = 0;
    while i < mu {
        let x = root_at(&norm, i);
        norm.push((x, inverse(x)));
        i += 1;
    }
    norm
}

fn doubled(mut basis: Vec<E>, what: E) -> Vec<E> {
    let n = basis.len();
    let mut i = 0;
    while i < n {
        basis.push(basis[i] * what);
        i += 1;
    }
    basis
}

fn monomials(norm: &[(E, E)], query: u64, count: usize) -> Vec<E> {
    let mut basis = Vec::with_capacity(count);
    basis.push(E::ONE);
    let mut x = E::new(query, 0, 0);
    let mut i = 0;
    while i < norm.len() {
        let (root, inv) = norm[i];
        basis = doubled(basis, x * inv);
        x = x * (x + root);
        i += 1;
    }
    basis
}

fn expected(residual: &[E], norm: &[(E, E)], query: u64) -> E {
    let basis = monomials(norm, query, residual.len());
    let mut value = E::ZERO;
    let mut i = 0;
    while i < residual.len() {
        value = value + residual[i] * basis[i];
        i += 1;
    }
    value
}

pub(super) fn check_rows(
    first: bool,
    mu: usize,
    residual: &[E],
    alphas: &[E],
    qs: &[u64],
    rows: &[Vec<K>],
) -> bool {
    let norm = normalizers(mu);
    let mut i = 0;
    while i < qs.len() && i < rows.len() {
        if folded(first, &rows[i], alphas) != expected(residual, &norm, qs[i]) {
            return false;
        }
        i += 1;
    }
    true
}
