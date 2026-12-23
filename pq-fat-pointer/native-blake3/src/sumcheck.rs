//! Prove every full-adder and output relation at every call. For call index t,
//! F(t) = sum_j rho^j (x_j(t) y_j(t) + z_j(t)). Each wire is multilinear.
//! The sumcheck polynomial is eq(r,t) F(t), cubic in each variable. We
//! factor out the current equality coordinate, so each message is quadratic.

use crate::circuit::{TRIPLES, Triple, for_each_wire, for_each_wire_at, wires};
use crate::{CARRY_BITS, USED_BITS, WORDS};
use anyhow::{Result, ensure};
use primitives::field::{F192 as F, F192Unreduced};
#[cfg(test)]
use primitives::field::powers;
use primitives::multilinear::eq_table_serial;
use rayon::prelude::*;

fn reduction_weights(rho: F, count: usize) -> Vec<F> {
    let mut weights = Vec::with_capacity(count);
    let mut weight = F::ONE;
    let mut remaining = count;
    while remaining != 0 {
        weights.push(weight);
        weight *= rho;
        remaining -= 1;
    }
    weights
}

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
            weights: reduction_weights(rho, TRIPLES),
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
        self.claim = (coeff[2] * t + coeff[1]) * t + coeff[0];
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

#[cfg(any(test, target_feature = "gfni", target_arch = "aarch64"))]
mod columns;
#[cfg(any(test, all(target_arch = "x86_64", target_feature = "avx2", target_feature = "gfni")))]
mod projected;
#[cfg(any(test, target_arch = "aarch64"))]
mod sme;

struct PlaneSums {
    #[cfg(any(test, target_feature = "gfni", target_arch = "aarch64"))]
    extra: Option<columns::Nibbles>,
    first: [F; 32],
    // Low, high and mixed products for the next interpolation. Round
    // two reuses the first four slots after round one has consumed them.
    products: [[F; 3]; 16],
}

// Whether round two's products come from the pairs (the histogram path) rather
// than from the sums the fold or matrix paths stored.
fn round_two_reads_pairs(columns: &[PlaneSums]) -> bool {
    #[cfg(any(test, target_feature = "gfni", target_arch = "aarch64"))]
    {
        columns.iter().any(|c| c.extra.is_none())
    }
    #[cfg(not(any(test, target_feature = "gfni", target_arch = "aarch64")))]
    {
        let _ = columns;
        true
    }
}

// A field element has three u64 coefficients. On AVX2 and ARM64,
// align each bucket for one 256-bit or two 128-bit operations. The last
// word mirrors the third coefficient and stays out of the field arithmetic.
// Writing the update as one loop over the words lets the compiler emit the
// two vector loads, two XORs and two stores on ARM64.
const BUCKET_WORDS: usize = if cfg!(any(
    target_arch = "aarch64",
    all(target_arch = "x86_64", target_feature = "avx2")
)) {
    4
} else {
    3
};

#[derive(Clone, Copy, Default)]
#[repr(C)]
#[cfg_attr(
    any(
        target_arch = "aarch64",
        all(target_arch = "x86_64", target_feature = "avx2")
    ),
    repr(align(32))
)]
struct Bucket {
    words: [u64; BUCKET_WORDS],
}

impl Bucket {
    #[inline(always)]
    fn value(&self) -> F {
        F::new(self.words[0], self.words[1], self.words[2])
    }

    #[inline(always)]
    fn add(&mut self, weight: F) {
        let w = [weight.c0, weight.c1, weight.c2, weight.c2];
        for (dst, src) in self.words.iter_mut().zip(w) {
            *dst ^= src;
        }
    }
}

// One five-bit key for each four calls. Bits 0 and 2 hold the two
// adjacent-pair products. Bits 1, 3 and 4 are the low, high and mixed
// products for the next round. The two rounds now share 16 KiB of
// aligned buckets on AVX2.
#[cfg(any(test, not(target_arch = "aarch64")))]
struct Histograms([[Bucket; 32]; 16]);

#[inline(always)]
fn quartet_products(x: u64, y: u64) -> (u64, u64) {
    let adjacent = (x ^ (x >> 1)) & (y ^ (y >> 1));
    let x = x ^ (x >> 2);
    let y = y ^ (y >> 2);
    let diagonal = x & y;
    let mix = (x ^ (x >> 1)) & (y ^ (y >> 1));
    let packed = (adjacent & 0x5555_5555_5555_5555)
        | ((diagonal & 0x1111_1111_1111_1111) << 1)
        | ((diagonal & 0x2222_2222_2222_2222) << 2);
    (packed, mix)
}

#[cfg(any(test, not(target_arch = "aarch64")))]
impl Histograms {
    fn new() -> Self {
        Self([[Bucket::default(); 32]; 16])
    }

    #[inline(always)]
    fn add(&mut self, x: u64, y: u64, w: F) {
        let (packed, mix) = quartet_products(x, y);
        // Unpack alternate nibbles into bytes to make room for bit 4.
        let low = (packed & 0x0f0f_0f0f_0f0f_0f0f) | ((mix & 0x0101_0101_0101_0101) << 4);
        let high = ((packed >> 4) & 0x0f0f_0f0f_0f0f_0f0f) | (mix & 0x1010_1010_1010_1010);
        for ((pair, a), b) in self
            .0
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(low.to_le_bytes())
            .zip(high.to_le_bytes())
        {
            pair[0][usize::from(a & 31)].add(w);
            pair[1][usize::from(b & 31)].add(w);
        }
    }

    fn finish(mut self) -> PlaneSums {
        let mut first = [F::ZERO; 32];
        let mut products = [[F::ZERO; 3]; 16];
        for (i, bins) in self.0.iter_mut().enumerate() {
            let mut bits = [F::ZERO; 5];
            bit_sums(bins, &mut bits);
            first[2 * i] = bits[0];
            first[2 * i + 1] = bits[2];
            products[i] = [bits[1], bits[3], bits[4]];
        }
        PlaneSums {
            first,
            products,
            #[cfg(any(test, target_feature = "gfni", target_arch = "aarch64"))]
            extra: None,
        }
    }
}

// ARM64 uses eight keys for the adjacent and diagonal products,
// then two more for the sixteen mixed products. With 32-byte buckets
// the ten tables take 80 KiB and need ten updates per gate.
#[cfg(any(test, target_arch = "aarch64"))]
struct ByteHistograms([[Bucket; 256]; 10]);

#[cfg(any(test, target_arch = "aarch64"))]
impl ByteHistograms {
    fn new() -> Self {
        Self([[Bucket::default(); 256]; 10])
    }

    #[inline(always)]
    fn add(&mut self, x: u64, y: u64, w: F) {
        let (packed, mixed) = quartet_products(x, y);
        // Gather bits 0, 4, ... 60 into the low byte of each 32-bit half.
        let pairs = (mixed & 0x0101_0101_0101_0101) | ((mixed & 0x1010_1010_1010_1010) >> 3);
        let quads = (pairs | (pairs >> 6)) & 0x000f_000f_000f_000f;
        let octets = quads | (quads >> 12);
        for (table, key) in self.0[..8].iter_mut().zip(packed.to_le_bytes()) {
            table[usize::from(key)].add(w);
        }
        self.0[8][usize::from(octets as u8)].add(w);
        self.0[9][usize::from((octets >> 32) as u8)].add(w);
    }

    fn finish(mut self) -> PlaneSums {
        let mut bits = [[F::ZERO; 8]; 10];
        for (table, out) in self.0.iter_mut().zip(&mut bits) {
            bit_sums(table, out);
        }
        let bits = bits.as_flattened();
        PlaneSums {
            first: core::array::from_fn(|i| bits[2 * i]),
            products: core::array::from_fn(|i| [bits[4 * i + 1], bits[4 * i + 3], bits[64 + i]]),
            #[cfg(any(test, target_feature = "gfni", target_arch = "aarch64"))]
            extra: None,
        }
    }
}

// Return the sum of weights with each key bit set. At every step the
// upper half selects that bit, then adding it into the lower half
// marginalizes the bit for the remaining sums.
fn bit_sums(buckets: &mut [Bucket], out: &mut [F]) {
    debug_assert_eq!(buckets.len(), 1 << out.len());
    for (i, x) in out.iter_mut().enumerate().rev() {
        let (lo, hi) = buckets[..(2 << i)].split_at_mut(1 << i);
        *x = F::ZERO;
        for (a, &w) in lo.iter_mut().zip(hi.iter()) {
            *x += w.value();
            a.add(w.value());
        }
    }
}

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

// Give each worker local storage for short traces. At full size both
// representations share one contiguous allocation instead.
fn row_slices<'a, T: Clone + Default + Send + Sync>(
    storage: &'a mut [T],
    local: &'a mut Vec<Vec<T>>,
    rows: usize,
    width: usize,
) -> Vec<&'a mut [T]> {
    if storage.is_empty() {
        *local = (0..rows)
            .into_par_iter()
            .map(|_| vec![T::default(); width])
            .collect();
        local.iter_mut().map(Vec::as_mut_slice).collect()
    } else {
        storage[..rows * width].chunks_exact_mut(width).collect()
    }
}

