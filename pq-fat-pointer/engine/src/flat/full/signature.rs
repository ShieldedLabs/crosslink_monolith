//! In-circuit evaluation of the signature wiring polynomial at the
//! child verifier's challenges. The public schedule visits 561 rows per
//! signature. Only conditional copies and counter values depend on hints.
use super::*;
use equations::Links;
use roster::Path;

struct Eq<'a> {
    lo: Vec<W<'a>>,
    hi: Vec<W<'a>>,
}
impl<'a> Eq<'a> {
    fn new(b: &'a Builder, point: &[W<'a>]) -> Self {
        let (lo, hi) = point.split_at(10);
        Self {
            lo: b.eq_table(lo).into_iter().map(W::pin).collect(),
            hi: b.eq_table(hi).into_iter().map(W::pin).collect(),
        }
    }
    fn at(&self, start: usize) -> Vec<W<'a>> {
        (start..start + CALLS)
            .map(|i| self.lo[i % 1024] * self.hi[i / 1024])
            .collect()
    }
}

struct Weights<'a> {
    random: Eq<'a>,
    point: Eq<'a>,
    high: Vec<W<'a>>,
    low: [W<'a>; 7],
}

impl<'a> Weights<'a> {
    fn new(b: &'a Builder, links: &Links<'a>) -> Self {
        Self {
            random: Eq::new(b, &links.random),
            point: Eq::new(b, &links.point),
            high: b
                .eq_table(&links.point[7..])
                .into_iter()
                .map(W::pin)
                .collect(),
            low: *links.point.first_chunk().unwrap(),
        }
    }
}

