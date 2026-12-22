//! Batch the challenge-independent products for the first four rounds.
//! For each 64 calls, the first two rounds need 32 + 3*16 binary sums.
//! Rounds two and three need 8 + 3*4 products of four-bit evaluations.
//! Each such product can be interpolated from nine binary sums. This
//! leaves 260 sums per group of 64 calls. BitFold computes
//! 256 sums in four words. A 16-entry histogram holds the last four.
//!
//! The table is local to one reduction. All challenges still come from
//! the original transcript, after absorbing each round's coefficients.
use super::{Bucket, CARRY_BITS, F, Pair, PlaneSums, bit_sums, quartet_products};
use crate::circuit::for_each_wire;
use primitives::bit_fold::BitFold;
use rayon::prelude::*;

pub(super) const GATES: usize = 512;
const _: () = assert!(CARRY_BITS.is_multiple_of(GATES));
type Sums = [[F; 64]; 4];
type Tail = [Bucket; 16];
pub(super) type Group = [[F; 9]; 5];

#[derive(PartialEq, Debug)]
pub(super) struct Nibbles(Box<[Group; 4]>);

#[cfg(test)]
impl Nibbles {
    pub(super) fn groups(&self) -> &[Group; 4] {
        &self.0
    }
}

pub(super) fn prepare(weights: &[F], planes: usize) -> Option<Vec<BitFold>> {
    // The setup cost dominates on short traces. Other targets retain the
    // histogram path. Tests also exercise the portable BitFold kernel.
    (cfg!(all(
        target_arch = "x86_64",
        target_feature = "avx2",
        target_feature = "gfni"
    )) && planes >= 128)
        .then(|| weights.par_chunks_exact(GATES).map(BitFold::new).collect())
}

// Each 16-call group consists of nibbles A, B, C, D. The new nibbles
// are A+C, B+D, A+B, C+D in increasing bit order. The low nibble of
// the second word is A+B+C+D. See Buckets.column_inputs.
#[inline(always)]
fn inputs(x: u64) -> (u64, u64) {
    let a = x ^ (x >> 4);
    let b = x ^ (x >> 8);
    let packed = (b & 0x00ff_00ff_00ff_00ff)
        | ((a & 0x000f_000f_000f_000f) << 8)
        | ((a & 0x0f00_0f00_0f00_0f00) << 4);
    (packed, a ^ (a >> 8))
}

// In each nibble of the fourth word, bits zero and one hold the two
// sets of mixed products. The four high pairs hold the singles and
// pair products of the fifth nibble. Its mixed product goes to the key.
#[inline(always)]
fn combine(m: u64, n: u64, singles: u64, pairs: u64) -> u64 {
    (m & 0x1111_1111_1111_1111)
        | ((n & 0x1111_1111_1111_1111) << 1)
        | ((singles & 0x0003_0003_0003_0003) << 2)
        | ((singles & 0x000c_000c_000c_000c) << 4)
        | ((pairs & 0x0003_0003_0003_0003) << 10)
        | ((pairs & 0x000c_000c_000c_000c) << 12)
}

#[inline(always)]
pub(super) fn masks([x, y]: Pair) -> ([u64; 4], u64) {
    let (u, a) = inputs(x);
    let (v, b) = inputs(y);
    let (first, m) = quartet_products(x, y);
    let (pairs, n) = quartet_products(u, v);
    let (last, o) = quartet_products(a, b);
    ([first, pairs, u & v, combine(m, n, a & b, last)], o)
}

#[inline(always)]
fn tail_key(mixed: u64) -> usize {
    // Copy bits 0, 16, 32 and 48 to bits 48..52.
    let bits = mixed & 0x0001_0001_0001_0001;
    ((bits.wrapping_mul(0x0001_0002_0004_0008) >> 48) & 15) as usize
}