// Keep large local tables in the leaf worker, never in every level of
// the parallel iterator's recursive splitter, including in LTO builds.
#[inline(never)]
fn plane_sums(bits: &[u64], mask: u64, pairs: &mut [Pair], weights: &[F]) -> PlaneSums {
    #[cfg(target_arch = "aarch64")]
    let mut hist = ByteHistograms::new();
    #[cfg(not(target_arch = "aarch64"))]
    let mut hist = Histograms::new();
    for_each_wire(bits, mask, |i, g| {
        debug_assert_eq!(g.x & g.y, g.z);
        if i < CARRY_BITS {
            pairs[i] = [g.x, g.y];
            hist.add(g.x, g.y, weights[i]);
        }
    });
    hist.finish()
}

#[cfg(test)]
fn planes(
    read: impl Fn(usize, usize) -> u64 + Sync,
    active: usize,
    zero_pad: bool,
    weights: &[F],
    storage: &mut [&mut [Pair]],
) -> Vec<PlaneSums> {
    let rows = storage.iter_mut().map(|r| Some(&mut **r)).collect();
    planes_from(read, 0, active, zero_pad, weights, rows)
}

// Only whole, zero-padded planes are handed to the GPU. Treat every pair
// as damaged even if the driver failed before the final reduction.
fn recover_prefix(
    read: impl Fn(usize, usize) -> u64 + Sync,
    active: usize,
    weights: &[F],
    storage: &mut [Pair],
) -> Vec<PlaneSums> {
    let rows = storage.chunks_exact_mut(CARRY_BITS).map(Some).collect();
    planes_from(read, 0, active, true, weights, rows)
}

/// Where a plane's gate pairs go: a kept row, or a worker's scratch that the
/// next plane overwrites when the pairs are recomputed later instead.
type PairRows<'a> = Vec<Option<&'a mut [Pair]>>;

// The planes from `first_plane` on, one per row.
fn planes_from(
    read: impl Fn(usize, usize) -> u64 + Sync,
    first_plane: usize,
    active: usize,
    zero_pad: bool,
    weights: &[F],
    rows: PairRows<'_>,
) -> Vec<PlaneSums> {
    #[cfg(any(test, target_feature = "gfni", target_arch = "aarch64"))]
    let folds = columns::prepare(weights, rows.len());
    #[cfg(target_arch = "aarch64")]
    let sme = sme::prepare(weights, rows.len());
    let result: Vec<PlaneSums> = rows.into_par_iter()
        .enumerate()
        .map_init(
            || {
                #[cfg(target_arch = "aarch64")]
                let ws = sme.as_ref().map(|_| sme::Workspace::new());
                #[cfg(not(target_arch = "aarch64"))]
                let ws: Option<()> = None;
                (vec![0u64; USED_BITS], ws, Vec::<Pair>::new())
            },
            |(bits, ws, scratch), (index, row)| {
                let pairs: &mut [Pair] = match row {
                    Some(row) => row,
                    None => {
                        if scratch.is_empty() {
                            *scratch = vec![[0; 2]; CARRY_BITS];
                        }
                        scratch
                    }
                };
                let index = first_plane + index;
                let mask = plane_mask(index, active, zero_pad);
                // The matrix path takes the words as they are; the others bit-slice them.
                for (word, dst) in bits.as_chunks_mut::<64>().0.iter_mut().enumerate() {
                    *dst = core::array::from_fn(|lane| read(index * 64 + lane, word));
                    #[cfg(target_arch = "aarch64")]
                    if let Some(ws) = ws {
                        ws.set_word(word, dst);
                        continue;
                    }
                    transpose(dst);
                }
                #[cfg(target_arch = "aarch64")]
                if let (Some(t), Some(ws)) = (&sme, ws) {
                    return sme::plane(mask, ws, pairs, t);
                }
                #[cfg(not(target_arch = "aarch64"))]
                let _ = ws;
                #[cfg(any(test, target_feature = "gfni", target_arch = "aarch64"))]
                if let Some(f) = &folds {
                    return columns::plane(bits, mask, pairs, f, weights);
                }
                plane_sums(bits, mask, pairs, weights)
            },
        )
        .collect();
    // Only report a completed pass. A successful feature probe alone
    // does not establish that the matrix kernel handled any planes.
    #[cfg(target_arch = "aarch64")]
    if std::env::var_os("CROSSLINK_SME_TRACE").is_some() {
        let backend = if sme.is_some() && !result.is_empty() {
            "sme"
        } else if folds.is_some() {
            "columns"
        } else {
            "scalar"
        };
        eprintln!("blake3 planes: backend={backend} planes={}", result.len());
    }
    result
}

/// The active calls of plane `index`, as a lane mask.
fn plane_mask(index: usize, active: usize, zero_pad: bool) -> u64 {
    if zero_pad {
        ((1u128 << active.saturating_sub(index * 64).min(64)) - 1) as u64
    } else {
        u64::MAX
    }
}

/// The gate pairs of planes `first..first + count` again, into `out`, for a
/// round that reads them when they were not kept.
#[inline(never)]
fn recompute_pairs(
    read: &(impl Fn(usize, usize) -> u64 + Sync),
    first: usize,
    count: usize,
    active: usize,
    zero_pad: bool,
    out: &mut [Pair],
) {
    assert_eq!(out.len(), count * CARRY_BITS);
    out.par_chunks_exact_mut(CARRY_BITS)
        .enumerate()
        .map_init(
            || {
                #[cfg(target_arch = "aarch64")]
                let ws = sme::Workspace::new();
                #[cfg(not(target_arch = "aarch64"))]
                let ws = vec![0u64; USED_BITS];
                ws
            },
            |ws, (i, pairs)| {
                let index = first + i;
                let mask = plane_mask(index, active, zero_pad);
                #[cfg(target_arch = "aarch64")]
                {
                    for word in 0..sme::USED_WORDS {
                        ws.set_word(word, &core::array::from_fn(|lane| read(index * 64 + lane, word)));
                    }
                    sme::gate_pairs(mask, ws, pairs);
                }
                #[cfg(not(target_arch = "aarch64"))]
                {
                    for (word, dst) in ws.as_chunks_mut::<64>().0.iter_mut().enumerate() {
                        *dst = core::array::from_fn(|lane| read(index * 64 + lane, word));
                        transpose(dst);
                    }
                    for_each_wire(ws, mask, |i, g| {
                        if i < CARRY_BITS {
                            pairs[i] = [g.x, g.y];
                        }
                    });
                }
            },
        )
        .for_each(drop);
}

/// Planes recomputed at a time: 256 planes of gate pairs are 44 MiB.
const RECOMPUTE_PLANES: usize = 256;

