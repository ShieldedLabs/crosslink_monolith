//! Each row holds 18 little-endian 64-bit words. Once the message digest
//! and both WOTS messages are fixed, all cross-call wiring is linear.
//! Signature nodes are existential inputs. Every other input word is a
//! constant or a copy of an earlier output. The hash key P, the salt R and
//! the top root are public: each enters some block four bytes off a word
//! boundary or enters two blocks, which a copy of an output cannot express.
use super::*;
use crate::signature_trace::{self as trace, HEIGHTS, SHAPE, TREE_HEIGHT, TREES};
use primitives::field::{F64, F192Unreduced, mul4};

pub const CALLS: usize = trace::CALLS;
pub const IO: usize = 18;
pub type Row = [F; IO];

pub use super::v5::paths::Path;

// The prover, the verifier and the dense test oracle traverse the
// same schedule. Only the prover groups columns before folding.
trait Wiring {
    #[inline]
    fn zero_suffix(&mut self, i: usize, first: usize) {
        for j in first..12 {
            self.fix(i, j, 0);
        }
    }

    #[inline]
    fn fix_key(&mut self, i: usize, key: [u64; 4]) {
        for (j, v) in key.into_iter().enumerate() {
            self.fix(i, j, v);
        }
    }
    fn fix(&mut self, i: usize, j: usize, value: u64);
    fn copy(&mut self, i: usize, j: usize, source: usize, n: usize);
}

#[cfg(test)]
struct Dense<'a> {
    rows: &'a mut [Row],
    random: &'a [F],
    columns: &'a Row,
    constant: F,
}

#[cfg(test)]
impl Wiring for Dense<'_> {
    fn fix(&mut self, i: usize, j: usize, value: u64) {
        let w = self.random[i] * self.columns[j];
        self.rows[i][j] += w;
        if value != 0 {
            self.constant += w.mul_base(F64(value));
        }
    }
    fn copy(&mut self, i: usize, j: usize, source: usize, n: usize) {
        for k in 0..n {
            let w = self.random[i] * self.columns[j + k];
            self.rows[i][j + k] += w;
            self.rows[source][14 + k] += w;
        }
    }
}

// The wiring batching theorem assumes distinct destinations. Check that
// property on the actual schedule, per signature. Reads of a source may
// repeat. Only assignments to a destination set bits.
struct Destinations {
    seen: [u32; CALLS],
    overlap: u32,
}

impl Destinations {
    fn new() -> Self {
        Self {
            seen: [0; CALLS],
            overlap: 0,
        }
    }

    #[inline]
    fn mark(&mut self, row: usize, col: usize) {
        self.mark_span(row, col, 1);
    }

    // WireGuard.markSpan_fold covers the old overlap bits as well as
    // collisions within the current row, including a zero-length suffix.
    #[inline]
    fn mark_span(&mut self, row: usize, first: usize, count: usize) {
        debug_assert!(count <= 8 && first + count <= IO);
        let mask = ((1u32 << count) - 1) << first;
        self.overlap |= self.seen[row] & mask;
        self.seen[row] |= mask;
    }
}

// The first five groups have weights random[i] or zero. Move the
// column factors into the values, even when the row has no constraint
// on that group. Later folds mix different rows' weights and values.
// Output words can receive copy weights from arbitrary other rows,
// so keep their four columns as separate groups.
pub const GROUPS: usize = 9;
pub type GroupedRow = [[F; GROUPS]; 2]; // weights, values

struct Grouped<'a> {
    outputs: [[F; 4]; CALLS],
    random: &'a [F],
    columns: &'a Row,
    destinations: Destinations,
}

impl Wiring for Grouped<'_> {
    fn fix_key(&mut self, i: usize, _: [u64; 4]) {
        self.destinations.mark_span(i, 0, 4);
    }

    fn zero_suffix(&mut self, i: usize, first: usize) {
        self.destinations.mark_span(i, first, 12 - first);
    }

    fn fix(&mut self, i: usize, j: usize, _: u64) {
        self.destinations.mark(i, j);
        if j >= 14 {
            self.outputs[i][j - 14] += self.random[i] * self.columns[j];
        }
    }

    fn copy(&mut self, i: usize, j: usize, source: usize, n: usize) {
        assert!(j + n <= 14);
        self.destinations.mark_span(i, j, n);
        for k in 0..n {
            self.outputs[source][k] += self.random[i] * self.columns[j + k];
        }
    }
}

