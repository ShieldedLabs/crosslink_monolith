//! Eight 32-bit lanes on NEON: the vector step of the word-sliced key
//! computation and of the adder operands, where eight adders or eight calls
//! travel together.

use core::arch::aarch64::*;

/// Eight `u32` lanes in two NEON registers.
#[derive(Clone, Copy)]
pub struct U32x8(uint32x4_t, uint32x4_t);

impl Default for U32x8 {
    #[inline(always)]
    fn default() -> Self {
        // SAFETY: NEON is part of every aarch64 target.
        unsafe { Self(vdupq_n_u32(0), vdupq_n_u32(0)) }
    }
}

impl U32x8 {
    /// Lanes of this type.
    pub const N: usize = 8;

    #[inline(always)]
    pub fn load(v: &[u32; 8]) -> Self {
        // SAFETY: the array holds eight readable u32.
        unsafe { Self(vld1q_u32(v.as_ptr()), vld1q_u32(v.as_ptr().add(4))) }
    }

    #[inline(always)]
    pub fn store(self, v: &mut [u32; 8]) {
        // SAFETY: the array holds eight writable u32.
        unsafe {
            vst1q_u32(v.as_mut_ptr(), self.0);
            vst1q_u32(v.as_mut_ptr().add(4), self.1);
        }
    }

    #[inline(always)]
    pub fn to_array(self) -> [u32; 8] {
        let mut v = [0; 8];
        self.store(&mut v);
        v
    }

    #[inline(always)]
    pub fn splat(x: u32) -> Self {
        // SAFETY: NEON is part of every aarch64 target.
        unsafe { Self(vdupq_n_u32(x), vdupq_n_u32(x)) }
    }

    #[inline(always)]
    pub fn xor(self, o: Self) -> Self {
        // SAFETY: NEON is part of every aarch64 target.
        unsafe { Self(veorq_u32(self.0, o.0), veorq_u32(self.1, o.1)) }
    }

    #[inline(always)]
    pub fn and(self, o: Self) -> Self {
        // SAFETY: NEON is part of every aarch64 target.
        unsafe { Self(vandq_u32(self.0, o.0), vandq_u32(self.1, o.1)) }
    }

    /// Each lane shifted up by one.
    #[inline(always)]
    pub fn shl1(self) -> Self {
        // SAFETY: NEON is part of every aarch64 target.
        unsafe { Self(vshlq_n_u32::<1>(self.0), vshlq_n_u32::<1>(self.1)) }
    }

    /// Each lane rotated right by `r` bits, `0 < r < 32`.
    #[inline(always)]
    pub fn rotate_right(self, r: u32) -> Self {
        // SAFETY: NEON is part of every aarch64 target.
        unsafe {
            let right = vdupq_n_s32(-(r as i32));
            let left = vdupq_n_s32(32 - r as i32);
            let rot = |v: uint32x4_t| vorrq_u32(vshlq_u32(v, right), vshlq_u32(v, left));
            Self(rot(self.0), rot(self.1))
        }
    }

    /// Lanes selected by the bits of `mask` keep `value`, the rest are zero.
    #[inline(always)]
    pub fn select(mask: u64, value: u32) -> Self {
        let m = |i: u32| if (mask >> i) & 1 == 1 { value } else { 0 };
        Self::load(&[m(0), m(1), m(2), m(3), m(4), m(5), m(6), m(7)])
    }

    /// The set bits of all eight lanes.
    #[inline(always)]
    pub fn popcount_sum(self) -> u32 {
        // SAFETY: NEON is part of every aarch64 target.
        unsafe {
            let c0 = vcntq_u8(vreinterpretq_u8_u32(self.0));
            let c1 = vcntq_u8(vreinterpretq_u8_u32(self.1));
            u32::from(vaddlvq_u8(vaddq_u8(c0, c1)))
        }
    }
}

/// `rows[k][i] = slice[i].lane(k)`: 32 vectors of 8 adders to 8 adder rows.
#[inline(always)]
pub fn transpose_8x32(slice: &[U32x8; 32], rows: &mut [[u32; 32]; 8]) {
    // SAFETY: NEON is part of every aarch64 target; the stores are in bounds.
    unsafe {
    for (q, group) in slice.as_chunks::<4>().0.iter().enumerate() {
        for half in 0..2 {
            let [a, b, c, d] = [0, 1, 2, 3].map(|j| if half == 0 { group[j].0 } else { group[j].1 });
            // 4x4 transpose of 32-bit lanes.
            let ab_lo = vzip1q_u32(a, b);
            let ab_hi = vzip2q_u32(a, b);
            let cd_lo = vzip1q_u32(c, d);
            let cd_hi = vzip2q_u32(c, d);
            let r0 = vreinterpretq_u32_u64(vzip1q_u64(vreinterpretq_u64_u32(ab_lo), vreinterpretq_u64_u32(cd_lo)));
            let r1 = vreinterpretq_u32_u64(vzip2q_u64(vreinterpretq_u64_u32(ab_lo), vreinterpretq_u64_u32(cd_lo)));
            let r2 = vreinterpretq_u32_u64(vzip1q_u64(vreinterpretq_u64_u32(ab_hi), vreinterpretq_u64_u32(cd_hi)));
            let r3 = vreinterpretq_u32_u64(vzip2q_u64(vreinterpretq_u64_u32(ab_hi), vreinterpretq_u64_u32(cd_hi)));
            for (k, r) in [r0, r1, r2, r3].into_iter().enumerate() {
                vst1q_u32(rows[4 * half + k].as_mut_ptr().add(4 * q), r);
            }
        }
    }
    }
}