// Transpose eight gates at a time. Each byte of a column now selects
// eight gate weights. Sum all tiles before any interpolation.
#[inline(never)]
fn tile(chunk: &[Pair], weights: &[F], fold: &BitFold, sums: &mut Sums, tail: &mut Tail) {
    let mut columns = [[[0u8; 64]; GATES / 8]; 4];
    for (j, gates) in chunk.as_chunks::<8>().0.iter().enumerate() {
        let mut keys = [[[0u8; 8]; 8]; 4];
        let mut mixed = [0; 8];
        for (k, &gate) in gates.iter().enumerate() {
            let (words, bits) = masks(gate);
            mixed[k] = bits;
            for (slot, word) in keys.iter_mut().zip(words) {
                slot[k] = word.to_le_bytes();
            }
        }
        for (i, bits) in mixed.into_iter().enumerate() {
            tail[tail_key(bits)].add(weights[8 * j + i]);
        }
        for (src, dst) in keys.iter().zip(&mut columns) {
            primitives::bits::bit_transpose_64bytes(
                src.as_flattened().try_into().unwrap(),
                &mut dst[j],
            );
        }
    }
    for (sum, column) in sums.iter_mut().zip(&columns) {
        let mut partial = [F::ZERO; 64];
        fold.fold_columns(column, &mut partial);
        for (d, v) in sum.iter_mut().zip(partial) {
            *d += v;
        }
    }
}

fn unpack(sums: Sums, mut tail: Tail) -> PlaneSums {
    let mut rest = [F::ZERO; 4];
    bit_sums(&mut tail, &mut rest);
    unpack_sums(sums, rest)
}

/// The plane's sums from the bit sums of its four key words and of the tail's four bits.
pub(super) fn unpack_sums([first_pairs, pairs, single, a]: Sums, rest: [F; 4]) -> PlaneSums {
    let first = core::array::from_fn(|i| first_pairs[2 * i]);
    let products =
        core::array::from_fn(|i| [first_pairs[4 * i + 1], first_pairs[4 * i + 3], a[4 * i]]);
    let groups = core::array::from_fn(|i| {
        let j = 16 * i;
        let nibble = |k: usize| {
            let p = j + 4 * k;
            [
                single[p],
                single[p + 1],
                single[p + 2],
                single[p + 3],
                pairs[p],
                pairs[p + 1],
                pairs[p + 2],
                pairs[p + 3],
                a[p + 1],
            ]
        };
        let mixed = [
            a[j + 2],
            a[j + 3],
            a[j + 6],
            a[j + 7],
            a[j + 10],
            a[j + 11],
            a[j + 14],
            a[j + 15],
            rest[i],
        ];
        [nibble(2), nibble(3), nibble(0), nibble(1), mixed]
    });
    PlaneSums {
        first,
        products,
        extra: Some(Nibbles(Box::new(groups))),
    }
}

#[inline(never)]
pub(super) fn plane(
    bits: &[u64],
    mask: u64,
    pairs: &mut [Pair],
    folds: &[BitFold],
    weights: &[F],
) -> PlaneSums {
    let mut sums = [[F::ZERO; 64]; 4];
    let mut tail = [Bucket::default(); 16];
    for_each_wire(bits, mask, |i, g| {
        debug_assert_eq!(g.x & g.y, g.z);
        if i < CARRY_BITS {
            pairs[i] = [g.x, g.y];
            if (i + 1).is_multiple_of(GATES) {
                let span = i + 1 - GATES..i + 1;
                tile(
                    &pairs[span.clone()],
                    &weights[span],
                    &folds[i / GATES],
                    &mut sums,
                    &mut tail,
                );
            }
        }
    });
    unpack(sums, tail)
}