/// [`curvature`] over planes recomputed from the trace a chunk at a time.
fn curvature_recomputed(
    read: &(impl Fn(usize, usize) -> u64 + Sync),
    chunks: usize,
    active: usize,
    zero_pad: bool,
    weights: &[F],
    prefix: &[F],
    pairs: usize,
    active_pad: usize,
) -> Vec<F> {
    let width = 1usize << prefix.len();
    // A pair spans 2 * width calls; a chunk's planes hold whole pairs.
    assert!(2 * width <= RECOMPUTE_PLANES * 64);
    let chunk_pairs = RECOMPUTE_PLANES * 64 / (2 * width);
    let mut d = vec![F::ZERO; pairs];
    let mut buf = vec![[0u64; 2]; RECOMPUTE_PLANES * CARRY_BITS];
    let zeros = vec![[0u64; 2]; CARRY_BITS];
    for start in (0..chunks).step_by(RECOMPUTE_PLANES) {
        // Pairs starting at or past the active calls have zero curvature.
        let Some(rel_active) = active_pad.checked_sub(start * 64).filter(|&a| a > 1) else { break };
        let n = (chunks - start).min(RECOMPUTE_PLANES);
        recompute_pairs(read, start, n, active, zero_pad, &mut buf[..n * CARRY_BITS]);
        let mut p: Vec<&[Pair]> = buf[..n * CARRY_BITS].chunks_exact(CARRY_BITS).collect();
        p.resize(RECOMPUTE_PLANES, zeros.as_slice());
        let dc = curvature(&p, weights, prefix, chunk_pairs, rel_active);
        let at = start * 64 / (2 * width);
        let take = chunk_pairs.min(pairs - at);
        d[at..at + take].copy_from_slice(&dc[..take]);
    }
    d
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

// A direct index avoids a dependent byte load on AArch64. The five
// 256-entry histograms take 30 KiB there. Other targets retain the
// smaller table to fit their L1 data cache.
const PRODUCT_BUCKETS: usize = if cfg!(target_arch = "aarch64") {
    256
} else {
    128
};

#[inline(always)]
fn product_index(key: u8) -> usize {
    if PRODUCT_BUCKETS == 256 {
        usize::from(key)
    } else {
        usize::from(PRODUCT_KEY[usize::from(key)] & 127)
    }
}

// A pair containing zero contributes nothing. Multiplication commutes,
// leaving 15*16/2 = 120 unordered nonzero pairs. Store row h at
// h*(h-1)/2 + 1 through h*(h+1)/2. Reserve index 0 for all zero products.
const PRODUCT_KEY: [u8; 256] = {
    let mut index = [0; 256];
    let mut h = 1;
    while h <= 15 {
        let mut l = 1;
        while l <= h {
            let key = (h * (h - 1) / 2 + l) as u8;
            index[16 * h + l] = key;
            index[16 * l + h] = key;
            l += 1;
        }
        h += 1;
    }
    index
};

fn nibble_products(prefix: &[F]) -> [F; PRODUCT_BUCKETS] {
    let eval = &byte_tables(&eq_table_serial(&prefix[..2]))[0];
    let mut table = [F::ZERO; PRODUCT_BUCKETS];
    for h in 1..16 {
        for l in 1..=h {
            let product = eval[l] * eval[h];
            table[product_index((16 * h + l) as u8)] = product;
            if PRODUCT_BUCKETS == 256 {
                table[16 * l + h] = product;
            }
        }
    }
    table
}

#[inline]
fn bucket_sum<const N: usize>(buckets: &[Bucket; N], products: &[F; N]) -> F {
    let mut sum = F192Unreduced::ZERO;
    for (&v, &p) in buckets.iter().zip(products) {
        sum ^= v.value().mul_unreduced(p);
    }
    sum.reduce()
}

// The first two keys multiply four-bit deltas for round two. In the
// same 16 calls, the last three keys split the eight-bit deltas for
// round three into two halves and their XOR. All use the same table.
#[inline(always)]
fn nibble_and_byte_keys(x: u64, y: u64, shift: usize) -> [u8; 5] {
    let x = x >> shift;
    let y = y >> shift;
    let keys = ((x ^ (x >> 4)) & 0x0f0f) | ((y ^ (y << 4)) & 0xf0f0);
    let [p, q] = (keys as u16).to_le_bytes();
    let a = (x ^ (x >> 8)) as u8;
    let b = (y ^ (y >> 8)) as u8;
    let lo = (a & 15) | (b << 4);
    let hi = (a >> 4) | (b & 240);
    [p, q, lo, hi, lo ^ hi]
}

#[inline(never)]
fn nibble_and_byte_sums(
    chunk: &[Pair],
    weights: &[F],
    products: &[F; PRODUCT_BUCKETS],
    shift: usize,
) -> [F; 5] {
    let mut buckets = [[Bucket::default(); PRODUCT_BUCKETS]; 5];
    for (&[x, y], &w) in chunk.iter().zip(weights) {
        for (bucket, key) in buckets.iter_mut().zip(nibble_and_byte_keys(x, y, shift)) {
            bucket[product_index(key)].add(w);
        }
    }
    buckets.each_ref().map(|b| bucket_sum(b, products))
}

// Only accumulate challenge-independent terms in advance. The next
// challenge is sampled from the transcript after binding each message.
fn early_curvature(
    columns: &mut [PlaneSums],
    storage: &[&[Pair]],
    weights: &[F],
    prefix: &[F],
    pairs: usize,
) -> Vec<F> {
    let mut out = vec![F::ZERO; pairs];
    let products = (prefix.len() == 2).then(|| nibble_products(prefix));
    out.par_chunks_exact_mut(32 >> prefix.len())
        .zip(columns)
        .zip(storage)
        .with_min_len(if prefix.len() == 2 { 1 } else { 8 })
        .for_each(|((dst, column), chunk)| {
            match prefix {
                [] => dst.copy_from_slice(&column.first),
                [_, _] => {
                    #[cfg(any(test, target_feature = "gfni", target_arch = "aarch64"))]
                    if let Some(extra) = &column.extra {
                        extra.evaluate(prefix[0], prefix[1], dst, &mut column.products);
                        return;
                    }
                    let products = products.as_ref().unwrap();
                    for (i, v) in dst.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                        let [p, q, a, b, c] =
                            nibble_and_byte_sums(chunk, weights, products, 16 * i);
                        *v = [p, q];
                        column.products[i] = [a, b, c];
                    }
                }
                [t] | [_, _, t] => {
                    // In characteristic two, the folded product is
                    // lo + t*(lo + hi + (1+t)*mixed).
                    for (v, &[lo, hi, mixed]) in dst.iter_mut().zip(&column.products) {
                        *v = lo + *t * (lo + hi + (F::ONE + *t) * mixed);
                    }
                }
                _ => unreachable!(),
            }
        });
    out
}

// With 16 calls per operand, each 64-call plane supplies two pairs.
// The low and high halves use byte offsets 0 and 4 respectively.
// Share each weight load and scale both left factors with mul2.
// Each right factor has its own histogram.
#[inline]
fn paired_products(gates: &[Pair], weights: &[F], tables: &[[F; 256]; 2]) -> [F; 2] {
    paired_keys(gates, weights, tables, |v| (v ^ (v >> 16)).to_le_bytes())
}

#[inline(never)]
fn paired_keys(
    gates: &[Pair],
    weights: &[F],
    tables: &[[F; 256]; 2],
    difference: impl Fn(u64) -> [u8; 8],
) -> [F; 2] {
    let mut buckets = [[[Bucket::default(); 256]; 2]; 2];
    for (&[x, y], &weight) in gates.iter().zip(weights) {
        let x = difference(x);
        let y = difference(y);
        let left = [0, 4].map(|i: usize| tables[0][x[i] as usize] + tables[1][x[i + 1] as usize]);
        let weighted = primitives::field::mul2(left, [weight; 2]);
        for (j, v) in weighted.into_iter().enumerate() {
            buckets[j][0][y[4 * j] as usize].add(v);
            buckets[j][1][y[4 * j + 1] as usize].add(v);
        }
    }
    buckets
        .each_ref()
        .map(|pair| bucket_sum(&pair[0], &tables[0]) + bucket_sum(&pair[1], &tables[1]))
}

// A 16- or 32-call difference fits in a single word. Multiply the
// left factor by the gate weight, then group the result by each byte
// of the right factor. This replaces a second multiplication per gate
// with one dot product per byte position for the entire stripe.
#[inline]
fn packed_products<const N: usize>(
    gates: &[Pair],
    weights: &[F],
    tables: &[[F; 256]; N],
    shift: usize,
) -> F {
    packed_keys(gates, weights, tables, |bits| ((bits ^ (bits >> (N * 8))) >> shift).to_le_bytes())
}

#[inline(never)]
fn packed_keys<const N: usize>(
    gates: &[Pair],
    weights: &[F],
    tables: &[[F; 256]; N],
    difference: impl Fn(u64) -> [u8; 8],
) -> F {
    let left = |bits: u64| {
        let x = difference(bits);
        let mut sum = F::ZERO;
        for i in 0..N {
            sum += tables[i][x[i] as usize];
        }
        sum
    };
    let mut buckets = [[Bucket::default(); 256]; N];
    let mut accumulate = |bits: u64, value: F| {
        let y = difference(bits);
        for i in 0..N {
            buckets[i][y[i] as usize].add(value);
        }
    };
    let (g, gt) = gates.as_chunks::<4>();
    let (w, wt) = weights.as_chunks::<4>();
    for (gs, ws) in g.iter().zip(w) {
        let weighted = primitives::field::mul4(gs.map(|p| left(p[0])), *ws);
        for (gate, v) in gs.iter().zip(weighted) {
            accumulate(gate[1], v);
        }
    }
    for (&[x, y], &weight) in gt.iter().zip(wt) {
        accumulate(y, weight * left(x));
    }
    buckets
        .iter()
        .zip(tables)
        .map(|(b, t)| bucket_sum(b, t))
        .sum()
}