/// `out[j].lane(i) = v[i].lane(j)`.
#[inline(always)]
pub fn transpose_8x8(v: &[U32x8; 8]) -> [U32x8; 8] {
    // SAFETY: NEON is part of every aarch64 target.
    unsafe {
        let t4 = |a: uint32x4_t, b: uint32x4_t, c: uint32x4_t, d: uint32x4_t| {
            let ab_lo = vzip1q_u32(a, b);
            let ab_hi = vzip2q_u32(a, b);
            let cd_lo = vzip1q_u32(c, d);
            let cd_hi = vzip2q_u32(c, d);
            [
                vreinterpretq_u32_u64(vzip1q_u64(vreinterpretq_u64_u32(ab_lo), vreinterpretq_u64_u32(cd_lo))),
                vreinterpretq_u32_u64(vzip2q_u64(vreinterpretq_u64_u32(ab_lo), vreinterpretq_u64_u32(cd_lo))),
                vreinterpretq_u32_u64(vzip1q_u64(vreinterpretq_u64_u32(ab_hi), vreinterpretq_u64_u32(cd_hi))),
                vreinterpretq_u32_u64(vzip2q_u64(vreinterpretq_u64_u32(ab_hi), vreinterpretq_u64_u32(cd_hi))),
            ]
        };
        // Quadrants: rows 0-3 / 4-7 by lanes 0-3 / 4-7.
        let a = t4(v[0].0, v[1].0, v[2].0, v[3].0);
        let b = t4(v[0].1, v[1].1, v[2].1, v[3].1);
        let c = t4(v[4].0, v[5].0, v[6].0, v[7].0);
        let d = t4(v[4].1, v[5].1, v[6].1, v[7].1);
        core::array::from_fn(|j| if j < 4 { U32x8(a[j], c[j]) } else { U32x8(b[j - 4], d[j - 4]) })
    }
}

/// The sixteen parity bits of one tile row: bit `i` is
/// `((counts[i] + a_total + corr[i]) >> 1) & 1`.
#[inline(always)]
pub fn row_parities(counts: &[u32; 16], a_total: u32, corr: &[u32; 16]) -> u16 {
    // SAFETY: NEON is part of every aarch64 target; the arrays hold 16 u32.
    unsafe {
        let a = vdupq_n_u32(a_total);
        let one = vdupq_n_u32(1);
        let lane = |i: usize| {
            let c = vld1q_u32(counts.as_ptr().add(4 * i));
            let k = vld1q_u32(corr.as_ptr().add(4 * i));
            vandq_u32(vshrq_n_u32::<1>(vaddq_u32(vaddq_u32(c, a), k)), one)
        };
        let lo = vcombine_u16(vmovn_u32(lane(0)), vmovn_u32(lane(1)));
        let hi = vcombine_u16(vmovn_u32(lane(2)), vmovn_u32(lane(3)));
        let bytes = vcombine_u8(vmovn_u16(lo), vmovn_u16(hi));
        let weights: [u8; 16] = [1, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128];
        let w = vmulq_u8(bytes, vld1q_u8(weights.as_ptr()));
        let low = u16::from(vaddv_u8(vget_low_u8(w)));
        let high = u16::from(vaddv_u8(vget_high_u8(w)));
        low | (high << 8)
    }
}


/// One stage of a bit-matrix transpose on 64-bit rows: swap the `STEP`-bit blocks
/// above the diagonal of each `2 * STEP` square with those below.
#[inline(always)]
unsafe fn transpose_stage<const STEP: i32>(v: &mut [uint64x2_t; 32], mask: u64) {
    // SAFETY: NEON is part of every aarch64 target.
    unsafe {
        let m = vdupq_n_u64(mask);
        let step = STEP as usize;
        for block in v.chunks_exact_mut(2 * step) {
            let (lo, hi) = block.split_at_mut(step);
            for (a, b) in lo.iter_mut().zip(hi) {
                let diff = vandq_u64(veorq_u64(vshrq_n_u64::<STEP>(*a), *b), m);
                *a = veorq_u64(*a, vshlq_n_u64::<STEP>(diff));
                *b = veorq_u64(*b, diff);
            }
        }
    }
}