/// The destinations' diagonal terms, fixed values and copied-source
/// terms are accumulated separately. A span [i,j) is represented by two
/// endpoints since addition and subtraction coincide in this field.
struct Sums<'a> {
    fixed: [W<'a>; 18],
    own: [W<'a>; 19],
    pairs: [W<'a>; 4],
    quads: [W<'a>; 2],
}
impl<'a> Sums<'a> {
    fn new(b: &'a Builder) -> Self {
        Self {
            fixed: [b.zero(); 18],
            own: [b.zero(); 19],
            pairs: [b.zero(); 4],
            quads: [b.zero(); 2],
        }
    }
    fn span(&mut self, offset: usize, n: usize, w: W<'a>) {
        self.own[offset] = self.own[offset] + w;
        self.own[offset + n] = self.own[offset + n] + w;
    }
    fn pair(&mut self, slot: usize, own: W<'a>, source: W<'a>) {
        self.span(4 + 2 * slot, 2, own);
        self.pairs[slot] = self.pairs[slot] + source;
    }
    fn terminal(self, b: &'a Builder, l: &Links<'a>) -> W<'a> {
        let mut diagonal = b.zero();
        let mut result = b.dot(&self.fixed, &l.columns) * l.multiplier;
        for j in 0..18 {
            diagonal = diagonal + self.own[j];
            result = result + diagonal * (l.columns[j] * l.last[j]);
        }
        for (j, &w) in self.pairs.iter().enumerate() {
            result = result + w * b.dot(&l.columns[4 + 2 * j..6 + 2 * j], &l.last[14..16]);
        }
        for (j, &w) in self.quads.iter().enumerate() {
            result = result + w * b.dot(&l.columns[4 * j..4 * j + 4], &l.last[14..18]);
        }
        result
    }
}

struct Schedule<'a, 's> {
    b: &'a Builder,
    start: usize,
    next: usize,
    r: Vec<W<'a>>,
    e: Vec<W<'a>>,
    d: Vec<W<'a>>,
    weights: &'s Weights<'a>,
    sums: &'s mut Sums<'a>,
}

fn shift(x: W<'_>, bits: u32) -> W<'_> {
    x.scale(F::new(1u64 << bits, 0, 0))
}

impl<'a> Schedule<'a, '_> {
    fn call(&mut self, counter: W<'a>, len: usize) -> usize {
        let i = self.next;
        self.next += 1;
        let first = 4 + len / 8;
        self.sums.span(first, 14 - first, self.d[i]);
        let tag = F::new(len as u64 | (27 << 32), 0, 0);
        self.sums.fixed[12] = self.sums.fixed[12] + self.r[i] * counter;
        self.sums.fixed[13] = self.sums.fixed[13] + self.r[i].scale(tag);
        i
    }
    fn fix(&mut self, i: usize, j: usize, values: &[W<'a>]) {
        self.sums.span(j, values.len(), self.d[i]);
        for (k, &x) in values.iter().enumerate() {
            self.sums.fixed[j + k] = self.sums.fixed[j + k] + self.r[i] * x;
        }
    }
    fn copy4(&mut self, i: usize, j: usize, source: usize) {
        self.sums.span(4 * j, 4, self.d[i]);
        self.sums.quads[j] = self.sums.quads[j] + self.r[i] * self.e[source];
    }
    fn path(&mut self, mut prev: usize, index: &[W<'a>], base: W<'a>, power: u32) -> usize {
        for (j, &side) in index.iter().enumerate() {
            let counter =
                base + self.b.num(((j + 1) as u64) << power) + self.b.pack(&index[j + 1..]);
            let i = self.call(counter, 32);
            let cross = self.r[i] * self.e[prev];
            let a = side * self.d[i];
            let c = side * cross;
            self.sums.pair(0, self.d[i] + a, cross + c);
            self.sums.pair(1, a, c);
            prev = i;
        }
        prev
    }
    fn quad(&mut self, mut nodes: [usize; 16], base: W<'a>, shift: u32, first: usize) -> usize {
        let mut n = 16;
        for level in first..first + 2 {
            for j in 0..n / 4 {
                let i = self.call(base + self.b.num(((level as u64) << shift) | j as u64), 64);
                for k in 0..4 {
                    self.sums
                        .pair(k, self.d[i], self.r[i] * self.e[nodes[4 * j + k]]);
                }
                nodes[j] = i;
            }
            n /= 4;
        }
        nodes[0]
    }

    /// The last row of chain c is start-1 plus the inclusive prefix sum
    /// of the step counts. Only seven low index bits and one carry can
    /// change across 89 rows. A zero-length chain has no copied head.
    fn heads(&mut self, start: usize, ds: &wots::Schedule<'a>) {
        let b = self.b;
        let before = self.start + start - 1;
        let mut bits: [W<'a>; 8] = std::array::from_fn(|i| b.num(((before % 128) >> i & 1) as u64));
        let h0 = self.weights.high[before / 128];
        let h1 = self
            .weights
            .high
            .get(before / 128 + 1)
            .copied()
            .unwrap_or_else(|| b.zero());
        for (c, &[a, u, v, w]) in ds.y.iter().enumerate() {
            let digit = [a + u + v + w, u + w, w];
            let mut carry = b.zero();
            for (i, x) in bits.iter_mut().enumerate() {
                let y = digit.get(i).copied().unwrap_or_else(|| b.zero());
                let old = *x;
                *x = old + y + carry;
                carry = carry + (old + carry) * (y + carry);
            }
            carry.is_zero();
            let high = bits[7].choose(h0, h1);
            let source = high * b.eq_eval(&self.weights.low, &bits[..7]);
            let dest = start + wots::STEPS + c / 4;
            self.sums
                .pair(c % 4, self.d[dest] * a, self.r[dest] * (source * a));
        }
    }

    fn wots(&mut self, msg: [W<'a>; 2], chain: W<'a>, tree: W<'a>) -> usize {
        let schedule = wots::schedule(self.b, msg);
        let start = self.next;
        for j in 0..wots::STEPS {
            let i = self.call(chain + schedule.counters[j], 16);
            if j != 0 {
                // The first step consumes a signature node. Every other
                // step copies the preceding output of the same chain.
                let keep = self.b.one() + schedule.last[j - 1];
                self.sums
                    .pair(0, keep * self.d[i], keep * (self.r[i] * self.e[i - 1]));
            }
        }
        self.heads(start, &schedule);
        let roots = std::array::from_fn(|i| self.call(tree + self.b.num(i as u64), 64));
        self.quad(roots, tree, 4, 1)
    }

    fn signature(&mut self, key: [u64; 4], p: &Path<'a>) {
        let b = self.b;
        let msg = self.call(b.zero(), 48);
        self.fix(msg, 0, &key.map(|x| b.num(x)));
        self.fix(msg, 4, &p.pk);
        let salt = self.call(b.num(1 << 54), 32);
        let inner = self.call(b.zero(), 32);
        self.copy4(inner, 0, salt);
        self.copy4(inner, 1, msg);
        let digest = self.call(b.num(2 << 54), 32);
        self.copy4(digest, 1, inner);
        self.fix(digest, 14, &p.digest);
        let bits = p.digest.map(|x| x.bits::<64>());
        let window = bits.as_flattened();
        let ht = b.pack(&window[176..206]);
        let roots = std::array::from_fn(|t| {
            let index = &window[t * 11..(t + 1) * 11];
            let ctr = b.num((5 << 54) | ((t as u64) << 11)) + shift(ht, 15) + b.pack(index);
            let at = self.call(ctr, 16);
            let base = b.num((6 << 54) | ((t as u64) << 15)) + shift(ht, 19);
            self.path(at, index, base, 11)
        });
        let mut node = self.quad(roots, b.num(7 << 54) + shift(ht, 4), 2, 0);
        let mut remaining = &window[176..206];
        for (l, height) in [8, 8, 14].into_iter().enumerate() {
            let message = p.messages[l];
            self.fix(node, 14, &message);
            let (path, rest) = remaining.split_at(height);
            remaining = rest;
            let rem = b.pack(rest);
            let leaf = b.pack(path);
            let l = l as u64;
            let chain = b.num((9 << 54) | (l << 44)) + shift(rem, 22) + shift(leaf, 8);
            let tree = b.num((10 << 54) | (l << 42)) + shift(rem, 20) + shift(leaf, 6);
            node = self.wots(message, chain, tree);
            let base = b.num((11 << 54) | (l << 40)) + shift(rem, 18);
            node = self.path(node, path, base, 14);
        }
        self.fix(node, 14, &p.pk[4..]);
        assert_eq!(self.next, CALLS);
        // All calls except the vote-keyed first and the copied inner call
        // use the same first four words of the public key.
        let key_weight = b.sum(self.r.iter().copied()) + self.r[0] + self.r[2];
        let diagonal = b.sum(self.d.iter().copied()) + self.d[0] + self.d[2];
        self.sums.span(0, 4, diagonal);
        for j in 0..4 {
            self.sums.fixed[j] = self.sums.fixed[j] + key_weight * p.pk[j];
        }
    }
}

pub(super) fn check<'a>(
    b: &'a Builder,
    session: &mut Session<'_, '_>,
    l: &Links<'a>,
    key: [u64; 4],
    paths: &[Path<'a>],
) -> Result<()> {
    let weights = Weights::new(b, l);
    let mut terminal = l.offset;
    // Keep the linear tape local to one small group of signatures.
    const GROUP: usize = 8;
    for (g, chunk) in paths.chunks(GROUP).enumerate() {
        let mut sums = Sums::new(b);
        for (j, p) in chunk.iter().enumerate() {
            let start = (g * GROUP + j) * CALLS;
            let r = weights.random.at(start);
            let e = weights.point.at(start);
            let d = r.iter().zip(&e).map(|(&x, &y)| x * y).collect();
            Schedule {
                b,
                start,
                next: 0,
                r,
                e,
                d,
                weights: &weights,
                sums: &mut sums,
            }
            .signature(key, p);
        }
        terminal = (terminal + sums.terminal(b, l)).pin();
        session.flush(b)?;
    }
    terminal.is_zero();
    session.flush(b)
}
