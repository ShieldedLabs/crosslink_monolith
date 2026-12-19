//! Prove every full-adder and output relation at every call. For call index t,
//! F(t) = sum_j rho^j (x_j(t) y_j(t) + z_j(t)). Each wire is multilinear.
//! The sumcheck polynomial is eq(r,t) F(t), cubic in each variable. We
//! factor out the current equality coordinate, so each message is quadratic.

use crate::circuit::{TRIPLES, Triple, wires, wires_u64};
use crate::{CARRY_BITS, USED_BITS, WORDS};
use anyhow::{Result, ensure};
use primitives::field::{F192 as F, F192Unreduced, powers};
use primitives::multilinear::{eq_table_serial, poly_eval};
use rayon::prelude::*;

pub struct Reduction {
    pub point: Vec<F>,
    weights: Vec<F>,
    selector: Vec<F>,
    claim: F,
}

impl Reduction {
    pub fn claim(&self) -> F {
        self.claim
    }
    pub fn weights(&self) -> &[F] {
        &self.weights
    }

    pub fn new(rho: F, selector: Vec<F>) -> Self {
        Self {
            point: Vec::with_capacity(selector.len()),
            weights: powers(rho, TRIPLES),
            selector,
            claim: F::ZERO,
        }
    }

    pub fn round(&mut self, coeff: [F; 3], t: F) -> Result<()> {
        let r = self.selector[self.point.len()];
        // (1 + r) q(0) + r q(1), with q the message after factoring out eq.
        ensure!(
            self.claim == coeff[0] + r * (coeff[1] + coeff[2]),
            "invalid sumcheck round"
        );
        self.claim = poly_eval(&coeff, t);
        self.point.push(t);
        Ok(())
    }

    pub fn finish(&self, folded: &[F]) -> Result<()> {
        ensure!(
            self.point.len() == self.selector.len(),
            "incomplete sumcheck"
        );
        let mut gates = vec![Triple::default(); TRIPLES];
        wires(folded, F::ONE, &mut gates);
        let evaluation: F = gates
            .iter()
            .zip(&self.weights)
            .map(|(g, &w)| w * (g.x * g.y + g.z))
            .sum();
        ensure!(self.claim == evaluation, "BLAKE3 constraint mismatch");
        Ok(())
    }
}

// A column of each triple holds one bit per call. The Boolean circuit runs
// on 64 calls at a time and its largest intermediate stays packed.
type Planes = Vec<Vec<Triple<u64>>>;

// Swap one row and column index bit per stage. After all six stages
// column j holds bit j of each input word, in original lane order.
fn transpose(values: &mut [u64; 64]) {
    for (step, mask) in [
        (1, 0x5555_5555_5555_5555),
        (2, 0x3333_3333_3333_3333),
        (4, 0x0f0f_0f0f_0f0f_0f0f),
        (8, 0x00ff_00ff_00ff_00ff),
        (16, 0x0000_ffff_0000_ffff),
        (32, 0x0000_0000_ffff_ffff),
    ] {
        for pair in values.chunks_exact_mut(2 * step) {
            let (lo, hi) = pair.split_at_mut(step);
            for (a, b) in lo.iter_mut().zip(hi) {
                let diff = ((*a >> step) ^ *b) & mask;
                *a ^= diff << step;
                *b ^= diff;
            }
        }
    }
}

fn planes(trace: &[[u64; WORDS]], active: usize) -> Planes {
    // All complete chunks after the first full padding chunk are identical.
    let chunks = (active.div_ceil(64) + 1).min(trace.len() / 64);
    trace[..chunks * 64]
        .par_chunks_exact(64)
        .map(|rows| {
            let mut bits = vec![0u64; USED_BITS];
            for (word, dst) in bits.as_chunks_mut::<64>().0.iter_mut().enumerate() {
                *dst = core::array::from_fn(|lane| rows[lane][word]);
                transpose(dst);
            }
            let mut out = vec![Triple::default(); TRIPLES];
            wires_u64(&bits, u64::MAX, &mut out);
            debug_assert!(out.iter().all(|g| g.x & g.y == g.z));
            out
        })
        .collect()
}

// Table of the MLE of every 8-bit column at a fixed point. Divide a longer
// column into bytes and XOR the corresponding entries of each table.
pub fn byte_tables(eq: &[F]) -> Vec<[F; 256]> {
    eq.chunks(8)
        .map(|chunk| {
            let mut table = [F::ZERO; 256];
            for (i, &w) in chunk.iter().enumerate() {
                for b in 0..(1 << i) {
                    table[(1 << i) + b] = table[b] + w;
                }
            }
            table
        })
        .collect()
}

