//! Prove every full-adder and output relation at every call. For call index t,
//! F(t) = sum_j rho^j (x_j(t) y_j(t) + z_j(t)). Each wire is multilinear.
//! The sumcheck polynomial is eq(r,t) F(t), cubic in each variable. We
//! factor out the current equality coordinate, so each message is quadratic.

use crate::circuit::{TRIPLES, Triple, for_each_wire, wires};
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
type Pair = [u64; 2];
type Planes = Vec<Vec<Pair>>;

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

fn planes(
    read: impl Fn(usize, usize) -> u64 + Sync,
    active: usize,
    call_log: usize,
    zero_pad: bool,
) -> Planes {
    let chunks = (active.div_ceil(64) + usize::from(!zero_pad)).min((1 << call_log) / 64);
    (0..chunks)
        .into_par_iter()
        .map_init(
            || vec![0u64; USED_BITS],
            |bits, index| {
                for (word, dst) in bits.as_chunks_mut::<64>().0.iter_mut().enumerate() {
                    *dst = core::array::from_fn(|lane| read(index * 64 + lane, word));
                    transpose(dst);
                }

                let mask = if zero_pad {
                    ((1u128 << active.saturating_sub(index * 64).min(64)) - 1) as u64
                } else {
                    u64::MAX
                };
                let mut pairs = Vec::with_capacity(CARRY_BITS);
                for_each_wire(bits, mask, |i, g| {
                    debug_assert_eq!(g.x & g.y, g.z);
                    if i < CARRY_BITS {
                        pairs.push([g.x, g.y]);
                    }
                });
                pairs
            },
        )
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

// In round zero the products are bits. A single pass over 64 packed
// calls gives 32 pair differences. Accumulate eight 4-bit histograms
// instead of scanning the entire gate table 32 times.
fn first_round(chunk: &[Pair], weights: &[F], output: &mut [F]) {
    let mut buckets = [[F::ZERO; 16]; 8];
    for (&[x, y], &w) in chunk.iter().zip(weights) {
        let m = ((x ^ (x >> 1)) & (y ^ (y >> 1))) & 0x5555_5555_5555_5555;
        let m = (m | (m >> 1)) & 0x3333_3333_3333_3333;
        let m = (m | (m >> 2)) & 0x0f0f_0f0f_0f0f_0f0f;
        for (t, b) in buckets.iter_mut().zip(m.to_le_bytes()) {
            t[usize::from(b & 15)] += w;
        }
    }
    for (dst, b) in output.as_chunks_mut::<4>().0.iter_mut().zip(&buckets) {
        for (i, d) in dst.iter_mut().enumerate() {
            *d = b
                .iter()
                .enumerate()
                .filter(|(j, _)| j & (1 << i) != 0)
                .map(|(_, w)| *w)
                .sum();
        }
    }
}

// In round one each side has two bits. Recover the cross term by
// polarization. Three binary products per pair fit into each nibble.
fn second_round(chunk: &[Pair], weights: &[F], t: F, output: &mut [F]) {
    let mut buckets = [[F::ZERO; 64]; 8];
    for (&[x, y], &w) in chunk.iter().zip(weights) {
        let x = x ^ (x >> 2);
        let y = y ^ (y >> 2);
        let diagonal = (x & y) & 0x3333_3333_3333_3333;
        let mix = ((x ^ (x >> 1)) & (y ^ (y >> 1))) & 0x1111_1111_1111_1111;
        let m = diagonal | (mix << 2);
        for (bucket, byte) in buckets.iter_mut().zip(m.to_le_bytes()) {
            let key = (byte & 7) | ((byte >> 1) & 56);
            bucket[key as usize] += w;
        }
    }
    for (dst, bucket) in output.as_chunks_mut::<2>().0.iter_mut().zip(&buckets) {
        let mut sums = [[F::ZERO; 8]; 2];
        for (i, &v) in bucket.iter().enumerate() {
            sums[0][i & 7] += v;
            sums[1][i >> 3] += v;
        }
        for (v, s) in dst.iter_mut().zip(sums) {
            let a = s[1] + s[3] + s[5] + s[7];
            let b = s[2] + s[3] + s[6] + s[7];
            let c = s[4] + s[5] + s[6] + s[7];
            *v = a + t * (a + b + (F::ONE + t) * c);
        }
    }
}

// Two four-bit deltas fit in one byte. Group weights before field
// multiplication. The same 256 products serve the entire round.
fn nibble_products(prefix: &[F]) -> [F; 256] {
    let eval = &byte_tables(&eq_table_serial(&prefix[..2]))[0];
    core::array::from_fn(|i| eval[i & 15] * eval[i >> 4])
}

#[inline]
fn bucket_sum(buckets: &[F; 256], products: &[F; 256]) -> F {
    let mut sum = F192Unreduced::ZERO;
    for (&v, &p) in buckets.iter().zip(products) {
        sum ^= v.mul_unreduced(p);
    }
    sum.reduce()
}

fn nibble_round(chunk: &[Pair], weights: &[F], products: &[F; 256], dst: &mut [F]) {
    // Four tables per pass keep all writes within 24 KiB.
    for (half, output) in dst.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let mut buckets = [[F::ZERO; 256]; 4];
        for (&[x, y], &w) in chunk.iter().zip(weights) {
            let a = (x ^ (x >> 4)) & 0x0f0f_0f0f_0f0f_0f0f;
            let b = (y ^ (y << 4)) & 0xf0f0_f0f0_f0f0_f0f0;
            let keys = ((a | b) >> (32 * half)) as u32;
            for (bucket, key) in buckets.iter_mut().zip(keys.to_le_bytes()) {
                bucket[key as usize] += w;
            }
        }
        for (v, bucket) in output.iter_mut().zip(&buckets) {
            *v = bucket_sum(bucket, products);
        }
    }
}