// The two low-coordinate challenges have now been sampled. Interpolate
// the three products for the first one, then combine those for the second.
// This is Buckets.nine_columns applied to each pair of nibbles.
impl Nibbles {
    pub(super) fn evaluate(&self, r: F, s: F, dst: &mut [F], products: &mut [[F; 3]; 16]) {
        let eval = |l: F, h: F, m: F, t: F| l + t * (l + h + (F::ONE + t) * m);
        for ((v, out), group) in dst
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(products)
            .zip(self.0.iter())
        {
            let [p, q, lo, hi, mix] = group.map(|[a, b, c, d, ab, ac, cd, bd, all]| {
                eval(
                    eval(a, b, ab, r),
                    eval(c, d, cd, r),
                    eval(ac, bd, all, r),
                    s,
                )
            });
            *v = [p, q];
            *out = [lo, hi, mix];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Histograms, nibble_and_byte_sums, nibble_products};
    use super::*;

    #[test]
    fn four_rounds_match_both_histograms() {
        let mut state = 0x2267_99aa_dd57_0739u64;
        let mut random = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let weights: Vec<F> = (0..2 * GATES)
            .map(|_| F::new(random(), random(), random()))
            .collect();
        let folds: Vec<_> = weights
            .as_chunks::<GATES>()
            .0
            .iter()
            .map(|w| BitFold::new(w))
            .collect();
        for active in [1, 2, 3, 4, 7, 8, 15, 16, 17, 32, 61, 63, 64] {
            let mask = ((1u128 << active) - 1) as u64;
            let gates: Vec<Pair> = weights
                .iter()
                .map(|_| [random() & mask, random() & mask])
                .collect();
            let mut histogram = Histograms::new();
            for (&[x, y], &w) in gates.iter().zip(&weights) {
                histogram.add(x, y, w);
            }
            let reference = histogram.finish();
            let mut sums = [[F::ZERO; 64]; 4];
            let mut tail = [Bucket::default(); 16];
            for ((part, fold), ws) in gates
                .as_chunks::<GATES>()
                .0
                .iter()
                .zip(&folds)
                .zip(weights.as_chunks::<GATES>().0)
            {
                tile(part, ws, fold, &mut sums, &mut tail);
            }
            let mut folded = unpack(sums, tail);
            assert_eq!(folded.first, reference.first);
            assert_eq!(folded.products, reference.products);
            let extra = folded.extra.unwrap();
            for [r, s] in [
                [F::ZERO, F::ZERO],
                [F::ZERO, F::ONE],
                [F::ONE, F::ZERO],
                [F::ONE, F::ONE],
                [
                    F::new(random(), random(), random()),
                    F::new(random(), random(), random()),
                ],
            ] {
                let products = nibble_products(&[r, s]);
                let mut out = [F::ZERO; 8];
                extra.evaluate(r, s, &mut out, &mut folded.products);
                for i in 0..4 {
                    let [p, q, lo, hi, mixed] =
                        nibble_and_byte_sums(&gates, &weights, &products, 16 * i);
                    assert_eq!(out[2 * i..2 * i + 2], [p, q]);
                    assert_eq!(folded.products[i], [lo, hi, mixed]);
                }
            }
        }
    }

    #[test]
    fn all_nibble_products_select_the_right_bits() {
        // Vary one operand position at a time in all four 16-call groups.
        // Every difference sees all 256 operand pairs against other bits
        // that are fixed within each sweep and different between groups.
        for seed in 0..1024u64 {
            let spread = |nibble: u64| (nibble * 0x0001_0001_0001_0001) << (4 * (seed / 256));
            let x = 0x0c91_51a8_2f37_4bed ^ spread(seed & 15);
            let y = 0xead4_3cf5_b920_6178 ^ spread((seed >> 4) & 15);
            let (words, bits) = masks([x, y]);
            let mut sums = [[F::ZERO; 64]; 4];
            let mut tail = [Bucket::default(); 16];
            tail[tail_key(bits)].add(F::ONE);
            for (s, m) in sums.iter_mut().zip(words) {
                *s = core::array::from_fn(|j| if m >> j & 1 == 1 { F::ONE } else { F::ZERO });
            }
            let groups = unpack(sums, tail).extra.unwrap();
            for (j, g) in groups.0.iter().enumerate() {
                let diffs = |w: u64| {
                    let w = w >> (16 * j);
                    let [a, b, c, d] = [0, 4, 8, 12].map(|k| (w >> k) & 15u64);
                    [a ^ b, c ^ d, a ^ c, b ^ d, a ^ b ^ c ^ d]
                };
                for ((&actual, a), b) in g.iter().zip(diffs(x)).zip(diffs(y)) {
                    let expected = [1u64, 2, 4, 8, 3, 5, 12, 10, 15].map(|bits| {
                        if (a & bits).count_ones() % 2 == 1 && (b & bits).count_ones() % 2 == 1 {
                            F::ONE
                        } else {
                            F::ZERO
                        }
                    });
                    assert_eq!(actual, expected);
                }
            }
        }
    }
}