// For 64 or more calls, evaluate both differences directly. The flat
// prover only reaches one or two words per difference. Make those
// counts visible to the optimizer and retain the general standalone path.
#[inline(always)]
fn wide_products(planes: &[&[Pair]], weights: &[F], start: usize, blocks: &[[[F; 256]; 8]]) -> F {
    let mut acc = F192Unreduced::ZERO;
    for (offset, &weight) in weights.iter().enumerate() {
        let j = start + offset;
        let mut x = F::ZERO;
        let mut y = F::ZERO;
        for (k, block) in blocks.iter().enumerate() {
            let a = planes[k][j];
            let b = planes[k + blocks.len()][j];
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
}

// For one or two words per difference, transpose a tile of 64 gates
// into byte columns. BitFold evaluates all 64 left or right inputs
// against the same equality weights. Keep four products in flight.
fn folded_products<const BYTES: usize>(
    planes: &[&[Pair]],
    weights: &[F],
    start: usize,
    fold: &primitives::bit_fold::BitFold,
) -> F {
    use primitives::field::{mul_unreduced4, mul4};
    let (tiles, remainder) = weights.as_chunks::<64>();
    assert!(remainder.is_empty());
    let mut acc = F192Unreduced::ZERO;
    for (i, ws) in tiles.iter().enumerate() {
        let first = start + 64 * i;
        let mut xs = [[0u8; 64]; BYTES];
        let mut ys = [[0u8; 64]; BYTES];
        for k in 0..BYTES / 8 {
            let lo = &planes[k][first..first + 64];
            let hi = &planes[k + BYTES / 8][first..first + 64];
            for j in 0..64 {
                let x = (lo[j][0] ^ hi[j][0]).to_le_bytes();
                let y = (lo[j][1] ^ hi[j][1]).to_le_bytes();
                for b in 0..8 {
                    xs[8 * k + b][j] = x[b];
                    ys[8 * k + b][j] = y[b];
                }
            }
        }
        let mut left = [F::ZERO; 64];
        let mut right = [F::ZERO; 64];
        fold.fold_columns(&xs, &mut left);
        fold.fold_columns(&ys, &mut right);
        for ((l, r), w) in left
            .as_chunks::<4>()
            .0
            .iter()
            .zip(right.as_chunks::<4>().0)
            .zip(ws.as_chunks::<4>().0)
        {
            for product in mul_unreduced4(mul4(*l, *r), *w) {
                acc ^= product;
            }
        }
    }
    acc.reduce()
}

// F((1+t)a+t b) = F(a) + t(F(a)+F(b)) + t(1+t) D(a,b).
// Only the quadratic part D needs fresh products. The linear z terms
// have zero second difference, including the final output relations.
fn curvature(p: &[&[Pair]], weights: &[F], prefix: &[F], pairs: usize, active: usize) -> Vec<F> {
    let eq = eq_table_serial(prefix);
    let width = eq.len();
    let use_fold = cfg!(all(
        target_arch = "x86_64",
        target_feature = "avx2",
        target_feature = "gfni"
    )) && matches!(width, 64 | 128)
        && weights.len().is_multiple_of(64);
    let fold = use_fold.then(|| primitives::bit_fold::BitFold::new(&eq));
    let tables = if use_fold {
        Vec::new()
    } else {
        byte_tables(&eq)
    };

    // A full plane can occupy one worker when at least 64 planes remain.
    // On ARM64 the pairing shares the weight load and one pass over the gates.
    if width == 16
        && pairs >= 128
        && cfg!(any(
            all(
                target_arch = "x86_64",
                target_feature = "avx2",
                target_feature = "vpclmulqdq"
            ),
            target_arch = "aarch64"
        ))
    {
        let tables = tables.as_slice().try_into().unwrap();
        let mut d = vec![F::ZERO; pairs];
        d.par_chunks_exact_mut(2)
            .zip(p)
            .enumerate()
            .for_each(|(i, (dst, chunk))| {
                if i * 64 < active - 1 {
                    let mut r = paired_products(chunk, weights, tables);
                    if i * 64 + 32 >= active - 1 {
                        r[1] = F::ZERO;
                    }
                    dst.copy_from_slice(&r);
                }
            });
        return d;
    }

    // Near the end of the sumcheck only one or two call pairs
    // remain. Parallelize across gates as well on these rounds.
    let stripes = (64usize / pairs).max(1);
    let chunk = weights.len().div_ceil(stripes);
    let chunk = if use_fold {
        chunk.next_multiple_of(64)
    } else {
        chunk
    };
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
            let start = ((part % stripes) * chunk).min(weights.len());
            let end = (start + chunk).min(weights.len());
            let w = &weights[start..end];
            let blocks = tables.as_chunks::<8>().0;
            let planes = &p[base..];
            if let Some(fold) = &fold {
                return if width == 64 {
                    folded_products::<8>(planes, w, start, fold)
                } else {
                    folded_products::<16>(planes, w, start, fold)
                };
            }
            match width {
                16 => packed_products::<2>(
                    &planes[0][start..end],
                    w,
                    tables.as_slice().try_into().unwrap(),
                    pos % 64,
                ),
                32 => packed_products::<4>(
                    &planes[0][start..end],
                    w,
                    tables.as_slice().try_into().unwrap(),
                    pos % 64,
                ),
                64 => wide_products(planes, w, start, &blocks[..1]),
                128 => wide_products(planes, w, start, &blocks[..2]),
                _ => wide_products(planes, w, start, blocks),
            }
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
    Ok(prove_inner(
        challenge,
        |i, j| trace[i][j],
        None,
        active,
        call_log,
        None,
        &mut [],
        LowMemory::default(),
    )?
    .0)
}

// On ARM64, build the field rows before the 128-call lookup. Save
// openings at exactly the same transcript boundaries on every target.
const DENSE_LOG: usize = if cfg!(target_arch = "aarch64") { 7 } else { 8 };
const _: () = assert!(DENSE_LOG <= crate::engine::MIN_FOLD_LOG);

/// Dense rows of this many calls take 0.3 GiB for a million calls, a quarter of the default's.
pub(super) const LEAN_DENSE_LOG: usize = 9;

/// What the reduction keeps in memory. The transcript is the same whatever it keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LowMemory {
    /// Recompute the packed gate pairs for every round that reads them
    /// instead of storing a plane's 172 KiB; 1.5 GiB less for a million calls.
    pub recompute_pairs: bool,
    /// Calls per dense row, as a log: a larger row count means fewer, smaller
    /// rows and more rounds on the packed representation.
    pub dense_log: usize,
}

impl Default for LowMemory {
    fn default() -> Self {
        Self {
            recompute_pairs: false,
            dense_log: DENSE_LOG,
        }
    }
}

// Shared storage is only used for large traces (at least nine planes).
// One dense row spans at least two planes except at the tail.
// The worst ratio is five rows in nine planes, including the selectors.
const PLANE_BYTES: usize = CARRY_BITS * size_of::<Pair>();
const ROW_BYTES: usize = (USED_BITS + 1) * size_of::<F>();
const _: () = assert!(align_of::<Pair>() >= align_of::<F>());
const _: () = assert!(PLANE_BYTES.is_multiple_of(size_of::<F>()));
const _: () = assert!(DENSE_LOG >= 7 && 9 * PLANE_BYTES >= 5 * ROW_BYTES);

// Each column byte holds one witness bit from eight consecutive calls.
// leanVM folds all 64 bits of a word against the same equality weights.
fn dense_row_builder<'a>(
    read: impl Fn(usize, usize) -> u64 + Sync + 'a,
    active: usize,
    eq: Vec<F>,
) -> Box<dyn Fn(usize, &mut [F]) + Sync + 'a> {
    match eq.len() {
        128 => Box::new(dense_row_builder_with::<16>(read, active, eq)),
        256 => Box::new(dense_row_builder_with::<32>(read, active, eq)),
        512 => Box::new(dense_row_builder_with::<64>(read, active, eq)),
        n => unreachable!("dense rows of {n} calls"),
    }
}

fn dense_row_builder_with<const CHUNKS: usize>(
    read: impl Fn(usize, usize) -> u64 + Sync,
    active: usize,
    eq: Vec<F>,
) -> impl Fn(usize, &mut [F]) + Sync {
    assert_eq!(eq.len(), 8 * CHUNKS);
    let fold = primitives::bit_fold::BitFold::new(&eq);
    // Thousands of rows are already distributed by dense_step. For
    // short traces, also divide a single row between idle workers.
    let split_row = active.div_ceil(2 * eq.len()) < rayon::current_num_threads() * 4;
    move |idx, out| {
        let base = idx * eq.len();
        let n = (active - base).min(eq.len());
        let column = |(word, dst): (usize, &mut [F])| {
            let mut cols = [[0u8; 64]; CHUNKS];
            for (k, col) in cols[..n.div_ceil(8)].iter_mut().enumerate() {
                let mut input = [0u8; 64];
                for (lane, a) in input.as_chunks_mut::<8>().0.iter_mut().enumerate() {
                    *a = read(base + 8 * k + lane, word).to_le_bytes();
                }
                primitives::bits::bit_transpose_64bytes(&input, col);
            }
            fold.fold_columns(&cols, dst.try_into().unwrap());
        };
        if split_row {
            out[..USED_BITS]
                .par_chunks_exact_mut(64)
                .enumerate()
                .with_min_len(8)
                .for_each(column);
        } else {
            out[..USED_BITS]
                .as_chunks_mut::<64>()
                .0
                .iter_mut()
                .enumerate()
                .for_each(|(i, dst)| column((i, dst)));
        }
        out[USED_BITS] = eq[..n].iter().copied().sum();
    }
}

fn fold_pair(rows: &mut [&mut [F]], t: F) {
    match rows {
        [a, b] => {
            for (l, &r) in a.iter_mut().zip(b.iter()) {
                *l += t * (*l + r);
            }
        }
        [a] => {
            for v in a.iter_mut() {
                *v += t * *v;
            }
        }
        _ => unreachable!("expected a row and its optional sibling"),
    }
}

// Once the previous challenge is bound, fold two adjacent pairs and
// immediately evaluate the circuit on the difference of their results.
// The first step builds its own rows from packed words. Later steps
// only use the rows retained by the previous step.
fn dense_step(
    rows: &mut Vec<&mut [F]>,
    weights: &[F],
    pairs: usize,
    previous: Option<F>,
    build: &(dyn Fn(usize, &mut [F]) + Sync),
) -> Vec<F> {
    let stride = if previous.is_some() { 2 } else { 1 };
    assert!(rows.len().div_ceil(2 * stride) <= pairs);
    let mut d = vec![F::ZERO; pairs];
    rows.par_chunks_mut(2 * stride)
        .zip(d.par_iter_mut())
        .enumerate()
        .for_each(|(idx, (ab, value))| {
            if let Some(t) = previous {
                for pair in ab.chunks_mut(2) {
                    fold_pair(pair, t);
                }
            } else {
                for (j, row) in ab.iter_mut().enumerate() {
                    build(2 * idx + j, row);
                }
            }
            let mut acc = F192Unreduced::ZERO;
            let consume = |i: usize, g: Triple| {
                if i < CARRY_BITS {
                    acc ^= (g.x * g.y).mul_unreduced(weights[i]);
                }
            };
            let a = &*ab[0];
            if let Some(b) = ab.get(stride) {
                for_each_wire_at(|i| a[i] + b[i], a[USED_BITS] + b[USED_BITS], consume);
            } else {
                for_each_wire(&a[..USED_BITS], a[USED_BITS], consume);
            }
            *value = acc.reduce();
        });
    if previous.is_some() {
        // Only the row references move. Each pair's low row now holds
        // the witness needed by the block opening and the next step.
        let n = rows.len().div_ceil(2);
        for i in 0..n {
            rows.swap(i, 2 * i);
        }
        rows.truncate(n);
    }
    d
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
/// The committed trace as rows of 64 words in three strips of `stride` rows: what a GPU reads directly.
pub(super) type Strips<'a> = (&'a [[u64; 64]], usize);