// For a constraint on column j of row i, factor out columns[j] until
// the very end. A fixed word contributes random[i] * value to fixed[j]
// and random[i] * eq[i] to own[j]. A copy contributes that same
// diagonal and random[i] * eq[source] to the source output column.
struct Evaluation<'a> {
    key_weight: F,
    key_diagonal: F,
    repeated_key: [u64; 4],
    random: &'a [F; CALLS],
    eq: &'a [F; CALLS],
    diagonal: &'a [F; CALLS],
    fixed: [F192Unreduced; IO],
    own: Row,
    copies: [[F192Unreduced; IO]; 4],
    destinations: Destinations,
}

impl Wiring for Evaluation<'_> {
    #[inline]
    fn zero_suffix(&mut self, i: usize, first: usize) {
        self.destinations.mark_span(i, first, 12 - first);
        let mut j = first;
        while j < 12 {
            self.own[j] += self.diagonal[i];
            j += 1;
        }
    }

    #[inline]
    fn fix_key(&mut self, i: usize, key: [u64; 4]) {
        // The vote identity on the first call and the plain BLAKE3 key on the
        // last may differ. A copied key never enters this method. See
        // GroupedWiring.shared_key.
        if key != self.repeated_key {
            let mut j = 0;
            while j < 4 {
                self.fix(i, j, key[j]);
                j += 1;
            }
            return;
        }
        self.key_weight += self.random[i];
        self.key_diagonal += self.diagonal[i];
        self.destinations.mark_span(i, 0, 4);
    }

    #[inline]
    fn fix(&mut self, i: usize, j: usize, value: u64) {
        self.destinations.mark(i, j);
        self.own[j] += self.diagonal[i];
        if value != 0 {
            self.fixed[j] ^= self.random[i].mul_base_unreduced(F64(value));
        }
    }

    #[inline]
    fn copy(&mut self, i: usize, j: usize, source: usize, n: usize) {
        let cross = self.random[i].mul_unreduced(self.eq[source]);
        self.destinations.mark_span(i, j, n);
        let mut k = 0;
        while k < n {
            self.own[j + k] += self.diagonal[i];
            self.copies[k][j + k] ^= cross;
            k += 1;
        }
    }
}

struct Builder<W> {
    sink: W,
    key: [u64; 4],
    next: usize,
}

/// The label, P, the top root and the shape, as the words of one block.
/// The label is 12 bytes long, so P and the root straddle the words.
fn key_block(p: [u64; 4], root: [u64; 2]) -> [u64; 8] {
    let [a, b, c, d] = p;
    let [e, f] = root;
    let label = trace::KEY_LABEL;
    let head = [
        label[0], label[1], label[2], label[3], label[4], label[5], label[6], label[7],
    ];
    let tail = [label[8], label[9], label[10], label[11]];
    [
        u64::from_le_bytes(head),
        u32::from_le_bytes(tail) as u64 | (a << 32),
        (a >> 32) | (b << 32),
        (b >> 32) | (c << 32),
        (c >> 32) | (d << 32),
        (d >> 32) | (e << 32),
        (e >> 32) | (f << 32),
        (f >> 32) | ((SHAPE as u64) << 32),
    ]
}

fn iv() -> [u64; 4] {
    let iv = trace::IV;
    [
        iv[0] as u64 | ((iv[1] as u64) << 32),
        iv[2] as u64 | ((iv[3] as u64) << 32),
        iv[4] as u64 | ((iv[5] as u64) << 32),
        iv[6] as u64 | ((iv[7] as u64) << 32),
    ]
}

