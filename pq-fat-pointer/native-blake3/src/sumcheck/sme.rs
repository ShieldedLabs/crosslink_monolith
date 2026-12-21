//! The first four rounds' 260 sums per plane on the Scalable Matrix Extension.
//!
//! `columns` derives the sums as bit sums of four key words and a four-bit
//! tail per gate. Each sum is a GF(2) product: the weights whose gates have
//! the key bit set, XORed. The `crosslink-sme` kernel accumulates all of them
//! as popcounts of 32-gate lanes, one adder per lane, so the keys are wanted
//! word-sliced: for each adder and key bit, the 32 gates' bits in one `u32`.
//!
//! The gate inputs come word-sliced for free. Gate `i` of an adder has
//! x = operand bit i + carry into bit i, so the 32 x inputs of a call's adder
//! are the operand word XOR the carry word shifted up by one, and the key
//! bits are products of XORs of those words over subsets of the 64 calls.
//! This repeats `columns::masks` with the roles of calls and gates swapped,
//! which the test checks bit for bit. The gate pairs the later rounds read
//! come from the same words by a NEON transpose, so the bit-sliced circuit
//! and the input transposes are not run at all on this path.
use super::{CARRY_BITS, F, Pair, PlaneSums};
use crate::USED_BITS;
use crate::circuit::{ADDS, Lanes, adder_operands};
#[cfg(target_arch = "aarch64")]
use crosslink_sme::lanes::U32x8;

/// Adders, each a group of 32 gates: one `BMOPA` lane.
const GROUPS: usize = ADDS;
const _: () = assert!(CARRY_BITS == GROUPS * 32);
/// Words of a call's witness the circuit reads.
pub(super) const USED_WORDS: usize = USED_BITS / 64;
const _: () = assert!(USED_WORDS * 64 == USED_BITS && USED_WORDS == 18 + ADDS / 2);
/// Adders per vector step of the key computation.
const LANES: usize = 8;
const _: () = assert!(GROUPS % LANES == 0);
/// Planes below which the per-transcript tables are not worth building.
const MIN_PLANES: usize = 64;

#[cfg(target_arch = "aarch64")]
impl Lanes for U32x8 {
    #[inline(always)]
    fn zero() -> Self {
        U32x8::default()
    }
    #[inline(always)]
    fn xor(self, o: Self) -> Self {
        U32x8::xor(self, o)
    }
    #[inline(always)]
    fn and(self, o: Self) -> Self {
        U32x8::and(self, o)
    }
    #[inline(always)]
    fn shl1(self) -> Self {
        U32x8::shl1(self)
    }
    #[inline(always)]
    fn rotate_right(self, r: u32) -> Self {
        U32x8::rotate_right(self, r)
    }
    #[inline(always)]
    fn select(mask: u64, value: u32) -> Self {
        U32x8::select(mask, value)
    }
}

#[inline(always)]
fn xor<W: Lanes>(a: W, b: W) -> W {
    a.xor(b)
}

#[inline(always)]
fn and<W: Lanes>(a: W, b: W) -> W {
    a.and(b)
}

#[inline(always)]
fn xor4<W: Lanes>(a: W, b: W, c: W, d: W) -> W {
    xor(xor(a, b), xor(c, d))
}

// `quartet_products` with calls as the bit index of each lane's word:
// the adjacent and diagonal pair products of every quad of calls, and
// the product of the quad's XORs. Sixteen calls at a time, so the
// intermediates of a group stay in registers.
#[inline(always)]
fn quartet<W: Lanes>(x: &[W; 16], y: &[W; 16], out: &mut [W], mix: &mut [W; 4]) {
    for q in 0..4 {
        let [x0, x1, x2, x3] = [x[4 * q], x[4 * q + 1], x[4 * q + 2], x[4 * q + 3]];
        let [y0, y1, y2, y3] = [y[4 * q], y[4 * q + 1], y[4 * q + 2], y[4 * q + 3]];
        out[4 * q] = and(xor(x0, x1), xor(y0, y1));
        out[4 * q + 1] = and(xor(x0, x2), xor(y0, y2));
        out[4 * q + 2] = and(xor(x2, x3), xor(y2, y3));
        out[4 * q + 3] = and(xor(x1, x3), xor(y1, y3));
        mix[q] = and(xor4(x0, x1, x2, x3), xor4(y0, y1, y2, y3));
    }
}

