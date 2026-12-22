//! Reduce many independent assignments of a single signer circuit. The
//! verifier transposes its linear wiring once, then routes the external
//! port coefficients to their respective positions in the top block.
use super::*;
use arith::{Accum, Group, Source, Tape};
use primitives::field::{F192Unreduced as Acc, mul2};

mod emission;
pub(super) use emission::Emission;
pub(super) const DIRECT: bool = cfg!(all(target_arch = "x86_64", target_os = "linux"));

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Ext,
    Base,
    Bit,
}

/// Keep one coordinate for each distinct symbolic operand. Some
/// columns have the form k + bit for one child-wide offset k. Before
/// the first fold each such column needs one bit, stored as a byte.
/// The full terminal evaluation still uses the original committed rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Shared {
    pub picks: Vec<[u16; 2]>,
    pub small: Vec<[u16; 2]>,
    pub gates: Vec<[u16; 2]>,
}

// Before interpolation the translated coordinates hold one bit each.
// Only the public slot numbers control the choice of multiplication.
struct FirstDeltas<'a> {
    left: &'a [F],
    right: &'a [F],
    p: &'a [u8],
    q: &'a [u8],
}

impl<'a> FirstDeltas<'a> {
    fn new(a: &'a Products, b: &'a Products) -> Self {
        Self {
            left: a.ext.as_flattened(),
            right: b.ext.as_flattened(),
            p: a.translated.as_flattened(),
            q: b.translated.as_flattened(),
        }
    }

    // An unreduced product in a dot receives its common selector only
    // after addition and reduction. A singleton gets its own weight here.
    #[inline(always)]
    fn product<const DOT: bool>(&self, slots: [u16; 2], weight: F) -> Acc {
        let [i, j] = slots.map(usize::from);
        let n = self.left.len();
        let wide = |k: usize| self.left[k] + self.right[k];
        let bit = |k: usize| u64::from(self.p[k - n] ^ self.q[k - n]);
        let mask = |b: u64, x: F| {
            let m = b.wrapping_neg();
            F::new(x.c0 & m, x.c1 & m, x.c2 & m)
        };

        let value = match (i < n, j < n) {
            (true, true) => {
                let (x, y) = (wide(i), wide(j));
                if DOT {
                    return x.mul_unreduced(y);
                }
                x * y
            }
            (true, false) => mask(bit(j), wide(i)),
            (false, true) => mask(bit(i), wide(j)),
            (false, false) => {
                let selector = if DOT { F::ONE } else { weight };
                return Acc::from(mask(bit(i) & bit(j), selector));
            }
        };
        if DOT {
            Acc::from(value)
        } else {
            value.mul_unreduced(weight)
        }
    }
}

impl Shared {
    pub fn from_keys<K: Eq + std::hash::Hash>(
        keys: impl Iterator<Item = [(K, bool); 2]>,
    ) -> Option<Self> {
        let mut slots = std::collections::HashMap::new();
        let mut picks = [Vec::new(), Vec::new()];
        let mut gates = Vec::new();
        for (i, pair) in keys.enumerate() {
            if i >= usize::from(u16::MAX) / 2 {
                return None;
            }
            let mut pos = 2 * i;
            gates.push(pair.map(|(key, bit)| {
                let slot = slots.entry((key, bit)).or_insert_with(|| {
                    let group = &mut picks[usize::from(bit)];
                    let k = group.len() as u16;
                    group.push(pos as u16);
                    k
                });
                pos += 1;
                (bit, *slot)
            }));
        }
        for list in &mut picks {
            if !list.len().is_multiple_of(2) {
                list.push(*list.last()?);
            }
        }
        let [big, small] = picks;
        if big.len() + small.len() > 2 * gates.len() || big.len() >= 2 * gates.len() {
            return None;
        }
        let gates = gates
            .into_iter()
            .map(|g| g.map(|(bit, k)| if bit { big.len() as u16 + k } else { k }))
            .collect();
        let picks = big.as_chunks::<2>().0.to_vec();
        let small = small.as_chunks::<2>().0.to_vec();
        Some(Self {
            picks,
            small,
            gates,
        })
    }

    fn width(&self) -> usize {
        self.picks.len() + self.small.len()
    }

    /// For v = k + bit, v + low_bit(v) = k + low_bit(k), independent
    /// of the row. That offset cancels from every pair difference.
    pub fn pack(&self, row: &mut Products, group: Group, i: usize) -> Result<Vec<[F; 2]>> {
        ensure!(
            group.rows == 1024 && i < group.rows,
            "translated rows require a full group"
        );
        ensure!(
            row.ext.len() == self.gates.len(),
            "incorrect extension layout"
        );
        let dense = std::mem::take(&mut row.ext);
        let mut reserve = group.ext_capacity(i, row.pairs.len()) - dense.len();
        if i < group.rows / 2 {
            reserve += self.small.len();
        }
        let mut packed = Vec::with_capacity(self.picks.len() + reserve);
        let source = dense.as_flattened();
        packed.extend(self.picks.iter().map(|p| p.map(|j| source[usize::from(j)])));
        row.ext = packed;
        row.translated = self
            .small
            .iter()
            .map(|p| p.map(|j| (source[usize::from(j)].c0 & 1) as u8))
            .collect();
        Ok(dense)
    }

    #[cfg(test)]
    pub fn offsets(&self, row: &Products, original: &[[F; 2]]) -> Vec<[F; 2]> {
        assert_eq!(original.len(), self.gates.len());
        let full = row.ext.as_flattened();
        let small = row.translated.as_flattened();
        original
            .iter()
            .zip(&self.gates)
            .map(|(pair, slots)| {
                std::array::from_fn(|i| {
                    let k = usize::from(slots[i]);
                    let v = if k < full.len() {
                        full[k]
                    } else {
                        F::new(small[k - full.len()] as u64, 0, 0)
                    };
                    pair[i] + v
                })
            })
            .collect()
    }

    // Include every term in template order, including short and odd
    // ranges between dots. No random access depends on a delta value.
    #[inline(never)]
    fn first(&self, selectors: Selectors<'_>, a: &Products, b: &Products) -> Acc {
        let deltas = FirstDeltas::new(a, b);
        let single = |i: usize| deltas.product::<false>(self.gates[i], selectors.weights[i]);
        let mut total = Acc::ZERO;
        let mut start = 0;
        for dot in selectors.dots {
            for i in start..dot.start {
                total ^= single(i);
            }
            let mut sum = Acc::ZERO;
            for &slots in &self.gates[dot.clone()] {
                sum ^= deltas.product::<true>(slots, F::ONE);
            }
            total ^= sum.reduce().mul_unreduced(selectors.weights[dot.start]);
            start = dot.end;
        }
        for i in start..self.gates.len() {
            total ^= single(i);
        }
        total
    }

    #[inline(never)]
    fn weighted(&self, selectors: Selectors<'_>, a: &Products, b: &Products) -> Acc {
        let a = a.ext[..self.width()].as_flattened();
        let b = b.ext[..self.width()].as_flattened();
        selectors.weighted(self.gates.len(), |i| {
            self.gates[i].map(|j| a[usize::from(j)] + b[usize::from(j)])
        })
    }

    // Linear interpolation commutes with a fixed gather. Interpolate
    // each physical coordinate once, regardless of its occurrence count.
    #[inline(never)]
    fn fold(&self, a: &mut Products, b: &Products, t: F) {
        let first = !a.translated.is_empty();
        let n = if first {
            self.picks.len()
        } else {
            self.width()
        };
        let (dst, tail) = a.ext[..n].as_flattened_mut().as_chunks_mut::<4>();
        let (src, end) = b.ext[..n].as_flattened().as_chunks::<4>();
        for (x, y) in dst.iter_mut().zip(src) {
            let d = primitives::field::mul4([t; 4], std::array::from_fn(|i| x[i] + y[i]));
            for i in 0..4 {
                x[i] += d[i];
            }
        }
        for (x, y) in tail.iter_mut().zip(end) {
            *x += t * (*x + *y);
        }
        if first {
            assert_eq!(a.translated.len(), self.small.len());
            assert_eq!(b.translated.len(), self.small.len());
            // Interpolate a, b in {0,1} as a + t * (a + b). Only the
            // physical lower half survives and needs full field values.
            let lift = |a: u8, b: u8| {
                let mask = u64::from(a ^ b).wrapping_neg();
                F::new(u64::from(a) ^ (t.c0 & mask), t.c1 & mask, t.c2 & mask)
            };
            for (x, y) in a.translated.iter().zip(&b.translated) {
                a.ext.push([lift(x[0], y[0]), lift(x[1], y[1])]);
            }
            a.translated.clear();
        }
    }
}