impl<W: Wiring> Builder<W> {
    /// The caller still binds the key.
    fn unkeyed(&mut self, counter: u64, len: usize, flags: u8) -> usize {
        let i = self.next;
        self.next += 1;
        self.sink.zero_suffix(i, 4 + len.div_ceil(8));
        self.sink.fix(i, 12, counter);
        self.sink.fix(i, 13, len as u64 | ((flags as u64) << 32));
        i
    }
    fn call(&mut self, counter: u64, len: usize) -> usize {
        let i = self.unkeyed(counter, len, trace::KEYED);
        self.sink.fix_key(i, self.key);
        i
    }
    fn fix_words(&mut self, i: usize, first: usize, words: &[u64]) {
        let mut j = 0;
        while j < words.len() {
            self.sink.fix(i, first + j, words[j]);
            j += 1;
        }
    }
    fn path(&mut self, mut prev: usize, index: u64, base: u64, height: u32) -> usize {
        // The root of a tree is 1 and the children of h are 2h and 2h + 1.
        let mut heap = (1 << height) | index;
        while heap > 1 {
            let side = (heap & 1) as usize;
            heap >>= 1;
            let i = self.call(base | heap, 32);
            self.sink.copy(i, 4 + 2 * side, prev, 2);
            prev = i;
        }
        prev
    }
    /// Fold groups of four, the last of which may be short, up to one node.
    /// The counter runs on from level to level.
    fn fold(&mut self, nodes: &mut [Option<usize>], mut counter: u64) -> usize {
        let mut n = nodes.len();
        while n > 1 {
            let groups = n.div_ceil(4);
            let mut j = 0;
            while j < groups {
                let left = n - 4 * j;
                let width = if left < 4 { left } else { 4 };
                let i = self.call(counter, 16 * width);
                let mut k = 0;
                while k < width {
                    let child = nodes[4 * j + k];
                    if let Some(prev) = child {
                        self.sink.copy(i, 4 + 2 * k, prev, 2);
                    }
                    k += 1;
                }
                nodes[j] = Some(i);
                counter += 1;
                j += 1;
            }
            n = groups;
        }
        nodes[0].unwrap()
    }
    fn chains(&mut self, digits: [u8; 64], base: u64) -> [Option<usize>; 64] {
        let mut heads = [None; 64];
        let mut c = 0;
        while c < digits.len() {
            let mut step = 4 - u64::from(digits[c]);
            while step < 4 {
                let i = self.call(base | ((c as u64) << 2) | step, 16);
                let child = heads[c];
                if let Some(prev) = child {
                    self.sink.copy(i, 4, prev, 2);
                }
                heads[c] = Some(i);
                step += 1;
            }
            c += 1;
        }
        heads
    }
    fn signature(&mut self, p: &Path) {
        // The vote's own message names the finalizer under the vote identity.
        let msg = self.call(0, 32);
        self.fix_words(msg, 4, &p.finalizer);
        self.key = p.p;

        let message_key = self.call(trace::MESSAGE_KEY, 60);
        self.fix_words(message_key, 4, &p.salt);
        self.fix_words(message_key, 8, &p.pk);
        self.sink.fix(message_key, 11, SHAPE as u64);
        let inner = self.unkeyed(0, 48, trace::KEYED);
        self.sink.copy(inner, 0, message_key, 4);
        self.fix_words(inner, 4, &words::<2>(&trace::FRAME));
        self.sink.copy(inner, 6, msg, 4);
        let digest = self.call(trace::SELECTOR, 64);
        self.sink.copy(digest, 4, inner, 4);
        self.fix_words(digest, 8, &p.salt);
        self.fix_words(digest, 14, &p.digest);

        let mut position = p.digest[3] & ((1 << 34) - 1);
        let mut roots = [None; TREES];
        let mut t = 0;
        while t < roots.len() {
            let index = (p.digest[t / 4] >> (16 * (t % 4))) & 0xfff;
            let at = (position << 16) | ((t as u64) << 12);
            let leaf = self.call(trace::FORS_LEAF | at | index, 16);
            roots[t] = Some(self.path(leaf, index, trace::FORS_NODE | at, TREE_HEIGHT));
            t += 1;
        }
        let mut node = self.fold(&mut roots, trace::FORS_FOLD | (position << 4));
        let mut level = 0;
        while level < HEIGHTS.len() {
            let height = HEIGHTS[level];
            let [a, b] = p.messages[level];
            self.sink.fix(node, 14, a);
            self.sink.fix(node, 15, b);
            let digits = crate::signature_trace::wots_digits(u128::from(a) | (u128::from(b) << 64));
            let l = level as u64;
            let mut heads = self.chains(digits, trace::CHAIN | (l << 49) | (position << 8));
            node = self.fold(&mut heads, trace::CHAIN_FOLD | (l << 49) | (position << 9));
            let tree = position >> height;
            let leaf = position & ((1 << height) - 1);
            node = self.path(
                node,
                leaf,
                trace::TREE_NODE | (l << 40) | (tree << height),
                height,
            );
            position = tree;
            level += 1;
        }
        self.fix_words(node, 14, &p.root);

        // The public key commits to P, the top root and the shape.
        let key = self.unkeyed(0, 64, trace::PLAIN);
        self.sink.fix_key(key, iv());
        self.fix_words(key, 4, &key_block(p.p, p.root));
        self.fix_words(key, 14, &p.pk);
        assert!(self.next == CALLS);
    }
}