// `columns::inputs`: for 16 calls with nibbles A, B, C, D, the sums
// A+C, B+D, A+B, C+D in that order, and A+B+C+D.
#[inline(always)]
fn nibbles<W: Lanes>(x: &[W; 16]) -> ([W; 16], [W; 4]) {
    let mut u = [W::zero(); 16];
    let mut all = [W::zero(); 4];
    for k in 0..4 {
        let [a, b, c, d] = [x[k], x[4 + k], x[8 + k], x[12 + k]];
        u[k] = xor(a, c);
        u[4 + k] = xor(b, d);
        u[8 + k] = xor(a, b);
        u[12 + k] = xor(c, d);
        all[k] = xor4(a, b, c, d);
    }
    (u, all)
}

/// The four key words and the tail bits of `LANES` adders, word-sliced:
/// `x[c]` holds the 32 x inputs of each adder in call `c`.
pub(super) fn key_words<W: Lanes>(x: &[W; 64], y: &[W; 64], words: &mut [[W; 64]; 4], tail: &mut [W; 4]) {
    for g in 0..4 {
        let xs: &[W; 16] = x[16 * g..16 * g + 16].try_into().unwrap();
        let ys: &[W; 16] = y[16 * g..16 * g + 16].try_into().unwrap();
        let mut m = [W::zero(); 4];
        let mut n = [W::zero(); 4];
        quartet(xs, ys, &mut words[0][16 * g..16 * g + 16], &mut m);
        let (u, ax) = nibbles(xs);
        let (v, ay) = nibbles(ys);
        quartet(&u, &v, &mut words[1][16 * g..16 * g + 16], &mut n);
        for c in 0..16 {
            words[2][16 * g + c] = and(u[c], v[c]);
        }
        let w = &mut words[3][16 * g..16 * g + 16];
        for q in 0..4 {
            w[4 * q] = m[q];
            w[4 * q + 1] = n[q];
        }
        let [a0, a1, a2, a3] = ax;
        let [b0, b1, b2, b3] = ay;
        w[2] = and(a0, b0);
        w[3] = and(a1, b1);
        w[6] = and(a2, b2);
        w[7] = and(a3, b3);
        w[10] = and(xor(a0, a1), xor(b0, b1));
        w[11] = and(xor(a0, a2), xor(b0, b2));
        w[14] = and(xor(a2, a3), xor(b2, b3));
        w[15] = and(xor(a1, a3), xor(b1, b3));
        tail[g] = and(xor4(a0, a1, a2, a3), xor4(b0, b1, b2, b3));
    }
}

/// Per-transcript weight bits in the kernel's layout, with the popcount
/// corrections of the XNOR counts.
pub(super) struct Tables {
    weights: Vec<u32>,
    corr: [u32; 192],
}

#[cfg(target_arch = "aarch64")]
const SHAPE: crosslink_sme::Shape = crosslink_sme::Shape { groups: GROUPS };

#[cfg(target_arch = "aarch64")]
pub(super) fn prepare(weights: &[F], planes: usize) -> Option<Tables> {
    use rayon::prelude::*;
    if planes < MIN_PLANES || !crosslink_sme::available() {
        return None;
    }
    let weights = &weights[..CARRY_BITS];
    // Each group's 192 lane words, then the kernel's slice-major order.
    let groups: Vec<[u32; 192]> = (0..GROUPS)
        .into_par_iter()
        .map(|g| {
            let mut out = [0u32; 192];
            for (i, w) in weights[32 * g..32 * g + 32].iter().enumerate() {
                let limbs = w.to_limbs();
                for (t, o) in out.iter_mut().enumerate() {
                    *o |= (((limbs[t / 64] >> (t % 64)) & 1) as u32) << i;
                }
            }
            out
        })
        .collect();
    let mut table = vec![0u32; SHAPE.weights_len()];
    let mut counts = [0u32; 192];
    for (g, words) in groups.iter().enumerate() {
        for (t, &w) in words.iter().enumerate() {
            table[((t / 32) * GROUPS + g) * 32 + t % 32] = w;
            counts[t] += w.count_ones();
        }
    }
    Some(Tables {
        weights: table,
        corr: counts.map(|c| c.wrapping_sub((32 * GROUPS) as u32)),
    })
}

#[cfg(not(target_arch = "aarch64"))]
pub(super) fn prepare(_: &[F], _: usize) -> Option<Tables> {
    None
}