// F((1+t)a+t b) = F(a) + t(F(a)+F(b)) + t(1+t) D(a,b).
// Only the quadratic part D needs fresh products. The linear z terms
// have zero second difference, including the final output relations.
fn curvature(
    p: &[&[Triple<u64>]],
    weights: &[F],
    prefix: &[F],
    pairs: usize,
    active: usize,
) -> Vec<F> {
    let eq = eq_table_serial(prefix);
    let width = eq.len();
    let tables = byte_tables(&eq);

    // Near the end of the sumcheck only one or two call pairs
    // remain. Parallelize across gates as well on these rounds.
    let stripes = (64usize / pairs).max(1);
    let chunk = weights.len().div_ceil(stripes);
    let partial: Vec<F> = (0..pairs * stripes)
        .into_par_iter()
        .map(|part| {
            let pair = part / stripes;
            let pos = 2 * pair * width;
            // Equal all-padding subtrees have zero curvature.
            if pos >= active - 1 {
                return F::ZERO;
            }
            let base = pos / 64;
            if width <= 4 {
                // Up to four calls per side: bucket identical bit patterns
                // before multiplying by the random field values.
                let mut buckets = [F::ZERO; 256];
                let mask = (1u64 << width) - 1;
                let delta = |bits: u64| (((bits ^ (bits >> width)) >> (pos % 64)) & mask) as usize;
                for (g, &w) in p[base].iter().zip(weights) {
                    buckets[delta(g.x) | (delta(g.y) << width)] += w;
                }
                let t = &tables[0];
                return (0..1usize << (2 * width))
                    .map(|i| buckets[i] * t[i & mask as usize] * t[i >> width])
                    .sum();
            }

            let mut acc = F192Unreduced::ZERO;
            let start = (part % stripes) * chunk;
            for (offset, &weight) in weights[start..(start + chunk).min(weights.len())]
                .iter()
                .enumerate()
            {
                let j = start + offset;
                let mut x = F::ZERO;
                let mut y = F::ZERO;
                if width < 64 {
                    // Both halves live in the same 64-lane word.
                    let g = p[base][j];
                    let delta = |bits: u64| ((bits ^ (bits >> width)) >> (pos % 64)).to_le_bytes();
                    for ((table, a), b) in tables.iter().zip(delta(g.x)).zip(delta(g.y)) {
                        x += table[a as usize];
                        y += table[b as usize];
                    }
                } else {
                    // Read each pair once for all eight byte lookups.
                    for (k, block) in tables.as_chunks::<8>().0.iter().enumerate() {
                        let a = p[base + k][j];
                        let b = p[base + k + width / 64][j];
                        let dx = (a.x ^ b.x).to_le_bytes();
                        let dy = (a.y ^ b.y).to_le_bytes();
                        for i in 0..8 {
                            x += block[i][dx[i] as usize];
                            y += block[i][dy[i] as usize];
                        }
                    }
                }
                acc ^= (x * y).mul_unreduced(weight);
            }
            acc.reduce()
        })
        .collect();
    partial
        .chunks_exact(stripes)
        .map(|s| s.iter().copied().sum())
        .collect()
}

/// All transcript formats bind the three coefficients before the next challenge.
pub fn prove(
    mut challenge: impl FnMut(&[F]) -> F,
    trace: &[[u64; WORDS]],
    active: usize,
) -> Result<(Reduction, Vec<F>)> {
    let call_log = trace.len().ilog2() as usize;
    let columns = planes(trace, active);
    // Reference the same constant plane for each complete padding chunk.
    let mut p: Vec<_> = columns.iter().map(Vec::as_slice).collect();
    p.resize(trace.len() / 64, p[p.len() - 1]);
    let mut reduction = Reduction::new(
        challenge(&[]),
        (0..call_log).map(|_| challenge(&[])).collect(),
    );
    // The witness builder checks all Boolean rows. Each starts at zero.
    let mut values = vec![F::ZERO; trace.len()];
    let mut messages = Vec::with_capacity(3 * call_log);
    for i in 0..call_log {
        let d = curvature(
            &p,
            // The output equalities are linear and have zero curvature.
            &reduction.weights[..CARRY_BITS],
            &reduction.point,
            values.len() / 2,
            active,
        );
        let tail = eq_table_serial(&reduction.selector[i + 1..]);
        let mut coeff = [F::ZERO; 3];
        for (j, &w) in tail.iter().enumerate() {
            coeff[0] += w * values[2 * j];
            coeff[1] += w * (values[2 * j] + values[2 * j + 1] + d[j]);
            coeff[2] += w * d[j];
        }
        let t = challenge(&coeff);
        reduction.round(coeff, t)?;
        messages.extend(coeff);
        for (j, delta) in d.into_iter().enumerate() {
            let a = values[2 * j];
            let b = values[2 * j + 1];
            values[j] = a + t * (a + b + (F::ONE + t) * delta);
        }
        values.truncate(tail.len());
    }
    Ok((reduction, messages))
}