fn byte_round(chunk: &[Pair], weights: &[F], products: &[F; 256], shift: usize, t: F) -> F {
    // Interpolate the two nibbles. In characteristic two the product
    // equals lo + t*(lo + hi + (1+t)*mixed), where mixed multiplies
    // the XORs of the two halves of each operand.
    let mut buckets = [[F::ZERO; 256]; 3];
    for (&[x, y], &w) in chunk.iter().zip(weights) {
        let a = ((x ^ (x >> 8)) >> shift) as u8;
        let b = ((y ^ (y >> 8)) >> shift) as u8;
        let lo = (a & 15) | (b << 4);
        let hi = (a >> 4) | (b & 240);
        buckets[0][lo as usize] += w;
        buckets[1][hi as usize] += w;
        buckets[2][(lo ^ hi) as usize] += w;
    }
    let [lo, hi, mixed] = buckets.each_ref().map(|b| bucket_sum(b, products));
    lo + t * (lo + hi + (F::ONE + t) * mixed)
}

// Once the difference spans 16 or 32 calls, evaluate both factors
// with two or four byte lookups. Process four independent gates at a
// time so the field backend can vectorize both multiplications.
fn packed_products<const N: usize>(
    gates: &[Pair],
    weights: &[F],
    tables: &[[F; 256]; N],
    shift: usize,
) -> F {
    let delta = |bits: u64| {
        let x = ((bits ^ (bits >> (N * 8))) >> shift).to_le_bytes();
        let mut sum = F::ZERO;
        for i in 0..N {
            sum += tables[i][x[i] as usize]
        }
        sum
    };
    let mut sums = [F192Unreduced::ZERO; 4];
    let (g, gt) = gates.as_chunks::<4>();
    let (w, wt) = weights.as_chunks::<4>();
    for (gs, ws) in g.iter().zip(w) {
        let xy = primitives::field::mul4(gs.map(|g| delta(g[0])), gs.map(|g| delta(g[1])));
        for (d, v) in sums
            .iter_mut()
            .zip(primitives::field::mul_unreduced4(xy, *ws))
        {
            *d ^= v;
        }
    }
    for (g, &w) in gt.iter().zip(wt) {
        sums[0] ^= (delta(g[0]) * delta(g[1])).mul_unreduced(w);
    }
    sums.into_iter().map(|x| x.reduce()).sum()
}