/// One worker's buffers.
pub(super) struct Workspace {
    /// The 64 calls' witness as 32-bit words, eight calls per vector:
    /// `calls[c / 8][k]` is word `k` of calls `c..c + 8`.
    #[cfg(target_arch = "aarch64")]
    calls: Vec<[U32x8; 2 * USED_WORDS]>,
    /// Gate inputs by adder chunk: `x[g / LANES][c]` holds adders
    /// `g..g + LANES` of call `c`, the key pass's operand order.
    #[cfg(target_arch = "aarch64")]
    x: Vec<[U32x8; 64]>,
    #[cfg(target_arch = "aarch64")]
    y: Vec<[U32x8; 64]>,
    keys: Vec<u32>,
    tail: Vec<u32>,
    counts: Vec<u32>,
}

impl Workspace {
    #[cfg(target_arch = "aarch64")]
    pub(super) fn new() -> Self {
        Self {
            calls: vec![[U32x8::default(); 2 * USED_WORDS]; 64 / CALL_LANES],
            x: vec![[U32x8::default(); 64]; GROUPS / LANES],
            y: vec![[U32x8::default(); 64]; GROUPS / LANES],
            keys: vec![0; SHAPE.keys_len()],
            tail: vec![0; SHAPE.tail_len()],
            counts: vec![0; SHAPE.counts_len()],
        }
    }

    /// Record word `word` of the plane's 64 calls before it is transposed.
    #[cfg(target_arch = "aarch64")]
    #[inline]
    pub(super) fn set_word(&mut self, word: usize, lanes: &[u64; 64]) {
        for (chunk, calls) in self.calls.iter_mut().zip(lanes.as_chunks::<CALL_LANES>().0) {
            chunk[2 * word] = U32x8::load(&calls.map(|v| v as u32));
            chunk[2 * word + 1] = U32x8::load(&calls.map(|v| (v >> 32) as u32));
        }
    }
}

/// Calls per operand pass.
const CALL_LANES: usize = 8;

// The 32 key words of one slice of LANES adders, adder-major, into the
// kernel's layout, counting the set bits of each key word on the way.
#[cfg(target_arch = "aarch64")]
#[inline(always)]
fn store_slice(keys: &mut [u32], base: usize, slice: &[U32x8; 32], counts: &mut [u32]) {
    let mut rows = [[0u32; 32]; LANES];
    crosslink_sme::lanes::transpose_8x32(slice, &mut rows);
    keys[base * 32..(base + LANES) * 32].copy_from_slice(rows.as_flattened());
    for (c, v) in counts.iter_mut().zip(slice) {
        *c += v.popcount_sum();
    }
}