#[derive(Clone, Copy)]
struct Selectors<'a> {
    weights: &'a [F],
    dots: &'a [std::ops::Range<usize>],
    shared: Option<&'a Shared>,
}

impl Selectors<'_> {
    // Reduce each repeated selector only once, after summing all its
    // products. Singletons and newly lifted base operands keep their
    // individual weights.
    #[inline(always)]
    fn weighted(self, n: usize, mut pair: impl FnMut(usize) -> [F; 2]) -> Acc {
        let mut total = Acc::ZERO;
        let mut start = 0;
        let single = |[x, y]: [F; 2], i| (x * y).mul_unreduced(self.weights[i]);
        for dot in self.dots {
            for i in start..dot.start {
                total ^= single(pair(i), i);
            }
            let mut sum = Acc::ZERO;
            for i in dot.clone() {
                let [x, y] = pair(i);
                sum ^= x.mul_unreduced(y);
            }
            total ^= sum.reduce().mul_unreduced(self.weights[dot.start]);
            start = dot.end;
        }
        for i in start..n {
            total ^= single(pair(i), i);
        }
        total
    }
}

// Compute the split once from the public template and share the same
// immutable routing mask across the independent signer assignments.
#[derive(Clone)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(super) struct Mask {
    flags: std::sync::Arc<[bool]>,
    packed: usize,
}

impl Mask {
    pub fn new(flags: &[bool], narrow: usize) -> Result<Option<Self>> {
        if flags.is_empty() {
            return Ok(None);
        }
        ensure!(flags.len() == narrow, "incorrect signer base product count");
        Ok(Some(Self {
            flags: flags.into(),
            packed: flags.iter().filter(|&&v| v).count(),
        }))
    }
}

#[derive(Default)]
#[cfg_attr(test, derive(Clone, Debug, PartialEq))]
pub(super) struct Products {
    // Only present during assignment. OR the full-width operands so
    // a high bit in either one rejects the row before it can be used.
    routing: Option<(Mask, u64)>,
    emission: Option<(std::sync::Arc<Emission>, usize)>,
    pairs: Vec<u8>,
    translated: Vec<[u8; 2]>,
    pub bits: Vec<u8>,
    pub base: Vec<[F64; 2]>,
    pub ext: Vec<[F; 2]>,
}
impl Products {
    pub fn reserve_base(&mut self, narrow: usize, mask: Option<&Mask>) -> usize {
        let packed = mask.map_or(0, |m| m.packed);
        self.base.reserve_exact(narrow - packed);
        self.pairs.reserve_exact(packed);
        self.routing = mask.cloned().map(|m| (m, 0));
        packed
    }

    #[inline(always)]
    pub fn narrow(&self) -> usize {
        self.base.len() + self.pairs.len()
    }

    #[inline(always)]
    pub fn push_base(&mut self, pair: [F64; 2]) {
        let i = self.narrow();
        if let Some((mask, operands)) = &mut self.routing {
            if mask.flags.get(i) == Some(&true) {
                let [x, y] = pair;
                *operands |= x.0 | y.0;
                self.pairs.push(x.0 as u8 | (y.0 as u8) << 1);
                return;
            }
        }
        self.base.push(pair);
    }

    #[cfg(any(test, all(target_arch = "aarch64", target_os = "macos")))]
    /// A descending run of rank counters multiplied by the same bit.
    /// The input pair at offset i is [(i == one), yes], so no value
    /// can be truncated. Only a wholly binary public mask uses the
    /// contiguous write, otherwise retain the ordinary per-gate route.
    pub(super) fn push_one_hot(&mut self, len: usize, one: Option<usize>, yes: bool) {
        assert!(one.is_none_or(|pos| pos < len));
        let start = self.narrow();
        if let Some((mask, operands)) = &mut self.routing
            && mask
                .flags
                .get(start..start + len)
                .is_some_and(|f| f.iter().all(|&v| v))
        {
            *operands |= u64::from(yes || one.is_some());
            let base = self.pairs.len();
            self.pairs.resize(base + len, u8::from(yes) << 1);
            if let Some(pos) = one {
                self.pairs[base + pos] |= 1;
            }
            return;
        }
        for i in 0..len {
            self.push_base([F64(u64::from(one == Some(i))), F64(u64::from(yes))]);
        }
    }

    pub fn finish_base(&mut self) -> Result<usize> {
        if let Some((mask, operands)) = &self.routing {
            ensure!(*operands <= 1, "non-Boolean product in packed signer fold");
            ensure!(
                self.narrow() == mask.flags.len(),
                "incorrect signer base product count"
            );
            ensure!(
                self.pairs.len() == mask.packed,
                "incorrect packed signer count"
            );
        }
        self.routing = None;
        Ok(self.narrow())
    }

    // Keep the original two-pass implementation for differential tests.
    #[cfg(test)]
    pub fn compact(&mut self, binary: &[bool], packed: usize) -> Result<()> {
        ensure!(
            self.base.len() == binary.len() && packed <= binary.len(),
            "incorrect signer base product count"
        );
        let mut ordinary = Vec::with_capacity(binary.len() - packed);
        let mut pairs = Vec::with_capacity(packed);
        let mut operands = 0;
        for (&[x, y], &flag) in self.base.iter().zip(binary) {
            if flag {
                operands |= x.0 | y.0;
                pairs.push(x.0 as u8 | (y.0 as u8) << 1);
            } else {
                ordinary.push([x, y]);
            }
        }
        ensure!(operands <= 1, "non-Boolean product in packed signer fold");
        ensure!(pairs.len() == packed, "incorrect packed signer count");
        self.base = ordinary;
        self.pairs = pairs;
        Ok(())
    }