/// From the 64 calls' words of eight adders to the gates' call bits:
/// `out[k][i]` has bit `c` set when bit `i` of `cols[c]`'s lane `k` is.
///
/// Two adders travel in the two 64-bit lanes of a register. The 64 call
/// rows of 32 gate bits fold into 32 rows of 64 bits first, then five
/// stages of the usual block-swapping transpose finish the job.
pub fn calls_to_gates(cols: &[U32x8; 64], out: &mut [[u64; 32]; 8]) {
    // SAFETY: NEON is part of every aarch64 target; every store is in bounds.
    unsafe {
        for pair in 0..4 {
            let lanes = |c: usize| -> uint64x2_t {
                let r = if pair < 2 { cols[c].0 } else { cols[c].1 };
                let h = if pair % 2 == 0 { vget_low_u32(r) } else { vget_high_u32(r) };
                vmovl_u32(h)
            };
            // The stage of step 32 on rows with zero high halves: row c takes
            // row c + 32 above its own bits, and rows 32..64 become zero.
            let mut v: [uint64x2_t; 32] = core::array::from_fn(|c| vorrq_u64(lanes(c), vshlq_n_u64::<32>(lanes(c + 32))));
            transpose_stage::<16>(&mut v, 0x0000_ffff_0000_ffff);
            transpose_stage::<8>(&mut v, 0x00ff_00ff_00ff_00ff);
            transpose_stage::<4>(&mut v, 0x0f0f_0f0f_0f0f_0f0f);
            transpose_stage::<2>(&mut v, 0x3333_3333_3333_3333);
            transpose_stage::<1>(&mut v, 0x5555_5555_5555_5555);
            for (i, row) in v.iter().enumerate() {
                out[2 * pair][i] = vgetq_lane_u64::<0>(*row);
                out[2 * pair + 1][i] = vgetq_lane_u64::<1>(*row);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lanes_match_scalar_operations() {
        let a: [u32; 8] = core::array::from_fn(|i| (i as u32 + 1).wrapping_mul(0x9e37_79b9));
        let b: [u32; 8] = core::array::from_fn(|i| (i as u32 + 7).wrapping_mul(0x7f4a_7c15));
        let (va, vb) = (U32x8::load(&a), U32x8::load(&b));
        assert_eq!(va.xor(vb).to_array(), core::array::from_fn(|i| a[i] ^ b[i]));
        assert_eq!(va.and(vb).to_array(), core::array::from_fn(|i| a[i] & b[i]));
        assert_eq!(va.shl1().to_array(), a.map(|x| x << 1));
        for r in [7, 8, 12, 16] {
            assert_eq!(va.rotate_right(r).to_array(), a.map(|x| x.rotate_right(r)));
        }
        assert_eq!(va.popcount_sum(), a.iter().map(|x| x.count_ones()).sum());
        assert_eq!(U32x8::select(0b1010_0101, 9).to_array(), [9, 0, 9, 0, 0, 9, 0, 9]);
        let slice: [U32x8; 32] = core::array::from_fn(|i| U32x8::load(&core::array::from_fn(|k| (i * 8 + k) as u32)));
        let mut rows = [[0u32; 32]; 8];
        transpose_8x32(&slice, &mut rows);
        for k in 0..8 {
            for i in 0..32 {
                assert_eq!(rows[k][i], (i * 8 + k) as u32);
            }
        }
        let square: [U32x8; 8] = core::array::from_fn(|i| U32x8::load(&core::array::from_fn(|j| (i * 8 + j) as u32)));
        let t = transpose_8x8(&square);
        for j in 0..8 {
            assert_eq!(t[j].to_array(), core::array::from_fn(|i| (i * 8 + j) as u32));
        }
        let counts: [u32; 16] = core::array::from_fn(|i| (i as u32).wrapping_mul(0x1357_9bdf) ^ 0xf00d);
        let corr: [u32; 16] = core::array::from_fn(|i| (i as u32).wrapping_mul(0x8000_0003).wrapping_sub(10752));
        let expected = (0..16).fold(0u16, |acc, i| {
            acc | ((((counts[i].wrapping_add(77).wrapping_add(corr[i])) >> 1) & 1) as u16) << i
        });
        assert_eq!(row_parities(&counts, 77, &corr), expected);
    }

    #[test]
    fn calls_to_gates_transposes_every_bit() {
        let mut seed = 0x1234_5678_9abc_def1u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as u32
        };
        let words: [[u32; 8]; 64] = core::array::from_fn(|_| core::array::from_fn(|_| rnd()));
        let cols: [U32x8; 64] = words.map(|w| U32x8::load(&w));
        let mut out = [[0u64; 32]; 8];
        calls_to_gates(&cols, &mut out);
        for k in 0..8 {
            for i in 0..32 {
                let expected = (0..64).fold(0u64, |acc, c| acc | (u64::from((words[c][k] >> i) & 1) << c));
                assert_eq!(out[k][i], expected, "adder {k} gate {i}");
            }
        }
    }
}