// Replace the CPU histograms of the first four rounds with the GPU's bit sums when the
// trace and the pair storage are shared with it. The pairs come back written for the
// later rounds. Returns None where the CPU path applies.
// How many leading whole planes the GPU takes, so that it and the CPU finish together.
// Zero without a GPU or a shared trace. `CROSSLINK_GPU_PLANES` overrides the share.
#[cfg(all(target_arch = "aarch64", target_os = "macos"))]
fn gpu_plane_count(trace: Option<Strips<'_>>, active: usize, storage: &[Pair]) -> usize {
    // The share comes first: probing the GPU must not start Metal for nothing.
    let share = crosslink_metal::sumcheck::plane_share(rayon::current_num_threads());
    if share == 0.0 {
        return 0;
    }
    let Some((strips, _)) = trace else { return 0 };
    let planes = active / 64;
    if planes < 64 || storage.len() < planes * CARRY_BITS {
        return 0;
    }
    if !crosslink_metal::sumcheck::first_rounds_available(strips.as_flattened(), storage) {
        return 0;
    }
    ((planes as f64 * share) as usize).min(planes)
}

#[cfg(not(all(target_arch = "aarch64", target_os = "macos")))]
fn gpu_plane_count(_: Option<Strips<'_>>, _: usize, _: &[Pair]) -> usize {
    0
}

#[cfg(all(target_arch = "aarch64", target_os = "macos"))]
fn gpu_planes(trace: Option<Strips<'_>>, planes: usize, weights: &[F], storage: &mut [Pair]) -> Option<Vec<PlaneSums>> {
    let (strips, stride) = trace?;
    let limbs: Vec<[u64; 3]> = weights.iter().map(|w| w.to_limbs()).collect();
    // The GPU's planes are whole, so its active count is exact.
    let sums = crosslink_metal::sumcheck::first_rounds(strips.as_flattened(), stride, planes * 64, &limbs, storage)?;
    Some(
        sums.iter()
            .map(|plane| {
                let f = |i: usize| F::from_limbs(plane[i]);
                let words: [[F; 64]; 4] = core::array::from_fn(|w| core::array::from_fn(|b| f(64 * w + b)));
                columns::unpack_sums(words, core::array::from_fn(|b| f(256 + b)))
            })
            .collect(),
    )
}

#[cfg(not(all(target_arch = "aarch64", target_os = "macos")))]
fn gpu_planes(_: Option<Strips<'_>>, _: usize, _: &[F], _: &mut [Pair]) -> Option<Vec<PlaneSums>> {
    None
}

// `CROSSLINK_GPU_CHECK`: every assembled plane and its pairs against a CPU-only pass.
#[cfg(all(target_arch = "aarch64", target_os = "macos"))]
fn check_all_planes(
    read: &(impl Fn(usize, usize) -> u64 + Sync),
    chunks: usize,
    active: usize,
    zero_pad: bool,
    weights: &[F],
    columns: &[PlaneSums],
    packed: &[&[Pair]],
) {
    let mut pairs = vec![[0u64; 2]; chunks * CARRY_BITS];
    let rows: PairRows<'_> = pairs.chunks_exact_mut(CARRY_BITS).map(Some).collect();
    let cpu = planes_from(read, 0, active, zero_pad, weights, rows);
    eprintln!("check: {} columns, {} packed rows, {chunks} chunks", columns.len(), packed.len());
    let mut bad = 0;
    for (p, (g, c)) in columns.iter().zip(&cpu).enumerate() {
        let first: Vec<usize> = (0..32).filter(|&b| g.first[b] != c.first[b]).collect();
        let products = g.products != c.products;
        let extra = g.extra != c.extra;
        if !first.is_empty() || products || extra {
            if bad < 4 {
                eprintln!("check: plane {p} differs: first sums at {first:?}, products {products}, nibble tables {extra}");
            }
            bad += 1;
        }
    }
    let mut bad_rows = 0;
    for (p, (g, c)) in packed.iter().zip(pairs.chunks_exact(CARRY_BITS)).enumerate() {
        if *g != c {
            if bad_rows < 4 {
                let i = g.iter().zip(c).position(|(a, b)| a != b).unwrap();
                eprintln!("check: pairs of plane {p} differ first at gate {i}: assembled {:x?} cpu {:x?}", g[i], c[i]);
            }
            bad_rows += 1;
        }
    }
    eprintln!("check: {bad} planes with differing sums, {bad_rows} planes with differing pairs");
}

// Round 7's dense rows on the GPU, into `rows` (registered memory, as the shared gate
// storage is): true when it did, false when the CPU builds them.
#[cfg(all(target_arch = "aarch64", target_os = "macos"))]
fn gpu_dense_rows(trace: Option<Strips<'_>>, active: usize, eq: &[F], rows: &mut [F]) -> bool {
    if !crosslink_metal::sumcheck::dense_wanted(rayon::current_num_threads()) || eq.len() != 128 {
        return false;
    }
    let Some((strips, stride)) = trace else { return false };
    let (tables, ones) = dense_tables(eq);
    let words = primitives::cast_slice_mut::<F, u64>(rows);
    crosslink_metal::sumcheck::dense_rows(strips.as_flattened(), stride, active, &tables, &ones, words).is_some()
}

// The byte tables of eq (`tables[k * 256 + byte]` sums eq[8k..8k+8] over the byte's bits)
// and the prefix sums `ones[n]`, as limbs for the GPU.
#[cfg(all(target_arch = "aarch64", target_os = "macos"))]
fn dense_tables(eq: &[F]) -> (Vec<[u64; 3]>, Vec<[u64; 3]>) {
    let tables = (0..eq.len() / 8)
        .flat_map(|k| {
            (0..256usize).map(move |byte| {
                (0..8).filter(|i| (byte >> i) & 1 == 1).fold(F::ZERO, |a, i| a + eq[8 * k + i]).to_limbs()
            })
        })
        .collect();
    let ones = (0..=eq.len()).map(|n| eq[..n].iter().copied().sum::<F>().to_limbs()).collect();
    (tables, ones)
}