    fn quadratic(&self, other: &Self, selectors: Selectors<'_>) -> F {
        let (mut s, start) = if let Some(layout) = selectors.shared {
            (layout.first(selectors, self, other), layout.gates.len())
        } else {
            let s = selectors.weighted(self.ext.len(), |i| {
                let [x, y] = self.ext[i];
                let [u, v] = other.ext.get(i).copied().unwrap_or([F::ZERO; 2]);
                [x + u, y + v]
            });
            (s, self.ext.len())
        };
        let base = &selectors.weights[start..];
        if other.base.is_empty() {
            for (&[x, y], &w) in self.base.iter().zip(base) {
                s ^= w.mul_base_unreduced(x * y);
            }
        } else {
            for ((&[x, y], &[u, v]), &w) in self.base.iter().zip(&other.base).zip(base) {
                s ^= w.mul_base_unreduced((x + u) * (y + v));
            }
        }
        s.reduce()
    }
    // Fold two pairs from the preceding round and immediately accumulate
    // the resulting pair's quadratic coefficient. This avoids rereading
    // both entire extension rows after a separate sweep over all signers.
    fn fold_pair(
        a: &mut Self,
        b: &mut Self,
        c: &Self,
        d: &Self,
        t: F,
        first: Option<(F, [&Self; 4])>,
        selectors: Selectors<'_>,
    ) -> F {
        let fold = |x: &mut [F; 2], y: &[F; 2]| {
            let [u, v] = mul2([t; 2], [x[0] + y[0], x[1] + y[1]]);
            x[0] += u;
            x[1] += v;
        };
        // All low-half rows exist. In the first fold, either high-half
        // row can be padding. The row lengths depend only on public data.
        let (mut s, start) = if let Some(layout) = selectors.shared {
            layout.fold(a, c, t);
            layout.fold(b, d, t);
            let mut total = layout.weighted(selectors, a, b);
            // Lifts are ordinary fresh pairs, appended after the shared
            // prefix. Their weights still follow every original gate.
            let mut next = layout.gates.len();
            for i in layout.width()..a.ext.len() {
                let x = &mut a.ext[i];
                let y = &mut b.ext[i];
                fold(x, &c.ext[i]);
                fold(y, &d.ext[i]);
                total ^= ((x[0] + y[0]) * (x[1] + y[1])).mul_unreduced(selectors.weights[next]);
                next += 1;
            }
            (total, next)
        } else {
            let s = selectors.weighted(a.ext.len(), |i| {
                let x = &mut a.ext[i];
                let y = &mut b.ext[i];
                fold(x, c.ext.get(i).unwrap_or(&[F::ZERO; 2]));
                fold(y, d.ext.get(i).unwrap_or(&[F::ZERO; 2]));
                [x[0] + y[0], x[1] + y[1]]
            });
            (s, a.ext.len())
        };
        let base = &selectors.weights[start..];
        if base.is_empty() {
            return s.reduce();
        }
        // For the first fold retain the original low and high base rows.
        // If p(X) = (x + X(x+u))(y + X(y+v)), interpolate p(t) from
        // xy, uv and (x+u)(y+v) after summing each with the gate weights.
        let Some((r, [e, f, g, h])) = first else {
            let mut sums = [Acc::ZERO; 3];
            for (i, ((&[x, y], &[u, v]), &w)) in a.base.iter().zip(&b.base).zip(base).enumerate() {
                let [j, k] = c.base_at(i);
                let [l, m] = d.base_at(i);
                let (x, y, j, k) = (x + u, y + v, j + l, k + m);
                sums[0] ^= w.mul_base_unreduced(x * y);
                sums[1] ^= w.mul_base_unreduced(j * k);
                sums[2] ^= w.mul_base_unreduced((x + j) * (y + k));
            }
            let [lo, hi, top] = sums.map(Acc::reduce);
            return s.reduce() + lo + t * (lo + hi + (F::ONE + t) * top);
        };

        // Lift straight to the assignment after both challenges. A single
        // base-to-extension conversion replaces the two ordinary folds.
        let rt = r * t;
        let lift = |x: [F64; 2], y: [F64; 2], z: [F64; 2], v: [F64; 2]| {
            std::array::from_fn(|j| {
                let a = x[j] + y[j];
                let b = x[j] + z[j];
                let c = a + z[j] + v[j];
                F::from(x[j])
                    + (t.mul_base_unreduced(a) ^ r.mul_base_unreduced(b) ^ rt.mul_base_unreduced(c))
                        .reduce()
            })
        };
        for (i, ((&x, &y), &w)) in a.base.iter().zip(&b.base).zip(base).enumerate() {
            let x = lift(x, c.base[i], e.base_at(i), g.base_at(i));
            let y = lift(y, d.base[i], f.base_at(i), h.base_at(i));
            a.ext.push(x);
            b.ext.push(y);
            s ^= ((x[0] + y[0]) * (x[1] + y[1])).mul_unreduced(w);
        }
        a.base = Vec::new();
        b.base = Vec::new();
        s.reduce()
    }

    fn base_at(&self, i: usize) -> [F64; 2] {
        self.base.get(i).copied().unwrap_or([F64::ZERO; 2])
    }
}

// Four high-coordinate challenges can be processed without expanding
// Boolean gate inputs into F192. In a 16-row group, the first four
// quadratics need 8*1 + 4*3 + 2*9 + 1*27 weighted Boolean sums. BitFold
// computes 64 of those at once, leaving one masked scalar sum.
//
// Only the basis coefficients are challenge independent. We still send
// each round's two scalars, sample, then evaluate the next polynomial.
mod binary {
    use super::*;
    use primitives::bit_fold::BitFold;

