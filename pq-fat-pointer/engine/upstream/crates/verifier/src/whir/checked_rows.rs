//! Standalone query weights and ordered weighted accumulation.
use crate::field::{E, K};

pub(super) trait Row {
    fn folded(first: bool, words: &[K], alphas: &[E]) -> E;
}

pub(super) fn powers(lambda: E, count: usize) -> Vec<E> {
    let mut weights = Vec::with_capacity(count);
    let mut current = E::ONE;
    let mut i = 0;
    while i < count {
        weights.push(current);
        current = current * lambda;
        i += 1;
    }
    weights
}

pub(super) fn batch<R: Row>(first: bool, words: &[Vec<K>], alphas: &[E], weights: &[E]) -> E {
    let mut result = E::ZERO;
    let mut i = 0;
    while i < words.len() && i < weights.len() {
        let y = R::folded(first, &words[i], alphas);
        result = result + weights[i] * y;
        i += 1;
    }
    result
}