#[cfg(test)]
pub fn build(dst: &mut [Row], random: &[F], columns: &Row, key: [u64; 4], p: &Path) -> F {
    let mut b = Builder {
        sink: Dense {
            rows: dst,
            random,
            columns,
            constant: F::ZERO,
        },
        key,
        next: 0,
    };
    b.signature(p);
    b.sink.constant
}

/// Overwrite all weights and values of one signature. Only the four
/// output weights need accumulation before the row can be written.
/// The mask checks are the hypotheses of GroupedWiring.folded_product.
// The per-signature scratch is ~40 KiB. With LTO, inlining this into
// Rayon's recursive splitter can allocate it at each level.
#[inline(never)]
pub fn group(
    dst: &mut [GroupedRow],
    random: &[F],
    columns: &Row,
    key: [u64; 4],
    p: &Path,
    data: &[[u64; 64]],
) {
    let mut builder = Builder {
        sink: Grouped {
            outputs: [[F::ZERO; 4]; CALLS],
            random,
            columns,
            destinations: Destinations::new(),
        },
        key,
        next: 0,
    };
    builder.signature(p);
    let mask = builder.sink.destinations;
    assert_eq!(mask.overlap, 0);
    for i in 0..CALLS {
        let seen = mask.seen[i];
        // The key, counter and flags are always bound. Each pair of
        // message words must be bound together or left free together.
        assert_eq!(seen & 0x300f, 0x300f);
        assert_eq!((seen ^ (seen >> 1)) & 0x550, 0);
        let [weights, values] = &mut dst[i];
        let word = |j: usize| columns[j].mul_base_unreduced(F64(data[i][j]));
        weights[0] = random[i];
        weights[5..].copy_from_slice(&builder.sink.outputs[i]);
        values[0] = (word(0) ^ word(1) ^ word(2) ^ word(3) ^ word(12) ^ word(13)).reduce();
        for k in 0..4 {
            let j = 4 + 2 * k;
            weights[1 + k] = if seen & (1 << j) != 0 {
                random[i]
            } else {
                F::ZERO
            };
            values[1 + k] = (word(j) ^ word(j + 1)).reduce();
            values[5 + k] = F::from(F64(data[i][14 + k]));
        }
    }
}

// A signature spans 406 consecutive rows, rarely aligned with a power
// of two. Factor the global equality table into its low/high coordinates,
// expanding only the one or two low-coordinate ranges this signature uses.
struct Weights {
    low: Vec<F>,
    high: Vec<F>,
}

impl Weights {
    fn new(point: &[F], table: impl Fn(&[F]) -> Vec<F>) -> Self {
        let (low, high) = point.split_at(CALLS.next_power_of_two().ilog2() as usize);
        Self {
            low: table(low),
            high: table(high),
        }
    }