    const POS: [usize; 4] = [0, 8, 20, 38];
    const TERMS: [usize; 4] = [1, 3, 9, 27];
    // On NEON each input byte costs two table shuffles, one per nibble.
    // Put the pair of signer i in the low nibble, i + 8 in the high
    // nibble, so both tables do useful work. Keep GFNI's existing layout.
    const COLUMNS: usize = if cfg!(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    )) {
        8
    } else {
        16
    };
    type Planes = [[u8; 64]; COLUMNS];

    fn offset(i: usize) -> usize {
        8 * (i % COLUMNS) + 4 * (i / COLUMNS)
    }
    struct Tile {
        coeff: [F; 65],
        planes: Vec<Planes>,
    }
    pub(super) struct Fold {
        tiles: Vec<Tile>,
        pub weights: Vec<F>,
    }

    // The two low limbs of this linear map collect the 64 XORs.
    // The low bits of the last limb carry the 65th pair.
    fn projection() -> BitFold {
        let mut map = [F::ZERO; 8 * COLUMNS];
        let mut coordinate = 0;
        for (depth, terms) in TERMS.into_iter().enumerate() {
            let half = 8 >> depth;
            for pair in 0..half {
                for mut code in 0..terms {
                    let mut mask = (1u16 << pair) | (1u16 << (pair + half));
                    for bit in 0..depth {
                        let high = mask << (8 >> bit);
                        mask = match code % 3 {
                            0 => mask,
                            1 => high,
                            _ => mask ^ high,
                        };
                        code /= 3;
                    }
                    for k in 0..16 {
                        if mask >> k & 1 == 0 {
                            continue;
                        }
                        let row = &mut map[offset(k)..];
                        if coordinate < 64 {
                            row[0].c0 |= 1 << coordinate;
                            row[1].c1 |= 1 << coordinate;
                        } else {
                            row[0].c2 = 1;
                            row[1].c2 = 2;
                        }
                    }
                    coordinate += 1;
                }
            }
        }
        assert_eq!(coordinate, 65);
        BitFold::new(&map)
    }

    #[test]
    fn binary_lift_keeps_little_endian_signer_order_and_zero_padding() {
        // Apply both lift matrices to basis vectors at all 16 signer
        // positions. Gate 64 starts a new block with 63 zero lanes.
        let rows: Vec<_> = (0..16usize)
            .map(|i| Products {
                pairs: (0..65usize)
                    .map(|g| {
                        if g % 16 == i {
                            ((1 + g / 16) & 3) as u8
                        } else {
                            0
                        }
                    })
                    .collect(),
                ..Default::default()
            })
            .collect();
        let point = [
            F::new(0x0123_4567_89ab_cdef, 9, 3),
            F::new(19, 0x8123_4567_89ab_cdef, 12),
            F::new(4, 7, 0xfedc_ba98_7654_3210),
            F::new(81, 39, 24),
        ];
        let lift = Fold::lift(&point);
        let expected: [F; 16] = std::array::from_fn(|i| {
            point.iter().enumerate().fold(F::ONE, |v, (k, &t)| {
                v * if i >> k & 1 == 0 { F::ONE + t } else { t }
            })
        });
        for count in 1..=16 {
            let fold = Fold::prepare(&rows[..count], 16, vec![F::ONE; 65]).unwrap();
            assert_eq!(fold.tiles[0].planes.len(), 2);
            for (block, plane) in fold.tiles[0].planes.iter().enumerate() {
                for (side, matrix) in lift.iter().enumerate() {
                    let mut got = [F::ZERO; 64];
                    matrix.fold_columns(plane, &mut got);
                    for (j, &actual) in got.iter().enumerate() {
                        let g = 64 * block + j;
                        let i = g % 16;
                        let set = g < 65 && i < count && rows[i].pairs[g] >> side & 1 == 1;
                        let want = if set { expected[i] } else { F::ZERO };
                        assert_eq!(actual, want, "count {count}, gate {g}, side {side}");
                    }
                }
            }
        }
    }

    impl Tile {
        fn new(rows: [&[u8]; 16], weights: &[F], projection: &BitFold, folds: &[BitFold]) -> Self {
            let mut coeff = [F::ZERO; 65];
            let mut planes = Vec::with_capacity(weights.len().div_ceil(64));
            for (block, fold) in folds.iter().enumerate() {
                let mut columns = [[0u8; 64]; 64];
                for p in 0..8 {
                    let start = 512 * block + 64 * p;
                    if start >= weights.len() {
                        break;
                    }
                    let count = (weights.len() - start).min(64);
                    let mut plane = [[0; 64]; COLUMNS];
                    for (i, src) in rows.iter().enumerate() {
                        if src.is_empty() {
                            continue;
                        }
                        let dst = &mut plane[i % COLUMNS][..count];
                        let pairs = &src[start..][..count];
                        if i < COLUMNS {
                            dst.copy_from_slice(pairs);
                        } else {
                            for (byte, &pair) in dst.iter_mut().zip(pairs) {
                                *byte |= pair << 4;
                            }
                        }
                    }
                    let mut image = [F::ZERO; 64];
                    projection.fold_columns(&plane, &mut image);
                    planes.push(plane);
                    for (i, group) in image.as_chunks::<8>().0.iter().enumerate() {
                        let products = group.map(|v| (v.c0 & v.c1).to_le_bytes());
                        primitives::bits::bit_transpose_64bytes(
                            products.as_flattened().try_into().unwrap(),
                            &mut columns[8 * p + i],
                        );
                    }
                    for (&v, &w) in image.iter().zip(&weights[start..]) {
                        let mask = (v.c2 & (v.c2 >> 1) & 1).wrapping_neg();
                        coeff[64] += F::new(w.c0 & mask, w.c1 & mask, w.c2 & mask);
                    }
                }
                let mut partial = [F::ZERO; 64];
                fold.fold_columns(&columns, &mut partial);
                for (x, y) in coeff.iter_mut().zip(partial) {
                    *x += y;
                }
            }
            Self { coeff, planes }
        }
    }

    impl Fold {
        pub fn prepare(rows: &[Products], n: usize, weights: Vec<F>) -> Option<Self> {
            if weights.is_empty() {
                return None;
            }
            assert!(n >= 16 && n.is_power_of_two() && rows.len() <= n);
            let stride = n / 16;
            let projection = projection();
            let folds: Vec<_> = weights
                .par_chunks(512)
                .map(|w| {
                    let mut padded = [F::ZERO; 512];
                    padded[..w.len()].copy_from_slice(w);
                    BitFold::new(&padded)
                })
                .collect();
            let tiles = (0..stride)
                .into_par_iter()
                .map(|i| {
                    let src = std::array::from_fn(|j| {
                        rows.get(i + j * stride).map_or(&[][..], |r| &r.pairs[..])
                    });
                    Tile::new(src, &weights, &projection, &folds)
                })
                .collect();
            Some(Self { tiles, weights })
        }

        pub fn quadratic(&self, i: usize, prev: &[F]) -> F {
            let stride = self.tiles.len();
            let mut n = TERMS[prev.len()];
            let at = POS[prev.len()] + (i / stride) * n;
            let mut q = [F::ZERO; 27];
            q[..n].copy_from_slice(&self.tiles[i % stride].coeff[at..][..n]);
            for &t in prev.iter().rev() {
                n /= 3;
                for k in 0..n {
                    let j = 3 * k;
                    q[k] = q[j] + t * (q[j] + q[j + 1] + (F::ONE + t) * q[j + 2]);
                }
            }
            q[0]
        }

        pub fn lift(prev: &[F]) -> [BitFold; 2] {
            assert_eq!(prev.len(), 4);
            let eq = eq_table_serial(prev);
            std::array::from_fn(|side| {
                let mut w = [F::ZERO; 8 * COLUMNS];
                for (i, &v) in eq.iter().enumerate() {
                    w[offset(i) + side] = v;
                }
                BitFold::new(&w)
            })
        }

        // At the fifth round the general products have just been folded
        // with challenge four. Bring the Boolean products to the same
        // point, append them in stable order and add this pair's term.
        pub fn lift_pair(
            &self,
            i: usize,
            lift: &[BitFold; 2],
            a: &mut Products,
            b: &mut Products,
        ) -> F {
            let eval = |p: &Planes| {
                let mut x = [F::ZERO; 64];
                let mut y = [F::ZERO; 64];
                lift[0].fold_columns(p, &mut x);
                lift[1].fold_columns(p, &mut y);
                (x, y)
            };
            let left = &self.tiles[i].planes;
            let right = &self.tiles[i + self.tiles.len() / 2].planes;
            let mut sum = Acc::ZERO;
            for ((u, v), weights) in left.iter().zip(right).zip(self.weights.chunks(64)) {
                let (x, y) = eval(u);
                let (r, s) = eval(v);
                for (k, &w) in weights.iter().enumerate() {
                    a.ext.push([x[k], y[k]]);
                    b.ext.push([r[k], s[k]]);
                    sum ^= ((x[k] + r[k]) * (y[k] + s[k])).mul_unreduced(w);
                }
            }
            sum.reduce()
        }
    }
}

#[cfg(any(all(target_arch = "aarch64", target_os = "macos"), test))]
mod diagonal;

fn diagonal_cpu(rows: &[Products], weights: &[F]) -> Vec<F> {
    rows.par_iter()
        .map(|row| {
            row.bits
                .iter()
                .zip(weights)
                .fold(F::ZERO, |s, (&v, &w)| if v == 1 { s + w } else { s })
        })
        .collect()
}

fn diagonal_sums(rows: &[Products], weights: &[F]) -> Vec<F> {
    let trace = std::env::var_os("CROSSLINK_SME_TRACE").is_some();
    #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
    if rows.len() >= 256 && weights.len() >= 512 && crosslink_sme::available() {
        let sums = diagonal::sums(rows, weights, crosslink_sme::plane_counts);
        if trace {
            eprintln!(
                "signer diagonal: backend=sme rows={} gates={} planes={}",
                rows.len(),
                weights.len(),
                rows.len().div_ceil(diagonal::LANES)
            );
        }
        return sums;
    }
    if trace {
        eprintln!(
            "signer diagonal: backend=cpu rows={} gates={}",
            rows.len(),
            weights.len()
        );
    }
    diagonal_cpu(rows, weights)
}