pub(super) fn prove_inner(
    mut challenge: impl FnMut(&[F]) -> F,
    read: impl Fn(usize, usize) -> u64 + Sync,
    trace: Option<Strips<'_>>,
    active: usize,
    call_log: usize,
    block_log: Option<usize>,
    storage: &mut [Pair],
    low: LowMemory,
) -> Result<Reduced> {
    let zero_pad = block_log.is_some();
    // The rows saved for the opening come from the dense representation, so it
    // must exist by that round. Only block traces of at least 128 planes
    // recompute; smaller ones keep their planes in worker-local rows.
    let dense_log = block_log.map_or(low.dense_log, |log| low.dense_log.min(log));
    let recompute = low.recompute_pairs && zero_pad && storage.is_empty() && active.div_ceil(64) >= 128;

    let mut reduction = Reduction::new(
        challenge(&[]),
        (0..call_log).map(|_| challenge(&[])).collect(),
    );
    // Standalone traces repeat the final row. Store an extra plane of
    // repetitions if space permits. Block traces share a zero plane.
    let chunks = (active.div_ceil(64) + usize::from(!zero_pad)).min((1 << call_log) / 64);
    let projected = !storage.is_empty() && storage.len() != chunks * CARRY_BITS;
    if projected {
        assert!(zero_pad && active.is_multiple_of(256) && dense_log == 8 && !low.recompute_pairs);
        assert_eq!(storage.len(), active / 64 * (USED_BITS / 2));
    }
    // The Boolean witness rows all start with zero residual. The same
    // transcript and folded residuals span both representations.
    let mut values = Vec::new();
    let mut messages = Vec::with_capacity(3 * call_log);
    let timing = std::env::var_os("CROSSLINK_STAGE_RUSAGE").is_some();
    let mut last = std::time::Instant::now();
    let mut advance = |r: &mut Reduction, mut d: Vec<F>| -> Result<F> {
        if timing {
            let now = std::time::Instant::now();
            eprintln!("round={} ms={:.2}", r.point.len(), (now - last).as_secs_f64() * 1e3);
            last = now;
        }
        let coeff = coefficients(&r.selector[r.point.len() + 1..], &values, &d);
        let t = challenge(&coeff);
        r.round(coeff, t)?;
        messages.extend(coeff);
        if d.len() > 1 {
            fold_values(&values, &mut d, t);
            values = d;
        }
        Ok(t)
    };

    // Finish every packed read before lending the same bytes to the
    // dense rows. Only the last, repeated plane is needed for padding
    // standalone traces. Block traces share a single zero plane.
    if projected {
        #[cfg(any(test, all(target_arch = "x86_64", target_feature = "avx2", target_feature = "gfni")))]
        projected::rounds(&read, call_log, storage.as_flattened_mut(), &mut reduction, &mut advance)?;
        #[cfg(not(any(test, all(target_arch = "x86_64", target_feature = "avx2", target_feature = "gfni"))))]
        unreachable!("the transposed cache requires the Intel column path");
    } else {
        let mut local = Vec::new();
        // A GPU takes the leading planes while the CPU does the rest; both
        // write their gate pairs into their own part of the storage.
        let gpu_count = if zero_pad && !recompute { gpu_plane_count(trace, active, storage) } else { 0 };
        let weights = &reduction.weights[..CARRY_BITS];
        let (gpu_storage, cpu_storage) = storage.split_at_mut(gpu_count * CARRY_BITS);
        let mut cpu_rows = if recompute {
            Vec::new()
        } else {
            row_slices(cpu_storage, &mut local, chunks - gpu_count, CARRY_BITS)
        };
        let (gpu_columns, cpu_columns) = std::thread::scope(|scope| {
            let gpu = (gpu_count > 0).then(|| {
                scope.spawn(|| gpu_planes(trace, gpu_count, weights, gpu_storage))
            });
            let rows: PairRows<'_> = if recompute {
                (0..chunks).map(|_| None).collect()
            } else {
                cpu_rows.iter_mut().map(|r| Some(&mut **r)).collect()
            };
            let cpu = planes_from(&read, gpu_count, active, zero_pad, weights, rows);
            let gpu = gpu.map(|g| g.join().expect("the GPU thread finished"));
            (gpu, cpu)
        });
        let mut columns = match gpu_columns {
            Some(Some(gpu)) => {
                let mut all = gpu;
                all.extend(cpu_columns);
                all
            }
            Some(None) => {
                // The GPU has stopped. Rebuild both pairs and sums for its prefix.
                let mut all = recover_prefix(&read, active, weights, gpu_storage);
                all.extend(cpu_columns);
                all
            }
            None => cpu_columns,
        };
        let mut rows: Vec<&mut [Pair]> = gpu_storage.chunks_exact_mut(CARRY_BITS).collect();
        rows.extend(cpu_rows);
        let mut packed: Vec<_> = rows.into_iter().map(|row| &*row).collect();
        let zeros = vec![[0, 0]; CARRY_BITS];
        let pad = if zero_pad || recompute {
            zeros.as_slice()
        } else {
            packed[packed.len() - 1]
        };
        packed.resize((1 << call_log) / 64, pad);
        #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
        if gpu_count > 0 && std::env::var_os("CROSSLINK_GPU_CHECK").is_some() {
            check_all_planes(&read, chunks, active, zero_pad, weights, &columns, &packed);
        }

        let packed_rounds = if zero_pad { dense_log } else { call_log };
        for i in 0..packed_rounds {
            let pairs = 1 << (call_log - i - 1);
            let weights = &reduction.weights[..CARRY_BITS];
            let active_pad = active + usize::from(zero_pad);
            let d = if i == 2 && recompute && round_two_reads_pairs(&columns) {
                // The histogram path's round two reads the pairs: a chunk of planes at a time.
                let mut d = vec![F::ZERO; pairs];
                let mut buf = vec![[0u64; 2]; RECOMPUTE_PLANES * CARRY_BITS];
                for start in (0..chunks).step_by(RECOMPUTE_PLANES) {
                    let n = (chunks - start).min(RECOMPUTE_PLANES);
                    recompute_pairs(&read, start, n, active, zero_pad, &mut buf[..n * CARRY_BITS]);
                    let p: Vec<&[Pair]> = buf[..n * CARRY_BITS].chunks_exact(CARRY_BITS).collect();
                    let dc = early_curvature(&mut columns[start..start + n], &p, weights, &reduction.point, 8 * n);
                    d[8 * start..8 * (start + n)].copy_from_slice(&dc);
                }
                d
            } else if i < 4 {
                early_curvature(&mut columns, &packed, weights, &reduction.point, pairs)
            } else if recompute {
                curvature_recomputed(&read, chunks, active, zero_pad, weights, &reduction.point, pairs, active_pad)
            } else {
                curvature(&packed, weights, &reduction.point, pairs, active_pad)
            };
            advance(&mut reduction, d)?;
        }
    }

    let mut rows = BlockRows::default();
    if let Some(log) = block_log {
        let mut local = Vec::new();
        let eq = eq_table_serial(&reduction.point);
        let row_count = active.div_ceil(1 << dense_log);
        // A GPU builds the rows in the shared gate storage when the pool is small.
        #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
        let gpu_rows = !storage.is_empty()
            && dense_log == 7
            && gpu_dense_rows(trace, active, &eq, &mut primitives::cast_slice_mut::<_, F>(storage)[..row_count * (USED_BITS + 1)]);
        #[cfg(not(all(target_arch = "aarch64", target_os = "macos")))]
        let gpu_rows = false;
        let mut dense = row_slices(primitives::cast_slice_mut(storage), &mut local, row_count, USED_BITS + 1);
        // Overwrite every coordinate, including the partial row's IV selector.
        let build: Box<dyn Fn(usize, &mut [F]) + Sync + '_> = if gpu_rows {
            Box::new(|_, _| {})
        } else {
            dense_row_builder(&read, active, eq)
        };
        let mut previous = None;
        for i in dense_log..call_log {
            let d = dense_step(
                &mut dense,
                &reduction.weights,
                1 << (call_log - i - 1),
                previous,
                &*build,
            );
            if log == i {
                // The next challenge overwrites these rows. Snapshot the
                // active rows independently, keeping their original order
                // for the lane projections and the packed opening.
                rows.blocks = dense
                    .par_iter()
                    .map(|row| row[..USED_BITS].to_vec())
                    .collect();
            }
            previous = Some(advance(&mut reduction, d)?);
        }
        // The final challenge has no following round to consume it.
        if let Some(t) = previous {
            fold_pair(&mut dense, t);
        }
        // The embedding computes the selector coordinate separately.
        rows.folded = dense[0][..USED_BITS].to_vec();
        if log == call_log {
            rows.blocks.push(rows.folded.clone());
        }
    }
    Ok(((reduction, messages), rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_gpu_prefix_rebuilds_every_pair_and_sum() {
        let active = 3 * 64 + 13;
        let trace: Vec<_> = (0..active).map(|i| {
            let mut call = [0u32; 36];
            call[0] = i as u32;
            call[24..28].copy_from_slice(&[7, 0, 64, 27]);
            let hash = crate::circuit::compress(call[..28].try_into().unwrap());
            call[28..].copy_from_slice(&hash);
            crate::circuit::try_witness(&call).unwrap()
        }).collect();
        let read = |i: usize, j: usize| trace[i][j];
        let weights: Vec<_> = (1..=CARRY_BITS as u64).map(|i| F::new(i, i * i, 7 * i)).collect();
        let mut clean = vec![[0; 2]; 3 * CARRY_BITS];
        let mut rows: Vec<_> = clean.chunks_exact_mut(CARRY_BITS).collect();
        let expected = planes(read, active, true, &weights, &mut rows);
        let mut damaged = vec![[u64::MAX; 2]; 4 * CARRY_BITS];
        let (prefix, suffix) = damaged.split_at_mut(clean.len());
        let got = recover_prefix(read, active, &weights, prefix);
        assert_eq!(prefix, clean.as_slice());
        assert!(suffix.iter().all(|p| *p == [u64::MAX; 2]));
        assert_eq!(got.len(), expected.len());
        for (a, b) in got.iter().zip(expected) {
            assert_eq!(a.first, b.first);
            assert_eq!(a.products, b.products);
        }
    }

    #[test]
    fn packed_planes_fit_dense_rows_for_all_block_traces() {
        // Shorter traces allocate the two sets of rows independently.
        for active in 513usize..=1 << 20 {
            let planes = active.div_ceil(64);
            for log in [7, 8] {
                let rows = active.div_ceil(1 << log);
                assert!(
                    planes * PLANE_BYTES >= rows * ROW_BYTES,
                    "active={active} log={log}"
                );
            }
        }
    }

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
        let weights = vec![F::ONE; CARRY_BITS];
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
            let mut storage = vec![F::ONE; active.div_ceil(size) * (USED_BITS + 1)];
            let mut local = Vec::new();
            let mut rows = row_slices(
                &mut storage,
                &mut local,
                active.div_ceil(size),
                USED_BITS + 1,
            );
            let build = dense_row_builder(read, active, eq_table_serial(&point[..DENSE_LOG]));
            let pairs = rows.len().div_ceil(2);
            dense_step(&mut rows, &weights, pairs, None, &*build);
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
                let pairs = rows.len().div_ceil(4);
                dense_step(&mut rows, &weights, pairs, Some(point[depth]), &*build);
                depth += 1;
            }
        }
    }

    #[test]
    fn dense_step_matches_separate_fold_and_gate_evaluation() {
        let weights = powers(F::new(19, 73, 41), CARRY_BITS);
        let zero = vec![F::ZERO; USED_BITS + 1];
        let mut gates = vec![Triple::default(); TRIPLES];
        for n in 1..=9 {
            let original: Vec<Vec<F>> = (0..n)
                .map(|row| {
                    (0..=USED_BITS)
                        .map(|j| {
                            let x = (row * (USED_BITS + 1) + j + 1) as u64;
                            F::new(x * x, x, x.rotate_left(39))
                        })
                        .collect()
                })
                .collect();
            for previous in [None, Some(F::ZERO), Some(F::ONE), Some(F::new(1, 2, 3))] {
                let expected = if let Some(t) = previous {
                    original
                        .chunks(2)
                        .map(|pair| {
                            let b = pair.get(1).unwrap_or(&zero);
                            pair[0]
                                .iter()
                                .zip(b)
                                .map(|(&l, &r)| l + t * (l + r))
                                .collect::<Vec<_>>()
                        })
                        .collect::<Vec<_>>()
                } else {
                    original.clone()
                };
                let mut data = original.clone();
                let mut rows: Vec<_> = data.iter_mut().map(Vec::as_mut_slice).collect();
                let pairs = expected.len().div_ceil(2).next_power_of_two();
                if previous.is_none() {
                    for row in &mut rows {
                        row.fill(F::ZERO);
                    }
                }
                let actual = dense_step(&mut rows, &weights, pairs, previous, &|idx, row| {
                    assert!(previous.is_none());
                    row.copy_from_slice(&original[idx]);
                });
                assert_eq!(rows.len(), expected.len());
                for (a, b) in rows.iter().zip(&expected) {
                    assert_eq!(&**a, b);
                }
                for (i, &value) in actual.iter().enumerate() {
                    let a = expected.get(2 * i).unwrap_or(&zero);
                    let b = expected.get(2 * i + 1).unwrap_or(&zero);
                    let delta: Vec<_> = a.iter().zip(b).map(|(&l, &r)| l + r).collect();
                    wires(&delta[..USED_BITS], delta[USED_BITS], &mut gates);
                    let direct: F = gates
                        .iter()
                        .zip(&weights)
                        .map(|(g, &w)| w * g.x * g.y)
                        .sum();
                    assert_eq!(value, direct, "n={n}, pair={i}, previous={previous:?}");
                }
            }
        }
    }

    #[test]
    fn histogram_bits_include_each_weight_exactly_once() {
        for bits in [4, 5, 6, 8] {
            for key in 0..1 << bits {
                let mut buckets = vec![Bucket::default(); 1 << bits];
                let weight = F::new(0x1234, key as u64, u64::MAX);
                buckets[key].add(weight);
                let mut sums = vec![F::ONE; bits];
                bit_sums(&mut buckets, &mut sums);
                for (i, v) in sums.into_iter().enumerate() {
                    let expected = if key & (1 << i) == 0 { F::ZERO } else { weight };
                    assert_eq!(v, expected, "bits={bits} key={key} bit={i}");
                }
            }
        }
    }

    #[test]
    fn histogram_keys_cover_every_pair_in_every_position() {
        // Each position sees all 256 pairs of four-bit patterns. Vary
        // adjacent patterns too, to catch cross-nibble contamination.
        for seed in 0..256u64 {
            let key = |i: usize| (seed + 37 * i as u64) & 255;
            let x = (0..16).fold(0, |a, i| a | ((key(i) & 15) << (4 * i)));
            let y = (0..16).fold(0, |a, i| a | ((key(i) >> 4) << (4 * i)));
            let w = F::new(0xdead_beef, seed, u64::MAX - seed);
            let mut hist = Histograms::new();
            hist.add(x, y, w);
            let sums = hist.finish();
            let mut byte_hist = ByteHistograms::new();
            byte_hist.add(x, y, w);
            let other = byte_hist.finish();
            assert_eq!(sums.first, other.first);
            assert_eq!(sums.products, other.products);
            for i in 0..16 {
                let a = key(i) & 15;
                let b = key(i) >> 4;
                let product = |mask: u64| {
                    if (a & mask).count_ones() % 2 == 1 && (b & mask).count_ones() % 2 == 1 {
                        w
                    } else {
                        F::ZERO
                    }
                };
                assert_eq!(sums.first[2 * i], product(0b0011));
                assert_eq!(sums.first[2 * i + 1], product(0b1100));
                assert_eq!(
                    sums.products[i],
                    [product(0b0101), product(0b1010), product(0b1111)]
                );
            }
        }
    }

    #[test]
    fn nibble_table_covers_both_orders_and_zero() {
        let mut seen = [false; 128];
        let point = [F::new(1, 31, 47), F::new(3, 91, 11)];
        let weights = eq_table_serial(&point);
        let table = nibble_products(&point);
        let eval = |bits: usize| -> F {
            (0..4)
                .filter(|&i| bits & (1 << i) != 0)
                .map(|i| weights[i])
                .sum()
        };
        for a in 0..16 {
            for b in 0..16 {
                let key = usize::from(PRODUCT_KEY[a + 16 * b]);
                assert_eq!(key, usize::from(PRODUCT_KEY[b + 16 * a]));
                assert_eq!(key == 0, a == 0 || b == 0);
                assert_eq!(table[product_index((a + 16 * b) as u8)], eval(a) * eval(b));
                seen[key] = true;
            }
        }
        assert!(seen[..=120].iter().all(|v| *v));
        assert!(!seen[121..].iter().any(|v| *v));
    }

    #[test]
    fn weighted_bytes_cover_all_keys_and_scalar_tails() {
        fn check<const N: usize>(shift: usize) {
            // Each byte of the right input visits every bucket twice.
            // Use unrelated tables to catch swapped positions or keys.
            let tables: [[F; 256]; N] = core::array::from_fn(|i| {
                core::array::from_fn(|j| {
                    let a = (1 + 256 * i + j) as u64;
                    F::new(a, a * a, a * a * a)
                })
            });
            let mut gates = Vec::new();
            let mut weights = Vec::new();
            for i in 0..515u64 {
                let x = i.wrapping_mul(0x9e37_79b9_7f4a_7c15);
                let y = (i & 255) * 0x0101_0101;
                gates.push([x, (y & ((1 << (8 * N)) - 1)) << shift]);
                weights.push(F::new(x, i, x.rotate_left(11)));
            }
            let eval = |bits: u64| {
                let lo = bits >> shift;
                let hi = lo >> (8 * N);
                tables
                    .iter()
                    .enumerate()
                    .map(|(i, table)| table[((lo ^ hi) >> (8 * i)) as u8 as usize])
                    .sum::<F>()
            };
            for n in [0, 1, 2, 3, 4, 512, 513, 514, 515] {
                let expected: F = gates[..n]
                    .iter()
                    .zip(&weights)
                    .map(|(&[x, y], &w)| w * eval(x) * eval(y))
                    .sum();
                let actual = packed_products(&gates[..n], &weights[..n], &tables, shift);
                assert_eq!(actual, expected, "bytes={N}, shift={shift}, gates={n}");
            }
        }
        check::<2>(0);
        check::<2>(32);
        check::<4>(0);
    }

    #[test]
    fn paired_groups_match_both_stripes_and_zero_padding() {
        let mut seed = 0x72cd_a0d7_18d3_766au64;
        let mut rand = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let weights: Vec<_> = (0..257).map(|_| F::new(rand(), rand(), rand())).collect();
        let data: Vec<Vec<Pair>> = (0..64)
            .map(|_| weights.iter().map(|_| [rand(), rand()]).collect())
            .collect();
        let p: Vec<_> = data.iter().map(Vec::as_slice).collect();
        for prefix in [
            [F::ZERO; 4],
            [F::ONE; 4],
            core::array::from_fn(|_| F::new(rand(), rand(), rand())),
        ] {
            let tables = byte_tables(&eq_table_serial(&prefix));
            let tables = tables.as_slice().try_into().unwrap();
            let mut expected = Vec::new();
            for gates in &data {
                let stripe =
                    [0, 32].map(|shift| packed_products::<2>(gates, &weights, tables, shift));
                assert_eq!(paired_products(gates, &weights, tables), stripe);
                expected.extend(stripe);
            }
            for active in [1, 2, 33, 34, 65, 66, 127, 128, 2048, 4096, 4097] {
                let mut reference = expected.clone();
                reference[(active - 1usize).div_ceil(32)..].fill(F::ZERO);
                assert_eq!(curvature(&p, &weights, &prefix, 128, active), reference);
            }
        }
    }

    // Independent direct dot products on the original Boolean planes.
    #[test]
    fn gate_tiles_match_direct_lookup_for_both_widths() {
        let mut seed = 0x779e_01c9_5aeb_1149u64;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let data: Vec<Vec<Pair>> = (0..4)
            .map(|_| (0..384).map(|_| [random(), random()]).collect())
            .collect();
        let mut scalar = || F::new(random(), random(), random());
        let weights: Vec<_> = (0..320).map(|_| scalar()).collect();
        let point: Vec<_> = (0..7).map(|_| scalar()).collect();
        let zero = vec![[0; 2]; 384];
        for depth in [6, 7] {
            let eq = eq_table_serial(&point[..depth]);
            let tables = byte_tables(&eq);
            let fold = primitives::bit_fold::BitFold::new(&eq);
            for active in 1..=eq.len() / 32 {
                let mut planes: Vec<_> = data[..active].iter().map(Vec::as_slice).collect();
                planes.resize(eq.len() / 32, &zero);
                for (start, len) in [(0, 64), (13, 128), (64, 320)] {
                    let w = &weights[..len];
                    let expected = wide_products(&planes, w, start, tables.as_chunks::<8>().0);
                    let actual = if depth == 6 {
                        folded_products::<8>(&planes, w, start, &fold)
                    } else {
                        folded_products::<16>(&planes, w, start, &fold)
                    };
                    assert_eq!(actual, expected);
                }
            }
        }
    }

    // Exercise all offsets within each u64, including a partially filled
    // chunk, striped gate ranges, and differences spanning several words.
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
        let point: Vec<_> = (0..9).map(|_| scalar()).collect();
        for active in [1usize, 63, 64, 65, 255, 256, 257, 561, 1024] {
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
            let mut packed: Vec<_> = masked
                .iter()
                .take(active.div_ceil(64))
                .map(|chunk| {
                    let mut hist = Histograms::new();
                    for (&[x, y], &w) in chunk.iter().zip(&weights) {
                        hist.add(x, y, w);
                    }
                    hist.finish()
                })
                .collect();
            for depth in 0..=point.len() {
                let prefix = &point[..depth];
                let eq = eq_table_serial(prefix);
                let width = eq.len();
                let pairs = 512 / width;
                let out = if depth < 4 {
                    early_curvature(&mut packed, &planes, &weights, prefix, pairs)
                } else {
                    curvature(&planes, &weights, prefix, pairs, active + 1)
                };
                for (i, &actual) in out.iter().enumerate() {
                    let offset = i * 2 * width;
                    let eval = |gate: usize, wire: usize| -> F {
                        let selected = |lane: usize| {
                            let row = offset + lane;
                            planes[row / 64][gate][wire] >> (row % 64) & 1
                        };
                        eq.iter()
                            .enumerate()
                            .filter_map(|(j, &w)| (selected(j) != selected(j + width)).then_some(w))
                            .sum()
                    };
                    let expected: F = weights
                        .iter()
                        .enumerate()
                        .map(|(j, &w)| w * eval(j, 0) * eval(j, 1))
                        .sum();
                    assert_eq!(actual, expected, "active={active} depth={depth} pair={i}");
                }
            }
        }
    }
}

