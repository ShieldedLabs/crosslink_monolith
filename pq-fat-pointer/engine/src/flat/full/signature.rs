//! In-circuit evaluation of the signature wiring polynomial at the
//! child verifier's challenges. The public schedule visits 561 rows per
//! signature. Only conditional copies and counter values depend on hints.
use super::*;
use arith::{Group, Mode, Source, Tape};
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
    fn expose(&self, ports: &mut Vec<Source>, start: usize) {
        for i in start..start + CALLS {
            ports.push(self.lo[i % 1024].source());
            ports.push(self.hi[i / 1024].source());
        }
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
    counters: Vec<(W<'a>, W<'a>)>,
    diagonal: [Vec<(W<'a>, W<'a>)>; 4],
    copied: [Vec<(W<'a>, W<'a>)>; 4],
    path_copy: Vec<(W<'a>, W<'a>)>,
    path_side: Vec<(W<'a>, W<'a>)>,
    fixed: [W<'a>; 18],
    own: [W<'a>; 19],
    pairs: [W<'a>; 4],
    quads: [W<'a>; 2],
}
impl<'a> Sums<'a> {
    fn new(b: &'a Builder) -> Self {
        Self {
            counters: Vec::with_capacity(CALLS),
            diagonal: std::array::from_fn(|i| Vec::with_capacity(if i == 0 { 312 } else { 48 })),
            copied: std::array::from_fn(|i| Vec::with_capacity(if i == 0 { 332 } else { 68 })),
            path_copy: Vec::with_capacity(206),
            path_side: Vec::with_capacity(206),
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
    fn terminal(mut self, b: &'a Builder, l: &Links<'a>) -> W<'a> {
        self.fixed[12] = self.fixed[12] + b.products(&self.counters);
        let side = b.products(&self.path_side);
        let copy = b.products(&self.path_copy);
        self.pair(0, side, copy);
        self.pair(1, side, copy);
        for i in 0..4 {
            self.pair(
                i,
                b.products(&self.diagonal[i]),
                b.products(&self.copied[i]),
            );
        }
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
    next: usize,
    r: Vec<W<'a>>,
    e: Vec<W<'a>>,
    d: Vec<W<'a>>,
    heads: [([W<'a>; 8], [W<'a>; 2]); 3],
    low: [W<'a>; 7],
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
        self.sums.counters.push((self.r[i], counter));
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
            self.sums.pair(0, self.d[i], cross);
            self.sums.path_side.push((side, self.d[i]));
            self.sums.path_copy.push((side, cross));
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
                    self.sums.span(4 + 2 * k, 2, self.d[i]);
                    self.sums.copied[k].push((self.r[i], self.e[nodes[4 * j + k]]));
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
        let (mut bits, [h0, h1]) = self.heads[(start - 201) / 118];
        assert!(matches!(start, 201 | 319 | 437));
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
            let source = high * b.eq_eval(&self.low, &bits[..7]);
            let dest = start + wots::STEPS + c / 4;
            self.sums.diagonal[c % 4].push((self.d[dest], a));
            self.sums.copied[c % 4].push((self.r[dest], source * a));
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
                self.sums.diagonal[0].push((keep, self.d[i]));
                self.sums.copied[0].push((keep, self.r[i] * self.e[i - 1]));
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

// The counter starts before the first row of each WOTS layer. Both high
// table entries are ports even when the second one is out of range.
fn external<'a>(
    b: &'a Builder,
    l: &Links<'a>,
    weights: &Weights<'a>,
    path: &Path<'a>,
    index: usize,
) -> Vec<Source> {
    let start = index * CALLS;
    let mut ports = Vec::with_capacity(4 * CALLS + 96);
    ports.extend(path.pk.map(W::source));
    ports.extend(path.digest.map(W::source));
    ports.extend(path.messages.as_flattened().iter().copied().map(W::source));
    ports.extend(l.columns.map(W::source));
    ports.extend(l.last[..18].iter().copied().map(W::source));
    ports.push(l.multiplier.source());
    ports.extend(weights.low.map(W::source));
    for off in [200, 318, 436] {
        let before = start + off;
        ports.extend((0..8).map(|i| b.num(((before % 128) >> i & 1) as u64).source()));
        ports.push(weights.high[before / 128].source());
        ports.push(
            weights
                .high
                .get(before / 128 + 1)
                .copied()
                .unwrap_or_else(|| b.zero())
                .source(),
        );
    }
    weights.random.expose(&mut ports, start);
    weights.point.expose(&mut ports, start);
    ports
}

/// One shared row. The template has the same topology for every signer.
/// No imported constant is folded during construction.
fn row(
    mode: Mode,
    limit: Group,
    key: [u64; 4],
    sources: &[Source],
) -> Result<(Group, F, Vec<F64>, Tape)> {
    let b = Builder::row(mode, limit);
    let mut next = 0usize;
    let mut read = |wide: bool| {
        let source = sources[next];
        assert!(wide || !source.wide());
        next += 1;
        b.port(next - 1, wide, source.v)
    };
    let path = Path {
        pk: std::array::from_fn(|_| read(false)),
        digest: std::array::from_fn(|_| read(false)),
        messages: std::array::from_fn(|_| std::array::from_fn(|_| read(false))),
    };
    let l = Links {
        random: Vec::new(),
        columns: std::array::from_fn(|_| read(true)),
        point: Vec::new(),
        last: (0..18).map(|_| read(true)).collect(),
        multiplier: read(true),
        offset: b.zero(),
    };
    let low = std::array::from_fn(|_| read(true));
    let heads = std::array::from_fn(|_| {
        (
            std::array::from_fn(|_| read(false)),
            std::array::from_fn(|_| read(true)),
        )
    });
    let mut vector = || {
        (0..CALLS)
            .map(|_| read(true) * read(true))
            .collect::<Vec<_>>()
    };
    let r = vector();
    let e = vector();
    let d = r.iter().zip(&e).map(|(&x, &y)| x * y).collect();
    let mut sums = Sums::new(&b);
    Schedule {
        b: &b,
        next: 0,
        r,
        e,
        d,
        heads,
        low,
        sums: &mut sums,
    }
    .signature(key, &path);
    let result = sums.terminal(&b, &l);
    assert_eq!(next, sources.len());
    let value = result.value();
    result.equal(b.port(next, true, value));
    let tape = b.take()?;
    let data = b.finish()?;
    ensure!(data.size.calls == 0, "compression in signature template");
    let group = Group {
        rows: limit.rows,
        ports: next + 1,
        words: data.size.words,
        gates: data.size.gates,
        narrow: if mode == Mode::Row {
            tape.products.base.len()
        } else {
            tape.base_gates().filter(|&v| v).count()
        },
    };
    if limit.gates != 0 {
        ensure!(group == limit, "variable signature layout");
    }
    Ok((group, value, data.words, tape))
}

pub(super) fn check<'a>(
    b: &'a Builder,
    session: &mut Session<'_, '_>,
    l: &Links<'a>,
    key: [u64; 4],
    paths: &[Path<'a>],
) -> Result<()> {
    let weights = Weights::new(b, l);
    let mut inputs = paths
        .iter()
        .enumerate()
        .map(|(i, p)| external(b, l, &weights, p, i))
        .collect::<Vec<_>>();
    let shape = Group {
        rows: paths.len(),
        ..Default::default()
    };
    let (group, _, _, template) = row(Mode::Verify, shape, key, &inputs[0])?;
    let mut block = Vec::new();
    let mut table = arith::Cache::default();
    if b.mode() == Mode::Witness {
        let assignments = inputs
            .par_iter()
            .map(|src| row(Mode::Row, group, key, src))
            .collect::<Result<Vec<_>>>()?;
        for (_, value, words, tape) in assignments {
            table.values.push(value);
            block.push(words);
            table.rows.push(tape.products);
        }
    }
    let index = b.group(group, block, table);
    let (values, rows) = if let Session::Write(_, _, claims) = session {
        let cached = std::mem::take(&mut claims.tables[index]);
        (cached.values, cached.rows)
    } else if b.mode() == Mode::Witness {
        (b.terminals(index), Vec::new())
    } else {
        (vec![F::ZERO; paths.len()], Vec::new())
    };
    let mut terminal = l.offset;
    for (src, v) in inputs.iter_mut().zip(values) {
        let term = b.element(v);
        terminal = terminal + term;
        src.push(term.source());
    }
    terminal.is_zero();

    session.flush(b)?;
    rows::reduce(session, index, group, template, rows, inputs)
}