// U_i is the rho-weighted sum of the residuals in row i. Initially each
// U_i is zero. For the next high bit, U(X) = U_0 + X(U_0 + U_1)
// + X(1+X) sum_k rho_k (A_0+A_1)_k (B_0+B_1)_k. The selector asks for
// the interpolation of U_0 and U_1, so only two scalars need transmitting.
fn prove_rows(
    ps: &mut ProverState,
    mut rows: Vec<Products>,
    u: &[F],
    rho: &[F],
    flags: &[bool],
    dots: &[std::ops::Range<usize>],
    shared: Option<&Shared>,
) -> Vec<F> {
    let n = 1 << u.len();
    // For diagonal bit gates the quadratic coefficient is a sum of
    // squares. Keep D_i = Σ_k rho_k x_ik². Initially x is a bit, and
    // squaring is additive, so folding a pair only needs D_i and D_j.
    let (rho, bit_weights) = rho.split_at(rho.len() - rows[0].bits.len());
    // Keep the gate ordering within each class. At the fifth round the
    // deferred operands and weights will both append after regular ones.
    assert!(shared.is_none() || rows.len() == n);
    let (wide, base) = rho.split_at(shared.map_or(rows[0].ext.len(), |p| p.gates.len()));
    // Only the original extension prefix participates in these groups.
    // Both kinds of later lifts append after that immutable prefix.
    let mut end = 0;
    for dot in dots {
        assert!(end <= dot.start && dot.start < dot.end && dot.end <= wide.len());
        assert!(wide[dot.clone()].iter().all(|&w| w == wide[dot.start]));
        end = dot.end;
    }
    let mut ordinary = Vec::with_capacity(rho.len());
    let mut packed = Vec::new();
    ordinary.extend_from_slice(wide);
    if flags.is_empty() {
        ordinary.extend_from_slice(base);
    } else {
        assert_eq!(flags.len(), base.len());
        for (&bit, &w) in flags.iter().zip(base) {
            if bit {
                packed.push(w);
            } else {
                ordinary.push(w);
            }
        }
    }
    for row in &rows {
        assert_eq!(row.bits.len(), bit_weights.len());
        assert_eq!(row.ext.len(), shared.map_or(wide.len(), |p| p.picks.len()));
        assert_eq!(row.translated.len(), shared.map_or(0, |p| p.small.len()));
        assert_eq!(row.base.len(), ordinary.len() - wide.len());
        assert_eq!(row.pairs.len(), packed.len());
    }
    let mut diag = diagonal_sums(&rows, bit_weights);
    let mut early = binary::Fold::prepare(&rows, n, packed);
    #[cfg(target_arch = "aarch64")]
    if std::env::var_os("CROSSLINK_SME_TRACE").is_some() {
        let backend = if early.is_some() { "neon" } else { "ordinary" };
        eprintln!(
            "signer fold: backend={backend} rows={} pairs={}",
            rows.len(),
            rows[0].pairs.len()
        );
    }
    diag.resize(n, F::ZERO);
    rows.resize_with(n, Products::default);
    let mut residuals = vec![F::ZERO; n];
    let mut point = vec![F::ZERO; u.len()];
    for d in (0..u.len()).rev() {
        let half = 1 << d;
        // The first pass starts from the original rows. Each subsequent
        // pass consumes four quarters using the previous challenge first.
        let (current, upper) = rows.split_at_mut(2 * half);
        let (lo, hi) = current.split_at_mut(half);
        let (left, right) = residuals.split_at_mut(half);
        let weights = eq_table_serial(&u[..d]);
        let prev = &point[d + 1..];
        let lift = (early.is_some() && prev.len() == 4).then(|| binary::Fold::lift(prev));
        let selectors = Selectors {
            weights: &ordinary,
            dots,
            shared,
        };
        let coeff = lo
            .par_iter_mut()
            .zip_eq(hi.par_iter_mut())
            .enumerate()
            .map(|(i, (a, b))| {
                let mut q = if upper.is_empty() {
                    a.quadratic(b, selectors)
                } else {
                    let first = (d + 3 == u.len()).then(|| {
                        let high = &upper[2 * half..];
                        (point[d + 2], std::array::from_fn(|k| &high[k * half + i]))
                    });
                    Products::fold_pair(
                        a,
                        b,
                        &upper[i],
                        &upper[i + half],
                        point[d + 1],
                        first,
                        selectors,
                    )
                };
                if let Some(data) = &early {
                    q += if let Some(lift) = &lift {
                        data.lift_pair(i, lift, a, b)
                    } else {
                        data.quadratic(i, prev)
                    };
                }
                (left[i] + right[i], q + diag[i] + diag[i + half])
            })
            .collect::<Vec<_>>();
        if lift.is_some() {
            ordinary.extend(early.take().unwrap().weights);
        }
        // Keep the original high base operands until the second fold.
        if d + 2 != u.len() {
            rows.truncate(2 * half);
        }
        let mut linear = F::ZERO;
        let mut square = F::ZERO;
        for (&(a, c), w) in coeff.iter().zip(weights) {
            linear += a * w;
            square += c * w;
        }
        ps.add_scalars(&[linear, square]);
        let x = ps.sample();
        point[d] = x;
        if d == 0 {
            break;
        }
        let sq = x * x;
        for i in 0..half {
            diag[i] = diag[i] + sq * (diag[i] + diag[i + half]);
        }
        let t = x + sq;
        for (v, (a, c)) in left.iter_mut().zip(coeff) {
            *v += x * a + t * c;
        }
        residuals.truncate(half);
    }
    point
}

fn read_rows(t: &mut Transcript<'_>, u: &[F]) -> Result<(Vec<F>, F)> {
    let mut point = vec![F::ZERO; u.len()];
    let mut claim = F::ZERO;
    for d in (0..u.len()).rev() {
        let linear = from_scalar(t.next_scalar()?);
        let square = from_scalar(t.next_scalar()?);
        let x = from_scalar(t.sample());
        claim += (u[d] + x) * linear + x * (F::ONE + x) * square;
        point[d] = x;
    }
    Ok((point, claim))
}

fn columns(q: &[F64], out: &mut [F], eq: &[F]) {
    let width = out.len();
    out.par_chunks_mut(256).enumerate().for_each(|(i, slice)| {
        let mut acc = [Acc::ZERO; 256];
        for (r, &weight) in q.chunks_exact(width).zip(eq) {
            for (dst, &v) in acc.iter_mut().zip(&r[256 * i..]) {
                *dst ^= weight.mul_base_unreduced(v);
            }
        }
        for (v, s) in slice.iter_mut().zip(acc) {
            *v = s.reduce();
        }
    });
}

fn placed(point: &[F], band: proof::Band) -> F {
    let log = band.width.ilog2() as usize;
    point[log..].iter().enumerate().fold(F::ONE, |v, (j, &x)| {
        v * if (band.first >> (log + j)) & 1 == 1 {
            x
        } else {
            F::ONE + x
        }
    })
}

fn open(band: proof::Band, p: &[F], r: &[F], value: F) -> pcs::StackClaim {
    let mut low_point = p[..band.width.ilog2() as usize].to_vec();
    low_point.extend_from_slice(r);
    pcs::StackClaim::Point {
        offset: band.offset,
        low_point,
        value,
    }
}