#[cfg(all(test, target_arch = "aarch64", target_os = "macos"))]
mod gpu_tests {
    use super::*;
    use crate::circuit::{compress, try_witness};
    use crosslink_metal::sumcheck::SharedBuffer;

    // The GPU's first rounds give the CPU's plane sums and gate pairs, plane for plane.
    #[test]
    fn gpu_planes_match_the_cpu_planes() {
        const PLANES: usize = 64;
        const STRIDE: usize = PLANES * 64;
        let Some(mut trace) = SharedBuffer::zeroed(3 * STRIDE * 64) else {
            eprintln!("no GPU: skipped");
            return;
        };
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        {
            let (strips, rest) = trace.as_mut_slice().as_chunks_mut::<64>();
            assert!(rest.is_empty());
            for i in 0..STRIDE {
                let mut call = [0u32; 36];
                for w in call[..24].iter_mut() {
                    *w = random() as u32;
                }
                call[24..28].copy_from_slice(&[7, 0, 64, 27]);
                let hash = compress(call[..28].try_into().unwrap());
                call[28..].copy_from_slice(&hash);
                let row = try_witness(&call).unwrap();
                for (s, words) in row.as_chunks::<64>().0.iter().take(3).enumerate() {
                    strips[i + s * STRIDE] = *words;
                }
            }
        }
        let weights: Vec<F> = (0..CARRY_BITS).map(|_| F::new(random(), random(), random())).collect();
        let strips = trace.as_slice().as_chunks::<64>().0;
        let read = |i: usize, j: usize| strips[i + (j / 64) * STRIDE][j % 64];

        let mut gpu_store = SharedBuffer::zeroed(2 * PLANES * CARRY_BITS).unwrap();
        let gpu_pairs = gpu_store.as_mut_slice().as_chunks_mut::<2>().0;

        // The kernel's 260 raw sums of the first plane against a brute-force sum over its gates.
        {
            let limbs: Vec<[u64; 3]> = weights.iter().map(|w| w.to_limbs()).collect();
            let raw = crosslink_metal::sumcheck::first_rounds(trace.as_slice(), STRIDE, PLANES * 64, &limbs, gpu_pairs)
                .expect("the GPU takes a shared trace");
            let mut brute = [F::ZERO; 260];
            for (gate, &pair) in gpu_pairs[..CARRY_BITS].iter().enumerate() {
                let (words, mixed) = super::columns::masks(pair);
                for b in 0..256 {
                    if (words[b / 64] >> (b % 64)) & 1 == 1 {
                        brute[b] += weights[gate];
                    }
                }
                for g in 0..4 {
                    if (mixed >> (16 * g)) & 1 == 1 {
                        brute[256 + g] += weights[gate];
                    }
                }
            }
            let bad: Vec<usize> = (0..260).filter(|&b| F::from_limbs(raw[0][b]) != brute[b]).collect();
            for &b in bad.iter().take(6) {
                eprintln!("raw sum {b}: gpu {:x?} brute {:x?}", raw[0][b], brute[b].to_limbs());
            }
            assert!(bad.is_empty(), "plane 0: raw sums differ at {bad:?}");
        }

        let gpu = gpu_planes(Some((strips, STRIDE)), PLANES, &weights, gpu_pairs).expect("the GPU takes a shared trace");

        let mut cpu_pairs = vec![[0u64; 2]; PLANES * CARRY_BITS];
        let rows: PairRows<'_> = cpu_pairs.chunks_exact_mut(CARRY_BITS).map(Some).collect();
        let cpu = planes_from(&read, 0, STRIDE, true, &weights, rows);

        assert_eq!(gpu.len(), cpu.len());
        if let Some(i) = gpu_pairs.iter().zip(&cpu_pairs).position(|(g, c)| g != c) {
            let (plane, gate) = (i / CARRY_BITS, i % CARRY_BITS);
            let differing = gpu_pairs.iter().zip(&cpu_pairs).filter(|(g, c)| g != c).count();
            panic!(
                "gate pairs differ at plane {plane} gate {gate} (adder {}, bit {}): gpu {:x?} cpu {:x?}; {differing} of {} differ",
                gate / 32,
                gate % 32,
                gpu_pairs[i],
                cpu_pairs[i],
                gpu_pairs.len()
            );
        }
        for (p, (g, c)) in gpu.iter().zip(&cpu).enumerate() {
            let bad: Vec<usize> = (0..32).filter(|&b| g.first[b] != c.first[b]).collect();
            assert!(bad.is_empty(), "plane {p}: first sums differ at {bad:?}");
            assert_eq!(g.products, c.products, "plane {p}: products differ");
            let (Some(ge), Some(ce)) = (&g.extra, &c.extra) else {
                panic!("plane {p}: nibble tables present {} on the GPU, {} on the CPU", g.extra.is_some(), c.extra.is_some())
            };
            let bad: Vec<(usize, usize, usize)> = (0..4)
                .flat_map(|group| (0..5).flat_map(move |entry| (0..9).map(move |k| (group, entry, k))))
                .filter(|&(group, entry, k)| ge.groups()[group][entry][k] != ce.groups()[group][entry][k])
                .collect();
            assert!(bad.is_empty(), "plane {p}: nibble tables differ at (group, entry, term) {bad:?}");
        }

        // The GPU's dense rows of round 7 are the CPU builder's, with a partial last row.
        {
            let active = STRIDE - 5;
            let point: Vec<F> = (0..7).map(|_| F::new(random(), random(), random())).collect();
            let eq = eq_table_serial(&point);
            let row_count = active.div_ceil(128);
            let width = USED_BITS + 1;
            let mut gpu_rows = SharedBuffer::zeroed(row_count * width * 3).unwrap();
            let (tables, ones) = dense_tables(&eq);
            crosslink_metal::sumcheck::dense_rows(trace.as_slice(), STRIDE, active, &tables, &ones, gpu_rows.as_mut_slice())
                .expect("the GPU builds rows in shared memory");
            let build = dense_row_builder(&read, active, eq);
            let mut row = vec![F::ZERO; width];
            for r in 0..row_count {
                build(r, &mut row);
                let got = &gpu_rows.as_slice()[r * width * 3..][..width * 3];
                if let Some(c) = (0..width).find(|&c| F::from_limbs([got[3 * c], got[3 * c + 1], got[3 * c + 2]]) != row[c]) {
                    panic!("dense row {r} differs first at coordinate {c}: gpu {:x?} cpu {:x?}", &got[3 * c..3 * c + 3], row[c].to_limbs());
                }
            }
        }

        // The CPU's planes from a later first plane, as behind the GPU, are the same planes.
        for active in [STRIDE, STRIDE - 5] {
            let mut all_pairs = vec![[0u64; 2]; PLANES * CARRY_BITS];
            let rows: PairRows<'_> = all_pairs.chunks_exact_mut(CARRY_BITS).map(Some).collect();
            let all = planes_from(&read, 0, active, true, &weights, rows);
            for first in [1usize, 24, 63] {
                let mut pairs = vec![[0u64; 2]; (PLANES - first) * CARRY_BITS];
                let rows: PairRows<'_> = pairs.chunks_exact_mut(CARRY_BITS).map(Some).collect();
                let part = planes_from(&read, first, active, true, &weights, rows);
                assert_eq!(part.len(), PLANES - first);
                for (p, (a, b)) in all[first..].iter().zip(&part).enumerate() {
                    let bad: Vec<usize> = (0..32).filter(|&i| a.first[i] != b.first[i]).collect();
                    assert!(bad.is_empty(), "active {active} first {first}: plane {} first sums differ at {bad:?}", first + p);
                    assert_eq!(a.products, b.products, "active {active} first {first}: plane {} products differ", first + p);
                }
                if let Some(i) = pairs.iter().zip(&all_pairs[first * CARRY_BITS..]).position(|(a, b)| a != b) {
                    panic!(
                        "active {active} first {first}: gate pairs differ at plane {} gate {}",
                        first + i / CARRY_BITS,
                        i % CARRY_BITS
                    );
                }
            }
        }
    }
}
