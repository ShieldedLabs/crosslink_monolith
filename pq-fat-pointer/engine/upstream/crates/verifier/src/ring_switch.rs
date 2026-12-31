//! Ring switching: the 64 slice claims a reduction leaves become one claim on the committed column.

use crate::field::E;
const K_BITS: usize = 64;
#[cfg(test)]
use crate::multilinear::poly_eval;
use crate::transcript::Transcript;

/// Phi's challenges come in two rows of this many: `f_p` then `g_b`.
const RING_MAP_WIDTH: usize = 8;

/// `value^(2^(8 p))`.
fn frobenius_8(mut value: E, p: usize) -> E {
    let mut rounds = RING_MAP_WIDTH * p;
    while rounds != 0 {
        value = value.square();
        rounds -= 1;
    }
    value
}

/// The inner stage `Psi(v) = sum_b g_b v^(2^b)`; then `Phi(v) = sum_p f_p Psi(v)^(2^(8p))`.
fn ring_psi(value: E, g: &[E]) -> E {
    let mut psi = E::ZERO;
    let mut power = value;
    let mut i = 0;
    while i < g.len() {
        psi += g[i] * power;
        power = power.square();
        i += 1;
    }
    psi
}

/// `T = sum_i x^i Phi(s_i) = sum_p f_p (sum_i z_p^i Psi(s_i))^(2^(8p))`, with `z_p = x^(2^(64 - 8p))` in K, so each
/// slice takes `Psi` alone.
fn ring_horner(coefficients: &[E], point: E) -> E {
    let mut acc = E::ZERO;
    let mut i = coefficients.len();
    while i != 0 {
        i -= 1;
        acc = acc * point + coefficients[i];
    }
    acc
}

fn ring_target(s: &[E], f: &[E], g: &[E]) -> E {
    let mut images = Vec::with_capacity(s.len());
    while images.len() < s.len() {
        images.push(ring_psi(s[images.len()], g));
    }
    let mut target = E::ZERO;
    let mut z = E::GEN;
    let mut p = RING_MAP_WIDTH;
    while p != 0 {
        p -= 1;
        z = frobenius_8(z, 1);
        target += f[p] * frobenius_8(ring_horner(&images, z), p);
    }
    target
}

/// The same map as a Frobenius sum, `Phi(v) = sum_k c_k v^(2^k)` for k < 64: `c_(8p+b) = f_p g_b^(2^(8p))`.
fn ring_coefficients(f: &[E], g: &[E]) -> Vec<E> {
    let mut coefficients = Vec::with_capacity(K_BITS);
    let mut powers = g.to_vec();
    let mut p = 0;
    while p < f.len() {
        let mut b = 0;
        while b < powers.len() {
            coefficients.push(f[p] * powers[b]);
            powers[b] = frobenius_8(powers[b], 1);
            b += 1;
        }
        p += 1;
    }
    coefficients
}

/// The weight `W(u) = Phi(eq(r, u))`, extended and evaluated by the opening at
/// `r_prime`: `sum_k c_k prod_n (1 + r_n^(2^k) + r'_n)`.
fn ring_weight(r: &[E], r_prime: &[E], coefficients: &[E]) -> E {
    assert_eq!(r.len(), r_prime.len());
    let mut total = E::ZERO;
    let mut frobenius = r.to_vec();
    let mut i = 0;
    while i < coefficients.len() {
        let mut product = coefficients[i];
        let mut j = 0;
        while j < r_prime.len() {
            let value = frobenius[j];
            product *= E::ONE + value + r_prime[j];
            frobenius[j] = value.square();
            j += 1;
        }
        total += product;
        i += 1;
    }
    total
}

/// The 64 claims s\[i\] = z(i, point) become the one dense claim `sum_u W(u) packed(u) = target`.
///
/// Draw Phi once they are fixed, then take the target `T = sum_i x^i Phi(s_i)` against the
/// MLE-friendly weight `W(u) = Phi(eq(point, u))`. Returns the target and W as a closure.
pub fn ring_switch(point: Vec<E>, s: &[E], transcript: &mut Transcript) -> (E, impl Fn(&[E]) -> E + use<>) {
    ring_switch_with(point, s, &sample_map(transcript))
}

pub(crate) fn sample_map(transcript: &mut Transcript) -> Vec<E> {
    transcript.samples(2 * RING_MAP_WIDTH)
}

// All claims in a stacked opening use one map, sampled after every slice is bound.
pub(crate) fn ring_switch_with(point: Vec<E>, s: &[E], challenges: &[E]) -> (E, impl Fn(&[E]) -> E + use<>) {
    let (f, g) = challenges.split_at(RING_MAP_WIDTH);
    let coefficients = ring_coefficients(f, g);
    let target = ring_target(s, f, g);
    (target, move |r_prime: &[E]| ring_weight(&point, r_prime, &coefficients))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::field::random_e;

    #[test]
    fn shared_map_on_aligned_regions_matches_full_stack_points() {
        let mut next = random_e(0x9E37_79B9_7F4A_7C15);
        let map: Vec<_> = (0..16).map(|_| next()).collect();
        let x: Vec<_> = (0..23).map(|_| next()).collect();
        for (variables, index) in [(15, 9 << 15), (19, 7 << 19)] {
            let point: Vec<_> = (0..variables).map(|_| next()).collect();
            let slices: Vec<_> = (0..K_BITS).map(|_| next()).collect();
            let selector: Vec<_> = (variables..x.len())
                .map(|bit| E::new((index >> bit) & 1, 0, 0))
                .collect();
            let full = [point.as_slice(), &selector].concat();
            let (_, local_weight) = ring_switch_with(point, &slices, &map);
            let (_, full_weight) = ring_switch_with(full, &slices, &map);
            assert_eq!(full_weight(&x), crate::eq_eval(&selector, &x[variables..]) * local_weight(&x[..variables]));
        }
    }

    /// The target and the coefficients against `sum_i x^i sum_k c_k s_i^(2^k)`, with `c_k` from the two stages
    /// written out.
    #[test]
    fn target_and_coefficients_expand_the_map() {
        let mut next = random_e(0x9E37_79B9_7F4A_7C15);
        let challenges: Vec<E> = (0..2 * RING_MAP_WIDTH).map(|_| next()).collect();
        let (f, g) = challenges.split_at(RING_MAP_WIDTH);
        let coefficients = ring_coefficients(f, g);
        let phi = |value: E| -> E {
            let psi = ring_psi(value, g);
            (0..RING_MAP_WIDTH).map(|p| f[p] * frobenius_8(psi, p)).sum()
        };
        let s: Vec<E> = (0..K_BITS).map(|_| next()).collect();
        let mut expanded = Vec::new();
        for &value in &s {
            let mut power = value;
            let mut image = E::ZERO;
            for &c in &coefficients {
                image += c * power;
                power = power.square();
            }
            assert_eq!(phi(value), image);
            expanded.push(image);
        }
        assert_eq!(ring_target(&s, f, g), poly_eval(&expanded, E::GEN));
    }
}