// The row point is fixed before the gate reduction. The gate point fixes
// the linear combination of committed columns. Only then can the prover
// send its inner product and reduce it to the aligned column bands.
pub(super) fn reduce(
    s: &mut Session<'_, '_>,
    index: usize,
    g: Group,
    tape: Tape,
    rows: Vec<Products>,
    inputs: Vec<Vec<Source>>,
    factors: &factors::Factors,
) -> Result<()> {
    let log = g.rows.next_power_of_two().ilog2() as usize;
    let depth = g.gates.next_power_of_two().ilog2() as usize;
    let mut cols = Vec::new();
    let wired = g.ports - factors::PORTS;
    let (r, rho, p, terminal, beta) = match s {
        Session::Prepare => return Ok(()),
        Session::Write(ps, out, claims) => {
            let u = ps.sample_vec(log);
            let rho = tape.selectors(eq_table_serial(&ps.sample_vec(depth)));
            let mut order = Vec::with_capacity(g.gates);
            for kind in [Kind::Ext, Kind::Base, Kind::Bit] {
                order.extend(
                    tape.gate_kinds()
                        .zip(&rho)
                        .filter_map(|(base, &w)| (base == kind).then_some(w)),
                );
            }
            let packed = tape.binary.iter().filter(|&&flag| flag).count();
            ensure!(
                (tape.binary.is_empty() || tape.binary.len() == g.narrow)
                    && rows.len() == g.rows
                    && rows.iter().all(|row| {
                        row.pairs.len() == packed
                            && row.bits.len() == g.bits
                            && row.base.len() + row.pairs.len() == g.narrow
                            && if let Some(layout) = &tape.shared {
                                g.rows == 1024
                                    && row.ext.len() == layout.picks.len()
                                    && row.translated.len() == layout.small.len()
                                    && layout.gates.len() + g.bits + g.narrow == g.gates
                            } else {
                                row.ext.len() + g.bits + g.narrow == g.gates
                            }
                    }),
                "inconsistent signer product widths"
            );
            // Keep both optimizations off for short inputs and targets
            // without a supported SIMD fold.
            let dots = if tape.binary.is_empty() {
                Vec::new()
            } else {
                tape.extension_dots()
            };
            let (r, ()) = rayon::join(
                || {
                    prove_rows(
                        ps,
                        rows,
                        &u,
                        &order,
                        &tape.binary,
                        &dots,
                        tape.shared.as_ref(),
                    )
                },
                || claims.apply_pending(out),
            );
            let eq = eq_table_serial(&r);
            cols.resize(g.width(), F::ZERO);
            for &band in &claims.bands[index] {
                let q = &claims.q[band.offset..][..band.span(g)];
                columns(q, &mut cols[band.range()], &eq);
            }
            let mut folded = vec![Acc::ZERO; g.ports];
            for (src, &e) in inputs.iter().zip(&eq) {
                for (v, x) in folded.iter_mut().zip(src) {
                    *v ^= e.mul_unreduced(x.v);
                }
            }
            let mut ports = folded.into_iter().map(Acc::reduce).collect::<Vec<_>>();
            factors.fold(&eq[..g.rows], &mut ports[wired..]);
            let mut gates = tape.evaluate(&ports, &cols, active_weight(&r, g.rows));
            for (v, &w) in gates.iter_mut().zip(&rho) {
                v.x *= w;
                v.z *= w;
            }
            gates.resize(rho.len(), Triple::default());
            let p = gkr::prove_layer::<1>(ps, &mut gates);
            let Triple { x, y, z } = gates[0];
            ps.add_scalars(&[x, y, z]);
            (r, rho, p, [x, y, z], ps.sample())
        }
        Session::Read(t, _, _) => {
            let u = samples(t, log);
            let rho = tape.selectors(eq_table_serial(&samples(t, depth)));
            let (r, claim) = read_rows(t, &u)?;
            let (p, claim) = gkr::read_layer(t, depth, claim)?;
            let [x, y, z] = [t.next_scalar()?, t.next_scalar()?, t.next_scalar()?].map(from_scalar);
            ensure!(claim == x * y + z, "invalid signer reduction");
            (r, rho, p, [x, y, z], from_scalar(t.sample()))
        }
    };
    let mut a = Accum {
        hash: 0,
        start: g.ports,
        weights: vec![F::ZERO; g.ports + g.width()],
        target: F::ZERO,
    };
    tape.transpose(&mut a, arith::Selector::Dense(&rho), &p, beta, F::ONE);
    let (ports, internal) = a.weights.split_at(g.ports);
    let eq = eq_table_serial(&r);
    let (direct, implicit) = ports.split_at(wired);
    let positional = factors.check(s, &eq[..g.rows], implicit)?;
    let (linear, mix, out) = match s {
        Session::Prepare => unreachable!(),
        Session::Write(ps, out, claims) => {
            let linear = cols
                .iter()
                .zip(internal)
                .fold(Acc::ZERO, |v, (&x, &w)| v ^ x.mul_unreduced(w))
                .reduce();
            ps.add_scalar(linear);
            let mut products = cols
                .iter()
                .copied()
                .zip(internal)
                .map(|(y, &x)| Triple { x, y, z: F::ZERO })
                .collect();
            let p = gkr::prove_layer::<1>(ps, &mut products);
            let mut sum = F::ZERO;
            for &band in &claims.bands[index] {
                let weights = eq_table_serial(&p[..band.width.ilog2() as usize]);
                let v = cols[band.range()]
                    .iter()
                    .zip(weights)
                    .fold(Acc::ZERO, |a, (&x, w)| a ^ x.mul_unreduced(w))
                    .reduce();
                ps.add_scalar(v);
                sum += placed(&p, band) * v;
                claims.points.push(open(band, &p, &r, v));
            }
            ensure!(sum == products[0].y, "misplaced signer columns");
            (linear, ps.sample(), out)
        }
        Session::Read(t, out, claims) => {
            let linear = from_scalar(t.next_scalar()?);
            let (p, claim) = gkr::read_layer(t, g.width().ilog2() as usize, linear)?;
            let mut value = F::ZERO;
            for &band in &claims.bands[index] {
                let v = from_scalar(t.next_scalar()?);
                value += placed(&p, band) * v;
                claims.points.push(open(band, &p, &r, v));
            }
            let w = internal
                .iter()
                .zip(eq_table_serial(&p))
                .fold(Acc::ZERO, |v, (&x, y)| v ^ x.mul_unreduced(y))
                .reduce();
            ensure!(w * value == claim, "invalid signer columns");
            (linear, from_scalar(t.sample()), out)
        }
    };
    let [x, y, z] = terminal;
    out.target += mix
        * (x + beta * (y + beta * z) + linear + positional + a.target * active_weight(&r, g.rows));
    for (src, e) in inputs.into_iter().zip(eq) {
        let w = mix * e;
        assert_eq!(src.len(), wired);
        for (v, &k) in src.into_iter().zip(direct) {
            v.forward(out, w * k);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translated_extensions_masked_products_match_scalar_in_all_positions() -> Result<()> {
        // Three wide and three translated coordinates exercise odd padding
        // in both lists. Repeated occurrences retain their own weights.
        let keys = [
            [0u64, 1],
            [1, 0],
            [0, 3],
            [3, 1],
            [4, 3],
            [2, 4],
            [4, 1],
            [3, 5],
            [0, 1],
            [1, 5],
            [1, 0],
            [3, 3],
            [0, 0],
            [3, 2],
            [2, 3],
            [1, 3],
            [5, 1],
        ];
        let layout = Shared::from_keys(keys.map(|p| p.map(|k| (k, k < 3))).into_iter()).unwrap();
        assert_eq!((layout.picks.len(), layout.small.len()), (2, 2));
        let group = Group {
            rows: 1024,
            gates: keys.len(),
            ..Default::default()
        };
        let f = |n: u64| F::new(n, n.rotate_left(41), n.wrapping_mul(0x9824_12db_4cbe_e693));
        let row = |pattern: u64, seed: u64| {
            let input = |j: u64| {
                if j < 3 {
                    f(j + 313) + F::new((pattern >> j) & 1, 0, 0)
                } else {
                    f(seed * (j + 5))
                }
            };
            Products {
                ext: keys.map(|p| p.map(input)).to_vec(),
                ..Default::default()
            }
        };
        let emit = Emission::compile(&layout, &Tape::default(), group, &[]).unwrap();
        let mut invalid = layout.clone();
        invalid.small[0][0] = invalid.picks[0][0];
        assert!(Emission::compile(&invalid, &Tape::default(), group, &[]).is_none());
        invalid.small[0][0] = u16::MAX;
        assert!(Emission::compile(&invalid, &Tape::default(), group, &[]).is_none());
        let mut short = Products::default();
        short.begin_emission(&emit, group, 0, 0);
        assert!(short.finish_emission().is_err());
        for pattern in 0..64u64 {
            let mut a = row(pattern, 3);
            let mut b = row(pattern >> 3, 7);
            let dense_a = layout.pack(&mut a, group, 0)?;
            let dense_b = layout.pack(&mut b, group, 512)?;
            let mut direct = Products::default();
            direct.begin_emission(&emit, group, 0, 0);
            for &pair in &dense_a {
                direct.push_ext(pair);
            }
            direct.finish_emission()?;
            assert_eq!(direct, a);
            let delta = FirstDeltas::new(&a, &b);
            let scalar = |i: usize| {
                let [x, y] = dense_a[i];
                let [u, v] = dense_b[i];
                (x + u) * (y + v)
            };
            for (i, &slots) in layout.gates.iter().enumerate() {
                for w in [F::ZERO, F::ONE, f(i as u64 + 10)] {
                    assert_eq!(delta.product::<false>(slots, w).reduce(), scalar(i) * w);
                    assert_eq!(delta.product::<true>(slots, w).reduce(), scalar(i));
                }
            }
            for n in 1..=keys.len() {
                let mut prefix = layout.clone();
                prefix.gates.truncate(n);
                for dots in [vec![], vec![0..n], vec![n - 1..n], vec![1..4, 4..9, 10..13]] {
                    if dots.iter().any(|span| span.end > n) {
                        continue;
                    }
                    let mut weights = (0..n).map(|i| f(i as u64 + 1)).collect::<Vec<_>>();
                    for span in &dots {
                        let w = weights[span.start];
                        weights[span.clone()].fill(w);
                    }
                    let selectors = Selectors {
                        weights: &weights,
                        dots: &dots,
                        shared: Some(&prefix),
                    };
                    let expected = (0..n).fold(F::ZERO, |s, i| s + scalar(i) * weights[i]);
                    assert_eq!(prefix.first(selectors, &a, &b).reduce(), expected);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn translated_extensions_match_every_fold_and_full_transcript() -> Result<()> {
        let keys = [
            [0u64, 1],
            [1, 2],
            [3, 0],
            [2, 4],
            [0, 1],
            [4, 3],
            [1, 1],
            [0, 0],
            [4, 0],
            [2, 3],
            [0, 4],
            [1, 3],
        ];
        let layout = Shared::from_keys(keys.map(|p| p.map(|k| (k, k < 3))).into_iter()).unwrap();
        assert_eq!((layout.picks.len(), layout.small.len()), (1, 2));
        let group = Group {
            rows: 1024,
            gates: 16,
            bits: 1,
            narrow: 3,
            ..Default::default()
        };
        let f = |n: u64| F::new(n, n.rotate_left(37), n.wrapping_mul(0x9e3779b97f4a7c15));
        let mut rows = Vec::new();
        for i in 0..group.rows as u64 {
            let operand = |j: u64| {
                if j < 3 {
                    let bit = (i.wrapping_mul(0x8123_0023_ab33_7777) >> (24 + 9 * j)) & 1;
                    f(j + 91) + F::new(bit, 0, 0)
                } else {
                    f(i * 43 + j * 19)
                }
            };
            rows.push(Products {
                ext: keys.map(|p| p.map(operand)).to_vec(),
                base: vec![[F64(i), F64(i * i)]],
                pairs: vec![(i % 4) as u8, (i % 3) as u8],
                bits: vec![(i & 1) as u8],
                ..Default::default()
            });
        }
        let dense = rows.clone();
        assert!(
            layout
                .pack(
                    &mut rows[0],
                    Group {
                        rows: 1023,
                        ..group
                    },
                    0
                )
                .is_err()
        );
        for (i, row) in rows.iter_mut().enumerate() {
            let _ = layout.pack(row, group, i)?;
        }
        let offsets = layout.offsets(&rows[0], &dense[0].ext);
        assert!(offsets.iter().flatten().any(|&x| x != F::ZERO));
        // Check every slot before the first challenge and after *every*
        // high-bit fold, including the final point, for 0, 1 and general t.
        for initial in [F::ZERO, F::ONE, f(17)] {
            let (mut full, mut packed) = (dense.clone(), rows.clone());
            for depth in 0..=10 {
                for (row, original) in packed.iter().zip(&full) {
                    assert_eq!(layout.offsets(row, &original.ext), offsets);
                }
                let half = full.len() / 2;
                if half == 0 {
                    break;
                }
                // Compare each row pair's complete weighted quadratic
                // coefficient directly at this depth, before interpolation.
                let mut weights = (0..keys.len()).map(|i| f(3 + i as u64)).collect::<Vec<_>>();
                weights[1..7].fill(f(37));
                let selectors = Selectors {
                    weights: &weights,
                    dots: &[1..7],
                    shared: Some(&layout),
                };
                for i in 0..half {
                    let actual = if depth == 0 {
                        layout.first(selectors, &packed[i], &packed[i + half])
                    } else {
                        layout.weighted(selectors, &packed[i], &packed[i + half])
                    };
                    let expected = (0..keys.len()).fold(F::ZERO, |s, j| {
                        let [x, y] = full[i].ext[j];
                        let [u, v] = full[i + half].ext[j];
                        s + (x + u) * (y + v) * weights[j]
                    });
                    assert_eq!(actual.reduce(), expected);
                }
                let t = if depth == 0 { initial } else { f(19 + depth) };
                let (lo, hi) = full.split_at_mut(half);
                let (left, right) = packed.split_at_mut(half);
                for i in 0..half {
                    for (x, y) in lo[i].ext.iter_mut().zip(&hi[i].ext) {
                        for j in 0..2 {
                            x[j] = x[j] + t * (x[j] + y[j]);
                        }
                    }
                    layout.fold(&mut left[i], &right[i], t);
                }
                full.truncate(half);
                packed.truncate(half);
            }
        }
        let run = |rows, layout: Option<&Shared>| {
            let mut ps = ProverState::from_label(b"translated signer extensions");
            let u = ps.sample_vec(10);
            let mut rho = ps.sample_vec(16);
            rho[1..7].fill(f(37));
            let point = prove_rows(
                &mut ps,
                rows,
                &u,
                &rho,
                &[true, false, true],
                &[1..7],
                layout,
            );
            (point, ps.into_proof())
        };
        assert_eq!(run(dense, None), run(rows, Some(&layout)));
        Ok(())
    }

    #[test]
    fn packing_checks_both_operands_before_use() {
        for x in [[F64(2), F64(1)], [F64(0), F64(1 << 63)]] {
            let mut products = Products {
                base: vec![x],
                ..Default::default()
            };
            assert!(products.compact(&[true], 1).is_err());
            assert_eq!(products.base, vec![x]);
        }
    }

    #[test]
    fn direct_base_packing_checks_shape_and_full_operands() -> Result<()> {
        let mask = Mask::new(&[true, false, true], 3)?;
        assert!(Mask::new(&[true], 2).is_err());
        let fresh = || {
            let mut p = Products::default();
            assert_eq!(p.reserve_base(3, mask.as_ref()), 2);
            p
        };
        for bad in [[F64(2), F64(0)], [F64(0), F64(1 << 63)]] {
            let mut p = fresh();
            p.push_base([F64::ZERO; 2]);
            p.push_base([F64(u64::MAX); 2]);
            p.push_base(bad);
            assert!(p.finish_base().is_err());
        }
        for n in [0, 2, 4] {
            let mut p = fresh();
            for _ in 0..n {
                p.push_base([F64::ONE; 2]);
            }
            assert!(p.finish_base().is_err());
        }
        let mut p = fresh();
        p.push_base([F64::ZERO, F64::ONE]);
        p.push_base([F64(u64::MAX); 2]);
        p.push_base([F64::ONE, F64::ZERO]);
        assert_eq!(p.finish_base()?, 3);
        assert_eq!(p.pairs, [2, 1]);
        assert_eq!(p.base, [[F64(u64::MAX); 2]]);
        Ok(())
    }

    #[test]
    fn binary_product_tags_follow_xor_and_prior_products() -> Result<()> {
        let b = Builder::row(arith::Mode::Verify, Group::default(), 0, None);
        let a = b.bit(true);
        let v = b.bit(false);
        let p = (a + v) * v;
        let _ = (p + b.one()) * a;
        let _ = p * b.word(1);
        let _ = a.scale(F::new(7, 0, 0)) * p;
        let _ = p * b.port(0, false, F::ONE);
        let tape = b.take()?;
        let public = vec![vec![b.one().source()], vec![b.zero().source()]];
        let private = vec![vec![a.source()], vec![b.zero().source()]];
        let words = b.finish()?.size.words;
        assert_eq!(
            tape.binary_products(words, &public),
            [true, true, false, false, true]
        );
        assert_eq!(
            tape.binary_products(words, &private),
            [true, true, false, false, false]
        );
        Ok(())
    }

    #[test]
    fn binary_tiles_match_each_dense_round_and_lift() {
        // A partial set of signers and one gate beyond a 512-wide
        // selector tile. Gate zero makes the 65th coefficient nonzero.
        let w: Vec<_> = (0..513u64)
            .map(|i| F::new(i + 7, i * i, 2 * i + 1))
            .collect();
        let rows: Vec<_> = (0..31u64)
            .map(|i| Products {
                pairs: (0..513u64)
                    .map(|k| {
                        if k == 0 {
                            return if i == 0 { 3 } else { 0 };
                        }
                        let z = (593 * i + k).wrapping_mul(0x9e3779b97f4a7c15);
                        ((z ^ (z << 31)) >> 62) as u8
                    })
                    .collect(),
                ..Default::default()
            })
            .collect();
        let data = binary::Fold::prepare(&rows, 32, w.clone()).unwrap();
        let point = [
            F::new(17, 8, 6),
            F::new(3, 91, 19),
            F::new(62, 4, 100),
            F::new(8, 2, 1),
        ];
        let mut dense: Vec<Vec<[F; 2]>> = rows
            .iter()
            .map(|row| {
                row.pairs
                    .iter()
                    .map(|&bits| {
                        [
                            F::new((bits & 1) as u64, 0, 0),
                            F::new((bits >> 1) as u64, 0, 0),
                        ]
                    })
                    .collect()
            })
            .collect();
        dense.push(vec![[F::ZERO; 2]; w.len()]);
        let quadratic = |a: &[[F; 2]], b: &[[F; 2]]| -> F {
            w.iter()
                .enumerate()
                .map(|(k, &weight)| weight * (a[k][0] + b[k][0]) * (a[k][1] + b[k][1]))
                .sum()
        };
        for d in (0..4).rev() {
            let half = dense.len() / 2;
            let (lo, hi) = dense.split_at_mut(half);
            for (i, (a, b)) in lo.iter_mut().zip(hi).enumerate() {
                assert_eq!(
                    data.quadratic(i, &point[d + 1..]),
                    quadratic(a, b),
                    "round {d}, pair {i}"
                );
                for (x, y) in a.iter_mut().zip(b) {
                    for j in 0..2 {
                        x[j] = x[j] + point[d] * (x[j] + y[j]);
                    }
                }
            }
            dense.truncate(half);
        }
        let (mut a, mut b) = (Products::default(), Products::default());
        let q = data.lift_pair(0, &binary::Fold::lift(&point), &mut a, &mut b);
        assert_eq!(a.ext, dense[0]);
        assert_eq!(b.ext, dense[1]);
        assert_eq!(q, quadratic(&dense[0], &dense[1]));
    }

    #[test]
    fn grouped_weights_keep_mixed_width_zeros_and_boundaries() -> Result<()> {
        let b = Builder::new(arith::Mode::Verify);
        let x = b.element(F::ZERO);
        let y = b.word(0);
        let u = b.bit(false);
        let _ = x * y;
        let _ = b.products(&[(x, y), (y, y), (x, x), (u, u), (y, x)]);
        let _ = b.products(&[(x, x), (x, y)]);
        let _ = x * x;
        let tape = b.take()?;
        assert_eq!(tape.extension_dots(), [1..4, 4..6]);
        assert_eq!(
            tape.binary_products(b.finish()?.size.words, &[]),
            [false, true]
        );
        Ok(())
    }

    #[test]
    fn signer_reduction_matches_independent_dense_evaluation() -> Result<()> {
        let iv = Digest([32; 32]);
        let seed = Digest([71; 32]);
        for count in [
            1usize, 2, 3, 4, 5, 7, 8, 9, 23, 32, 63, 65, 127, 128, 129, 255, 256, 257, 511, 512,
            513, 1023, 1024,
        ] {
            let rows: Vec<Vec<Triple>> = (0..count)
                .map(|i| {
                    (0..11)
                        .map(|j| {
                            let n = (100 * i + j) as u64;
                            if j >= 9 {
                                let x = F::new(((i >> (j - 9)) & 1) as u64, 0, 0);
                                return Triple { x, y: x, z: x };
                            }
                            if matches!(j, 5 | 7 | 8) {
                                let code = n.wrapping_mul(0x9e3779b97f4a7c15);
                                let x = F::from(F64(code >> 63));
                                let y = F::from(F64((code >> 37) & 1));
                                return Triple { x, y, z: x * y };
                            }
                            if j >= 5 {
                                let x = F::from(F64(0x3fa + n));
                                let y = F::from(F64(n.rotate_left(51) ^ 0x2345));
                                return Triple { x, y, z: x * y };
                            }
                            let x = F::new(0x3fa + n, n * n + 9, 123);
                            let y = F::new(n ^ 0x2345, 0x16, 21 + n);
                            Triple { x, y, z: x * y }
                        })
                        .collect()
                })
                .collect();
            let log = count.next_power_of_two().ilog2() as usize;
            let mut ps = ProverState::new(iv.words(), seed.words());
            let u = ps.sample_vec(log);
            let raw = eq_table_serial(&ps.sample_vec(4));
            let mut rho = raw.clone();
            // Model a single dot covering three extension terms, one
            // packed Boolean and one ordinary base product.
            rho[1..4].fill(raw[1]);
            rho[5..7].fill(raw[1]);
            let mut products: Vec<_> = rows
                .iter()
                .map(|row| Products {
                    routing: None,
                    emission: None,
                    translated: Vec::new(),
                    pairs: Vec::new(),
                    base: row[5..9]
                        .iter()
                        .map(|v| [F64(v.x.c0), F64(v.y.c0)])
                        .collect(),
                    bits: row[9..].iter().map(|v| v.x.c0 as u8).collect(),
                    ext: row[..5].iter().map(|v| [v.x, v.y]).collect(),
                })
                .collect();
            let mut ordinary = ProverState::new(iv.words(), seed.words());
            assert_eq!(ordinary.sample_vec(log), u);
            assert_eq!(eq_table_serial(&ordinary.sample_vec(4)), raw);
            let reference = prove_rows(
                &mut ordinary,
                products.clone(),
                &u,
                &rho[..11],
                &[],
                &[],
                None,
            );
            let flags: &[bool] = if log >= 4 {
                for product in &mut products {
                    product.compact(&[true, false, true, true], 3)?;
                }
                &[true, false, true, true]
            } else {
                &[]
            };
            let point = prove_rows(&mut ps, products, &u, &rho[..11], flags, &[1..4], None);
            let body = ps.into_proof();
            assert_eq!(reference, point);
            assert_eq!(ordinary.into_proof(), body);
            let mut t = Transcript::new(&body, iv, seed, true);
            assert_eq!(u, samples(&mut t, log));
            assert_eq!(raw, eq_table_serial(&samples(&mut t, 4)));
            let (r, value) = read_rows(&mut t, &u)?;
            assert_eq!(point, r);
            let mut sum = F::ZERO;
            for j in 0..11 {
                let mut v: Triple = Triple::default();
                for (i, row) in rows.iter().enumerate() {
                    let e: F = point.iter().enumerate().fold(F::ONE, |a, (k, &x)| {
                        a * if i >> k & 1 != 0 { x } else { F::ONE + x }
                    });
                    v.x += e * row[j].x;
                    v.y += e * row[j].y;
                    v.z += e * row[j].z;
                }

                sum += rho[j] * (v.x * v.y + v.z);
            }
            assert_eq!(value, sum);
        }
        Ok(())
    }

    #[test]
    fn aligned_columns_include_all_active_rows() {
        for n in [1usize, 3, 7, 32, 65] {
            for w in [1usize, 65, 257, 1023] {
                let g = Group {
                    rows: n,
                    words: w,
                    ..Default::default()
                };
                let point = vec![F::new(42, 51, 172); n.next_power_of_two().ilog2() as usize];
                let eq = eq_table_serial(&point);
                let q: Vec<_> = (0..g.width() * eq.len())
                    .map(|i| F64((7841 * i + 15) as u64))
                    .collect();
                let mut cols = vec![F::ZERO; g.width()];
                columns(&q, &mut cols, &eq);
                for (j, &v) in cols.iter().enumerate() {
                    let want: F = eq
                        .iter()
                        .enumerate()
                        .map(|(i, &e)| e.mul_base(q[i * g.width() + j]))
                        .sum();
                    assert_eq!(v, want);
                }
            }
        }
    }
}