    fn at(&self, start: usize) -> [F; CALLS] {
        let mut out = [F::ZERO; CALLS];
        let mut rest = &mut out[..];
        let mut index = start;
        while !rest.is_empty() {
            let hi = self.high[index / self.low.len()];
            let lo = &self.low[index % self.low.len()..];
            let n = lo.len().min(rest.len());
            let (dst, tail) = rest.split_at_mut(n);
            let (dst, dt) = dst.as_chunks_mut::<4>();
            let (src, st) = lo[..n].as_chunks::<4>();
            for (d, &v) in dst.iter_mut().zip(src) {
                *d = mul4([hi; 4], v);
            }
            for (d, &v) in dt.iter_mut().zip(st) {
                *d = hi * v;
            }
            index += n;
            rest = tail;
        }
        out
    }
}

// Keep three CALLS-sized arrays in the leaf worker frame only.
#[inline(never)]
fn evaluate_signature(
    i: usize,
    p: &Path,
    random: &Weights,
    eq: &Weights,
    columns: &Row,
    key: [u64; 4],
) -> Result<(F, Row)> {
    let r = random.at(i * CALLS);
    let e = eq.at(i * CALLS);
    let mut diagonal = [F::ZERO; CALLS];
    let (d, tail) = diagonal.as_chunks_mut::<4>();
    let (rr, rt) = r.as_chunks::<4>();
    let (ee, et) = e.as_chunks::<4>();
    for ((dst, &a), &b) in d.iter_mut().zip(rr).zip(ee) {
        *dst = mul4(a, b);
    }
    for ((dst, &a), &b) in tail.iter_mut().zip(rt).zip(et) {
        *dst = a * b;
    }
    let mut b = Builder {
        sink: Evaluation {
            key_weight: F::ZERO,
            key_diagonal: F::ZERO,
            repeated_key: p.p,
            random: &r,
            eq: &e,
            diagonal: &diagonal,
            fixed: [F192Unreduced::ZERO; IO],
            own: [F::ZERO; IO],
            copies: [[F192Unreduced::ZERO; IO]; 4],
            destinations: Destinations::new(),
        },
        key,
        next: 0,
    };
    b.signature(p);
    ensure!(
        b.sink.destinations.overlap == 0,
        "duplicate wiring destination"
    );
    for j in 0..4 {
        b.sink.own[j] += b.sink.key_diagonal;
        b.sink.fixed[j] ^= b
            .sink
            .key_weight
            .mul_base_unreduced(F64(b.sink.repeated_key[j]));
    }
    let dot = |a: &Row| a.iter().zip(columns).map(|(&x, &y)| x * y).sum::<F>();
    let mut w: Row = std::array::from_fn(|j| b.sink.own[j] * columns[j]);
    for (dst, copy) in w[14..].iter_mut().zip(&b.sink.copies) {
        *dst += dot(&copy.map(|v| v.reduce()));
    }
    Ok((dot(&b.sink.fixed.map(|v| v.reduce())), w))
}

#[cfg(test)]
pub fn evaluate(
    paths: &[Path],
    random: &[F],
    point: &[F],
    columns: &Row,
    key: [u64; 4],
) -> Result<(F, Row)> {
    evaluate_with(paths, random, point, columns, key, eq_table_serial)
}

