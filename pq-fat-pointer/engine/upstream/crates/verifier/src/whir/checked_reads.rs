//! Translatable read operations for the checked standalone controller.
//! The shared verifier retains the generic sumcheck for other message
//! widths and the original position loop as independent test references.

use crate::VerifierError;
use crate::field::E;
use crate::transcript::Transcript;

/// Three coefficients, with no equality factors, in transcript order.
/// Keep the separate singleton tail read and the reverse Horner order.
pub(super) fn quadratic(t: &mut Transcript, mut claim: E, n: usize) -> Result<(Vec<E>, E), VerifierError> {
    let mut point = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let a = t.next_scalar()?;
        let c = t.next_scalars(1)?[0];
        let middle = claim + (E::ZERO + c);
        let x = t.sample();
        point.push(x);
        let high = E::ZERO * x + c;
        let low = high * x + middle;
        claim = low * x + a;
        i += 1;
    }
    Ok((point, claim))
}

/// A complete group fits in the low and high limbs. A u128 mask also
/// keeps a width of 64 well-defined with checked shifts.
#[inline]
fn window(lo: u64, hi: u64, shift: usize, depth: usize) -> u64 {
    let pair = (lo as u128) + ((hi as u128) << 64);
    ((pair >> shift) & ((1u128 << depth) - 1)) as u64
}

#[inline]
fn position(x: E, depth: usize, chunk: usize) -> u64 {
    let start = chunk * depth;
    if start < 64 {
        window(x.c0, x.c1, start, depth)
    } else if start < 128 {
        window(x.c1, x.c2, start - 64, depth)
    } else {
        window(x.c2, 0, start - 128, depth)
    }
}

/// The checked schedule fixes 1 <= depth <= 25. Every full or partial
/// batch consumes exactly one challenge, including a cached challenge.
pub(super) fn queries(t: &mut Transcript, depth: usize, count: usize) -> Vec<u64> {
    assert!(depth != 0 && depth <= 64);
    let batch = 192 / depth;
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        let x = t.sample();
        let left = count - out.len();
        let size = if left < batch { left } else { batch };
        let mut chunk = 0;
        while chunk < size {
            out.push(position(x, depth, chunk));
            chunk += 1;
        }
    }
    out
}