/// The adders' operand words of the recorded calls, then the call-sliced gate
/// inputs the later rounds read: each gate's 64 calls in one word, as the
/// bit-sliced circuit would emit them.
#[cfg(target_arch = "aarch64")]
#[inline(never)]
pub(super) fn gate_pairs(mask: u64, ws: &mut Workspace, pairs: &mut [Pair]) {
    let mut x = [U32x8::default(); ADDS];
    let mut y = [U32x8::default(); ADDS];
    for (cc, words) in ws.calls.iter().enumerate() {
        let c0 = cc * CALL_LANES;
        let (io, carries) = words.split_at(36);
        adder_operands(io.try_into().unwrap(), carries.try_into().unwrap(), mask >> c0, &mut x, &mut y);
        // From eight calls per adder to eight adders per call.
        for (chunk, (xs, ys)) in x.as_chunks::<LANES>().0.iter().zip(y.as_chunks::<LANES>().0).enumerate() {
            ws.x[chunk][c0..c0 + CALL_LANES].copy_from_slice(&crosslink_sme::lanes::transpose_8x8(xs));
            ws.y[chunk][c0..c0 + CALL_LANES].copy_from_slice(&crosslink_sme::lanes::transpose_8x8(ys));
        }
    }
    let mut tx = [[0u64; 32]; LANES];
    let mut ty = [[0u64; 32]; LANES];
    for (chunk, (xs, ys)) in ws.x.iter().zip(&ws.y).enumerate() {
        crosslink_sme::lanes::calls_to_gates(xs, &mut tx);
        crosslink_sme::lanes::calls_to_gates(ys, &mut ty);
        let gates = &mut pairs[chunk * LANES * 32..(chunk + 1) * LANES * 32];
        for (k, (gx, gy)) in tx.iter().zip(&ty).enumerate() {
            for (i, pair) in gates[32 * k..32 * k + 32].iter_mut().enumerate() {
                *pair = [gx[i], gy[i]];
            }
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[inline(never)]
pub(super) fn plane(mask: u64, ws: &mut Workspace, pairs: &mut [Pair], tables: &Tables) -> PlaneSums {
    gate_pairs(mask, ws, pairs);
    let mut a = [0u32; 256];
    let mut a_tail = [0u32; 4];
    let mut words = [[U32x8::default(); 64]; 4];
    let mut tail = [U32x8::default(); 4];
    for (chunk, (xs, ys)) in ws.x.iter().zip(&ws.y).enumerate() {
        let g0 = chunk * LANES;
        key_words(xs, ys, &mut words, &mut tail);
        for (w, word) in words.iter().enumerate() {
            for (kp, slice) in word.as_chunks::<32>().0.iter().enumerate() {
                store_slice(
                    &mut ws.keys,
                    (w * 2 + kp) * GROUPS + g0,
                    slice,
                    &mut a[w * 64 + 32 * kp..w * 64 + 32 * kp + 32],
                );
            }
        }
        for (i, v) in tail.iter().enumerate() {
            let v = v.to_array();
            for (k, &bits) in v.iter().enumerate() {
                ws.tail[(g0 + k) * 16 + i] = bits;
            }
            a_tail[i] += v.iter().map(|b| b.count_ones()).sum::<u32>();
        }
    }
    crosslink_sme::plane_counts(SHAPE, &ws.keys, &ws.tail, &tables.weights, &mut ws.counts);
    unpack(&ws.counts, &a, &a_tail, &tables.corr)
}

#[cfg(target_arch = "aarch64")]
fn unpack(counts: &[u32], a: &[u32; 256], a_tail: &[u32; 4], corr: &[u32; 192]) -> PlaneSums {
    use crosslink_sme::lanes::row_parities;
    use crosslink_sme::{count_index, tail_count_index};
    let limbs = |index: &dyn Fn(usize) -> usize, a_total: u32| -> F {
        let mut limbs = [0u64; 3];
        for t in (0..192).step_by(16) {
            let i = index(t);
            let v = row_parities(counts[i..i + 16].try_into().unwrap(), a_total, corr[t..t + 16].try_into().unwrap());
            limbs[t / 64] |= u64::from(v) << (t % 64);
        }
        F::new(limbs[0], limbs[1], limbs[2])
    };
    let words: [[F; 64]; 4] = core::array::from_fn(|w| {
        core::array::from_fn(|b| limbs(&|t| count_index(GROUPS, w, b, t), a[w * 64 + b]))
    });
    let rest: [F; 4] = core::array::from_fn(|i| limbs(&|t| tail_count_index(i, t), a_tail[i]));
    super::columns::unpack_sums(words, rest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sumcheck::columns::masks;

    type L = [u32; LANES];

    // The word-sliced keys of LANES adders against `masks` on every gate.
    #[test]
    fn word_sliced_keys_match_the_gate_masks() {
        let mut seed = 0x5bd1_e995_7f4a_7c15u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..4 {
            let gates: Vec<Pair> = (0..32 * LANES).map(|_| [rnd(), rnd()]).collect();
            let mut x = [L::default(); 64];
            let mut y = [L::default(); 64];
            for (j, &[gx, gy]) in gates.iter().enumerate() {
                let (k, i) = (j / 32, j % 32);
                for c in 0..64 {
                    x[c][k] |= (((gx >> c) & 1) as u32) << i;
                    y[c][k] |= (((gy >> c) & 1) as u32) << i;
                }
            }
            let mut words = [[L::default(); 64]; 4];
            let mut tail = [L::default(); 4];
            key_words(&x, &y, &mut words, &mut tail);
            #[cfg(target_arch = "aarch64")]
            {
                let vx: [U32x8; 64] = x.map(|l| U32x8::load(&l));
                let vy: [U32x8; 64] = y.map(|l| U32x8::load(&l));
                let mut vw = [[U32x8::default(); 64]; 4];
                let mut vt = [U32x8::default(); 4];
                key_words(&vx, &vy, &mut vw, &mut vt);
                for w in 0..4 {
                    for b in 0..64 {
                        assert_eq!(vw[w][b].to_array(), words[w][b]);
                    }
                }
                for g in 0..4 {
                    assert_eq!(vt[g].to_array(), tail[g]);
                }
            }
            for (j, &gate) in gates.iter().enumerate() {
                let (k, i) = (j / 32, j % 32);
                let (expected, mixed) = masks(gate);
                for w in 0..4 {
                    for b in 0..64 {
                        assert_eq!(
                            (words[w][b][k] >> i) & 1,
                            ((expected[w] >> b) & 1) as u32,
                            "gate {j} word {w} bit {b}"
                        );
                    }
                }
                for g in 0..4 {
                    assert_eq!((tail[g][k] >> i) & 1, ((mixed >> (16 * g)) & 1) as u32, "gate {j} tail {g}");
                }
            }
        }
    }
}