// F((1+t)a+t b) = F(a) + t(F(a)+F(b)) + t(1+t) D(a,b).
// Only the quadratic part D needs fresh products. The linear z terms
// have zero second difference, including the final output relations.
fn curvature(p: &[&[Pair]], weights: &[F], prefix: &[F], pairs: usize, active: usize) -> Vec<F> {
    if prefix.len() <= 1 {
        let mut out = vec![F::ZERO; pairs];
        out.par_chunks_exact_mut(32 >> prefix.len())
            .zip(&p[..active.div_ceil(64).min(p.len())])
            .for_each(|(dst, chunk)| match prefix {
                [] => first_round(chunk, weights, dst),
                [t] => second_round(chunk, weights, *t, dst),
                _ => unreachable!(),
            });
        return out;
    }
    if prefix.len() == 2 || prefix.len() == 3 {
        let products = nibble_products(prefix);
        let mut out = vec![F::ZERO; pairs];
        let used = active.div_ceil(64).min(p.len());
        if prefix.len() == 2 {
            out.par_chunks_exact_mut(8)
                .zip(&p[..used])
                .for_each(|(dst, chunk)| nibble_round(chunk, weights, &products, dst));
        } else {
            out.par_iter_mut()
                .take(used * 4)
                .enumerate()
                .for_each(|(i, dst)| {
                    *dst = byte_round(p[i / 4], weights, &products, 16 * (i % 4), prefix[2])
                });
        }
        return out;
    }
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
            let mut acc = F192Unreduced::ZERO;
            let start = (part % stripes) * chunk;
            let end = (start + chunk).min(weights.len());
            if width < 64 {
                let g = &p[base][start..end];
                let w = &weights[start..end];
                return match width {
                    16 => {
                        packed_products::<2>(g, w, tables.as_slice().try_into().unwrap(), pos % 64)
                    }
                    32 => {
                        packed_products::<4>(g, w, tables.as_slice().try_into().unwrap(), pos % 64)
                    }
                    _ => unreachable!(),
                };
            }
            for (offset, &weight) in weights[start..end].iter().enumerate() {
                let j = start + offset;
                let mut x = F::ZERO;
                let mut y = F::ZERO;
                // Read each pair once for all eight byte lookups.
                for (k, block) in tables.as_chunks::<8>().0.iter().enumerate() {
                    let a = p[base + k][j];
                    let b = p[base + k + width / 64][j];
                    let dx = (a[0] ^ b[0]).to_le_bytes();
                    let dy = (a[1] ^ b[1]).to_le_bytes();
                    for i in 0..8 {
                        x += block[i][dx[i] as usize];
                        y += block[i][dy[i] as usize];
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
    challenge: impl FnMut(&[F]) -> F,
    trace: &[[u64; WORDS]],
    active: usize,
) -> Result<(Reduction, Vec<F>)> {
    let call_log = trace.len().ilog2() as usize;
    Ok(prove_inner(challenge, |i, j| trace[i][j], active, call_log, None)?.0)
}

const DENSE_LOG: usize = 8;

// Each column byte holds one witness bit from eight consecutive calls.
// leanVM folds all 64 bits of a word against the same equality weights.
fn dense_rows(
    read: impl Fn(usize, usize) -> u64 + Sync,
    active: usize,
    point: &[F],
) -> Vec<Vec<F>> {
    const CHUNKS: usize = (1 << DENSE_LOG) / 8;
    let eq = eq_table_serial(point);
    let fold = primitives::bit_fold::BitFold::new(&eq);
    (0..active.div_ceil(eq.len()))
        .into_par_iter()
        .map(|idx| {
            let base = idx * eq.len();
            let n = (active - base).min(eq.len());
            let mut out = vec![F::ZERO; USED_BITS + 1];
            out[..USED_BITS]
                .par_chunks_exact_mut(64)
                .enumerate()
                .with_min_len(8)
                .for_each(|(word, dst)| {
                    let mut cols = [[0u8; 64]; CHUNKS];
                    for (k, col) in cols[..n.div_ceil(8)].iter_mut().enumerate() {
                        let mut input = [0u8; 64];
                        for (lane, a) in input.as_chunks_mut::<8>().0.iter_mut().enumerate() {
                            *a = read(base + 8 * k + lane, word).to_le_bytes();
                        }
                        primitives::bits::bit_transpose_64bytes(&input, col);
                    }
                    fold.fold_columns(&cols, dst.try_into().unwrap());
                });
            out[USED_BITS] = eq[..n].iter().copied().sum();
            out
        })
        .collect()
}

// The polar term uses only differences of linear forms. Apply the
// circuit to each difference once and immediately consume its products.
// Keep just one folded witness per block instead of rereading all planes.
fn dense_curvature(rows: &[Vec<F>], weights: &[F], pairs: usize) -> Vec<F> {
    let mut d = vec![F::ZERO; pairs];
    rows.par_chunks(2).zip(d.par_iter_mut()).for_each_init(
        || vec![F::ZERO; USED_BITS + 1],
        |delta, (ab, value)| {
            if let [a, b] = ab {
                for ((v, &l), &r) in delta.iter_mut().zip(a).zip(b) {
                    *v = l + r;
                }
            } else {
                delta.copy_from_slice(&ab[0]);
            }
            let mut acc = F192Unreduced::ZERO;
            for_each_wire(&delta[..USED_BITS], delta[USED_BITS], |i, g| {
                if i < CARRY_BITS {
                    acc ^= (g.x * g.y).mul_unreduced(weights[i]);
                }
            });
            *value = acc.reduce();
        },
    );
    d
}

fn fold_dense(rows: &mut Vec<Vec<F>>, t: F) {
    rows.par_chunks_mut(2).for_each(|ab| {
        if let [a, b] = ab {
            for (l, &r) in a.iter_mut().zip(b.iter()) {
                *l += t * (*l + r);
            }
        } else {
            for v in &mut ab[0] {
                *v += t * *v;
            }
        }
    });
    for i in 0..rows.len().div_ceil(2) {
        rows.swap(i, 2 * i);
    }
    rows.truncate(rows.len().div_ceil(2));
}

/// With zero padding, the packed opening needs the evaluation at the
/// block boundary and the gate reduction needs the final evaluation.
#[derive(Default)]
pub struct BlockRows {
    pub blocks: Vec<Vec<F>>,
    pub folded: Vec<F>,
}

// The selector factors into low weights shared by every tile and
// one high weight per tile. Keep the low table within 24 KiB.
fn coefficients(selector: &[F], values: &[F], d: &[F]) -> [F; 3] {
    let (low, high) = selector.split_at(selector.len().min(10));
    let low = eq_table_serial(low);
    let high = eq_table_serial(high);
    assert_eq!(low.len() * high.len(), d.len());
    assert!(values.is_empty() || values.len() == 2 * d.len());
    d.par_chunks_exact(low.len())
        .zip_eq(high.par_iter())
        .enumerate()
        .map(|(i, (chunk, &weight))| {
            let mut sums = [F192Unreduced::ZERO; 3];
            if values.is_empty() {
                // Every original Boolean row has zero residual, so
                // the first round's polynomial is t(1+t) times d.
                for (&w, &delta) in low.iter().zip(chunk) {
                    sums[2] ^= w.mul_unreduced(delta);
                }
                let c = sums[2].reduce() * weight;
                return [F::ZERO, c, c];
            }
            let pairs = values.as_chunks::<2>().0;
            let start = i * low.len();
            for ((&w, &delta), &[a, b]) in low.iter().zip(chunk).zip(&pairs[start..]) {
                sums[0] ^= w.mul_unreduced(a);
                sums[1] ^= w.mul_unreduced(a + b + delta);
                sums[2] ^= w.mul_unreduced(delta);
            }
            sums.map(|s| s.reduce() * weight)
        })
        .reduce(
            || [F::ZERO; 3],
            |a, b| core::array::from_fn(|i| a[i] + b[i]),
        )
}

// The round message is already bound before this call. Reuse the
// curvature buffer for the next round's values.
fn fold_values(values: &[F], d: &mut [F], t: F) {
    let polar = t * (F::ONE + t);
    if values.is_empty() {
        d.par_iter_mut()
            .with_min_len(1024)
            .for_each(|v| *v *= polar);
    } else {
        d.par_iter_mut()
            .zip_eq(values.par_chunks_exact(2))
            .with_min_len(1024)
            .for_each(|(v, pair)| {
                *v = pair[0] + t * (pair[0] + pair[1]) + polar * *v;
            });
    }
}

type TranscriptResult = (Reduction, Vec<F>);
type Reduced = (TranscriptResult, BlockRows);
pub(super) fn prove_inner(
    mut challenge: impl FnMut(&[F]) -> F,
    read: impl Fn(usize, usize) -> u64 + Sync,
    active: usize,
    call_log: usize,
    block_log: Option<usize>,
) -> Result<Reduced> {
    let zero_pad = block_log.is_some();

    let mut columns = planes(&read, active, call_log, zero_pad);
    let zeros = vec![[0, 0]; CARRY_BITS];
    let mut dense = Vec::new();
    let mut blocks = Vec::new();
    let mut reduction = Reduction::new(
        challenge(&[]),
        (0..call_log).map(|_| challenge(&[])).collect(),
    );
    // The witness builder checks all Boolean rows. Each starts at zero.
    let mut values = Vec::new();
    let mut messages = Vec::with_capacity(3 * call_log);
    for i in 0..call_log {
        if zero_pad && i == DENSE_LOG {
            columns.clear();
            dense = dense_rows(&read, active, &reduction.point);
        }
        if block_log == Some(i) {
            blocks = dense.clone();
        }
        let pairs = 1 << (call_log - i - 1);
        let mut d = if dense.is_empty() {
            let mut p: Vec<_> = columns.iter().map(Vec::as_slice).collect();
            let pad = if zero_pad {
                zeros.as_slice()
            } else {
                p[p.len() - 1]
            };
            p.resize((1 << call_log) / 64, pad);
            curvature(
                &p,
                &reduction.weights[..CARRY_BITS],
                &reduction.point,
                pairs,
                active + usize::from(zero_pad),
            )
        } else {
            dense_curvature(&dense, &reduction.weights, pairs)
        };
        let coeff = coefficients(&reduction.selector[i + 1..], &values, &d);
        let t = challenge(&coeff);
        if !dense.is_empty() {
            fold_dense(&mut dense, t);
        }
        reduction.round(coeff, t)?;
        messages.extend(coeff);
        if pairs > 1 {
            fold_values(&values, &mut d, t);
            values = d;
        }
    }
    let mut rows = BlockRows::default();
    if let Some(log) = block_log {
        // The last dense row is already the evaluation at reduction.point.
        // Drop the selector coordinate, which the embedding computes separately.
        let mut folded = dense.pop().expect("a nonempty trace has a final row");
        folded.truncate(USED_BITS);
        if log == call_log {
            blocks.push(folded.clone());
        }
        for row in &mut blocks {
            row.truncate(USED_BITS);
        }
        rows = BlockRows { blocks, folded };
    }
    Ok(((reduction, messages), rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factored_round_matches_direct_polynomial() {
        let mut seed = 0x2267_99aa_dd57_0739u64;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut scalar = || F::new(random(), random(), random());
        for log in [0, 1, 8, 9, 10, 11, 14] {
            let n = 1 << log;
            let selector: Vec<_> = (0..log).map(|_| scalar()).collect();
            let eq = eq_table_serial(&selector);
            let d: Vec<_> = (0..n).map(|_| scalar()).collect();
            let t = scalar();
            for first in [true, false] {
                let values: Vec<_> = if first {
                    Vec::new()
                } else {
                    (0..2 * n).map(|_| scalar()).collect()
                };
                let actual = coefficients(&selector, &values, &d);
                let mut folded = d.clone();
                fold_values(&values, &mut folded, t);
                let mut expected = [F::ZERO; 3];
                for j in 0..n {
                    let (a, b) = if first {
                        (F::ZERO, F::ZERO)
                    } else {
                        (values[2 * j], values[2 * j + 1])
                    };
                    expected[0] += eq[j] * a;
                    expected[1] += eq[j] * (a + b + d[j]);
                    expected[2] += eq[j] * d[j];
                    assert_eq!(folded[j], a + t * (a + b + (F::ONE + t) * d[j]));
                }
                assert_eq!(actual, expected, "log={log}, first={first}");
            }
        }
    }

    #[test]
    fn dense_rows_match_direct_evaluation() {
        let point: Vec<_> = (1..=10).map(|i| F::new(7 * i, i * i, 11 * i)).collect();
        // Exercise partial and complete bytes, full blocks, and the
        // zero sibling in a tree with an odd number of blocks.
        let size = 1 << DENSE_LOG;
        for active in [
            size + 1,
            size + 7,
            size + 8,
            size + 9,
            size + 17,
            size + 32,
            size + 33,
            2 * size - 1,
            2 * size,
            2 * size + 1,
        ] {
            let read = |i: usize, j: usize| {
                if i >= active {
                    return 0;
                }
                let x = (1 + i * 257 + j) as u64;
                x.wrapping_mul(0x9e37_79b9_7f4a_7c15)
                    .rotate_left((i % 64) as u32)
            };
            let mut rows = dense_rows(read, active, &point[..DENSE_LOG]);
            let mut depth = DENSE_LOG;
            loop {
                let eq = eq_table_serial(&point[..depth]);
                for (block, row) in rows.iter().enumerate() {
                    let base = block * eq.len();
                    let n = (active - base).min(eq.len());
                    assert_eq!(row[USED_BITS], eq[..n].iter().copied().sum::<F>());
                    // Include both strip boundaries and the final word.
                    for word in [0, 7, 8, 63, 64, 127, 128, USED_BITS / 64 - 1] {
                        for bit in [0, 1, 7, 8, 31, 63] {
                            let expected: F = (0..n)
                                .filter(|&i| read(base + i, word) >> bit & 1 != 0)
                                .map(|i| eq[i])
                                .sum();
                            assert_eq!(
                                row[word * 64 + bit],
                                expected,
                                "active={active} depth={depth} block={block} word={word} bit={bit}"
                            );
                        }
                    }
                }
                if rows.len() == 1 {
                    break;
                }
                fold_dense(&mut rows, point[depth]);
                depth += 1;
            }
        }
    }

    // Independent direct dot products on the original Boolean planes.
    // Exercise all offsets within each u64, including a partially filled
    // chunk and striping across gates in the last 16/32-lane rounds.
    #[test]
    fn packed_rounds_match_direct_products() {
        let mut seed = 0x1c2d_3e4f_5a6b_7890u64;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let gates = 333;
        let data: Vec<Vec<Pair>> = (0..16)
            .map(|_| (0..gates).map(|_| [random(), random()]).collect())
            .collect();
        let mut scalar = || F::new(random(), random(), random());
        let weights: Vec<_> = (0..gates).map(|_| scalar()).collect();
        let point: Vec<_> = (0..5).map(|_| scalar()).collect();
        for active in [561usize, 1024] {
            let mut masked = data.clone();
            for (i, chunk) in masked.iter_mut().enumerate() {
                let used = active.saturating_sub(i * 64).min(64);
                let mask = ((1u128 << used) - 1) as u64;
                for [x, y] in chunk {
                    *x &= mask;
                    *y &= mask;
                }
            }
            let planes: Vec<_> = masked.iter().map(Vec::as_slice).collect();
            for depth in 0..=5 {
                let prefix = &point[..depth];
                let eq = eq_table_serial(prefix);
                let width = eq.len();
                let pairs = 512 / width;
                let out = curvature(&planes, &weights, prefix, pairs, active + 1);
                for (i, &actual) in out.iter().enumerate() {
                    let offset = i * 2 * width;
                    let eval = |bits: u64| -> F {
                        let selected = |lane| (bits >> (offset % 64 + lane)) & 1u64 != 0;
                        eq.iter()
                            .enumerate()
                            .filter_map(|(j, &w)| (selected(j) != selected(j + width)).then_some(w))
                            .sum()
                    };
                    let expected: F = planes[offset / 64]
                        .iter()
                        .zip(&weights)
                        .map(|(&[x, y], &w)| w * eval(x) * eval(y))
                        .sum();
                    assert_eq!(actual, expected, "active={active} depth={depth} pair={i}");
                }
            }
        }
    }
}