pub(super) fn evaluate_with(
    paths: &[Path],
    random: &[F],
    point: &[F],
    columns: &Row,
    key: [u64; 4],
    table: impl Fn(&[F]) -> Vec<F>,
) -> Result<(F, Row)> {
    let random = Weights::new(random, &table);
    let eq = Weights::new(point, table);
    paths
        .par_iter()
        .enumerate()
        .map(|(i, p)| evaluate_signature(i, p, &random, &eq, columns, key))
        .try_reduce(
            || (F::ZERO, [F::ZERO; IO]),
            |(c, x), (d, y)| Ok((c + d, std::array::from_fn(|i| x[i] + y[i]))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    // The former verifier materialized every row of every signature.
    fn dense(paths: &[Path], random: &[F], point: &[F], columns: &Row, key: [u64; 4]) -> (F, Row) {
        let rand = eq_table_serial(random);
        let eq = eq_table_serial(point);
        paths
            .par_iter()
            .enumerate()
            .map(|(i, p)| {
                let mut local = vec![[F::ZERO; IO]; CALLS];
                let c = build(&mut local, &rand[i * CALLS..], columns, key, p);
                let mut w = [F::ZERO; IO];
                for (row, &e) in local.iter().zip(&eq[i * CALLS..]) {
                    for j in 0..IO {
                        w[j] += e * row[j];
                    }
                }
                (c, w)
            })
            .reduce(
                || (F::ZERO, [F::ZERO; IO]),
                |(c, x), (d, y)| (c + d, std::array::from_fn(|i| x[i] + y[i])),
            )
    }

    #[test]
    fn spans_preserve_duplicate_detection() {
        for first in 0..=IO {
            for count in 0..=8.min(IO - first) {
                let mut dst = Destinations::new();
                dst.seen[1] = 0x15a96;
                dst.overlap = 1 << 17;
                let (mut seen, mut overlap) = (dst.seen[1], dst.overlap);
                for _ in 0..2 {
                    for j in first..first + count {
                        overlap |= seen & (1 << j);
                        seen |= 1 << j;
                    }
                    dst.mark_span(1, first, count);
                    assert_eq!((dst.seen[0], dst.seen[1], dst.overlap), (0, seen, overlap));
                }
            }
        }
    }

    #[test]
    fn marks_do_not_cancel() {
        let mut dst = Destinations::new();
        for row in 0..CALLS {
            for col in 0..IO {
                dst.mark(row, col);
            }
        }
        assert_eq!(dst.overlap, 0);
        dst.mark(CALLS - 1, IO - 1);
        dst.mark(CALLS - 1, IO - 1);
        assert_eq!(dst.overlap, 1 << (IO - 1));
    }

    // The traces come from random signatures, so they name every position a
    // selector can hold. Compared with the reference verifier elsewhere.
    #[test]
    fn a_trace_fits_the_wiring_and_only_its_nodes_are_free() {
        use crate::signature_trace::{parts, tests::Random};
        let mut random = Random::new("wiring");
        for _ in 0..48 {
            let key: [u8; 24] = random.bytes();
            let (identity, finalizer) = (random.bytes(), random.bytes::<32>());
            let signature = random.signature();
            let pk = std::array::from_fn(|i| {
                u32::from_le_bytes(key[4 * i..][..4].try_into().unwrap())
            });
            let (mut calls, _) =
                trace::calls(&pk, identity, &finalizer, &signature).unwrap();
            // A random signature leads to another key. Claim it does not.
            calls[CALLS - 1][28..34].copy_from_slice(&pk);
            let mut hint = Vec::new();
            v5::push_hint(&mut hint, &signature, &calls).unwrap();
            let row = [&key[..], &[1; 8], &finalizer].concat();
            let mut bitmap = [0; 32];
            bitmap[0] = 1;
            let path = v5::paths::read_vec(1, &bitmap, &row, &hint).ok().unwrap()[0];

            let data: Vec<[u64; IO]> = calls
                .iter()
                .map(|c| {
                    std::array::from_fn(|j| u64::from(c[2 * j]) | (u64::from(c[2 * j + 1]) << 32))
                })
                .collect();
            let mut field = || F::new(random.word(), random.word(), random.word());
            let weights: Vec<F> = (0..CALLS).map(|_| field()).collect();
            let columns: Row = std::array::from_fn(|_| field());
            let check = |identity: [u64; 4], path: &Path| {
                let mut dst = vec![[F::ZERO; IO]; CALLS];
                let mut sum = build(&mut dst, &weights, &columns, identity, path);
                for (row, values) in dst.iter().zip(&data) {
                    for (&w, &v) in row.iter().zip(values) {
                        sum += w.mul_base(F64(v));
                    }
                }
                (sum, dst)
            };
            let identity: [u64; 4] = words(&identity);
            let (sum, dst) = check(identity, &path);
            assert_eq!(sum, F::ZERO);

            // Each node of the signature enters one block, unbound, and the
            // wiring binds every other input word.
            let mut free = Vec::new();
            for (i, (row, values)) in dst.iter().zip(&data).enumerate() {
                let bound = |j: usize| row[j] != F::ZERO;
                for j in [0, 1, 2, 3, 12, 13] {
                    assert!(bound(j), "row {i} word {j}");
                }
                for j in [4, 6, 8, 10] {
                    assert_eq!(bound(j), bound(j + 1), "row {i} word {j}");
                    if !bound(j) {
                        free.push([values[j], values[j + 1]]);
                    }
                }
                // Four words leave the first four hashes, three make the key
                // and every other hash gives a node of two.
                let used = match i {
                    0..=3 => 4,
                    _ if i == CALLS - 1 => 3,
                    _ => 2,
                };
                for j in 0..4 {
                    assert_eq!(bound(14 + j), j < used, "row {i} output {j}");
                }
            }
            let nodes = parts(&signature).unwrap().2;
            let mut nodes: Vec<[u64; 2]> = nodes.chunks(16).map(words).collect();
            free.sort();
            nodes.sort();
            assert_eq!(free, nodes);

            // The equations fail for a change to any public word.
            for k in 0..29 {
                let (mut key, mut p) = (identity, path);
                let word = match k {
                    0..=2 => &mut p.pk[k],
                    3..=6 => &mut p.finalizer[k - 3],
                    7..=10 => &mut p.p[k - 7],
                    11..=14 => &mut p.salt[k - 11],
                    15..=18 => &mut p.digest[k - 15],
                    19..=22 => &mut p.messages.as_flattened_mut()[k - 19],
                    23..=24 => &mut p.root[k - 23],
                    _ => &mut key[k - 25],
                };
                *word ^= 1 << random.below(64);
                assert_ne!(check(key, &p).0, F::ZERO, "public word {k}");
            }
        }
    }

    #[test]
    fn wiring_matches_dense_columns() {
        let mut seed = 0x750b6ada71d0c080_u64;
        let mut word = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let key = std::array::from_fn(|_| word());
        let mut paths: Vec<_> = (0..16)
            .map(|_| Path {
                pk: std::array::from_fn(|_| word()),
                finalizer: std::array::from_fn(|_| word()),
                p: std::array::from_fn(|_| word()),
                salt: std::array::from_fn(|_| word()),
                digest: std::array::from_fn(|_| word()),
                messages: std::array::from_fn(|_| [word(), word()]),
                root: [word(), word()],
            })
            .collect();
        // P may equal the vote identity or the plain BLAKE3 key. Cover this as
        // well as distinct keys, zero words, extreme path indices and WOTS ranks.
        paths[1].p = key;
        paths[2].p.fill(0);
        paths[3].p = iv();
        paths[0].digest.fill(0);
        paths[0].messages.fill([0; 2]);
        paths[1].digest.fill(u64::MAX);
        paths[1].messages.fill([u64::MAX; 2]);
        let mut field = || F::new(word(), word(), word());
        let columns = std::array::from_fn(|_| field());
        for n in [1, 2, 3, 7, 16] {
            let batch = &paths[..n];
            let log = (n * CALLS).next_power_of_two().ilog2() as usize;
            let r: Vec<_> = (0..log).map(|_| field()).collect();
            let t: Vec<_> = (0..log).map(|_| field()).collect();
            let check = |r: &[F], t: &[F]| {
                assert_eq!(
                    evaluate(batch, r, t, &columns, key).unwrap(),
                    dense(batch, r, t, &columns, key)
                )
            };
            check(&r, &t);
            // Boolean points isolate individual rows, including the
            // boundary between signatures and between low-coordinate tiles.
            let row = |x: usize| {
                (0..log)
                    .map(|i| if (x >> i) & 1 == 1 { F::ONE } else { F::ZERO })
                    .collect::<Vec<_>>()
            };
            if n == 3 {
                for i in [
                    0,
                    1,
                    2,
                    3,
                    CALLS - 1,
                    CALLS,
                    511,
                    512,
                    n * CALLS - 1,
                    n * CALLS,
                ] {
                    check(&row(i), &t);
                    check(&r, &row(i));
                }
                check(&row(2), &row(1));
                check(&row(2), &row(0));
            }
        }
    }
}
