//! In-circuit evaluation of the signature wiring polynomial at the
//! child verifier's challenges. The public schedule visits 406 rows per
//! signature. Only conditional copies and counter values depend on hints.
use super::*;
use crate::signature_trace::{self as trace, HEIGHTS, SHAPE, TREE_HEIGHT, TREES};
use arith::{Dot, Group, Mode, Source, Tape};
use equations::Links;
use roster::Path;

// The first chain row of the bottom layer, and the rows of one layer: 89
// chain steps, 21 folds and a path of 14.
const CHAINS: usize = 151;
const LAYER: usize = 124;

struct Weights<'a> {
    high: Vec<W<'a>>,
    low: [W<'a>; 7],
}

impl<'a> Weights<'a> {
    fn new(b: &'a Builder, links: &Links<'a>) -> Self {
        Self {
            high: b
                .eq_table(&links.point[7..])
                .into_iter()
                .map(W::pin)
                .collect(),
            low: *links.point.first_chunk().unwrap(),
        }
    }
}

// A Rayon worker reuses these eleven field-pair buffers across its
// signer rows. No wire identity or builder reference outlives a row.
type Scratch = [Vec<[F; 2]>; 11];
// The terminal publishes the counters, two path sums, then a diagonal
// and a copied-source sum for each column pair. Paths take 166 rows. Each
// layer has 88 conditional steps, 16 folds of chain heads and five others.
// The 11 FORS roots take four more folds, the last two of three nodes each.
const DOT_WIDTHS: [usize; 11] = [CALLS, 166, 166, 208, 222, 32, 46, 32, 46, 32, 44];

// The first column of each four-word copy: a key, a digest as the message
// and a digest after the 16-byte frame.
const QUADS: [usize; 3] = [0, 4, 6];

/// The destinations' diagonal terms, fixed values and copied-source
/// terms are accumulated separately. A span [i,j) is represented by two
/// endpoints since addition and subtraction coincide in this field.
struct Sums<'a> {
    counters: Dot<'a>,
    diagonal: [Dot<'a>; 4],
    copied: [Dot<'a>; 4],
    path_copy: Dot<'a>,
    path_side: Dot<'a>,
    fixed: [W<'a>; 18],
    own: [W<'a>; 19],
    pairs: [W<'a>; 4],
    quads: [W<'a>; QUADS.len()],
}
impl<'a> Sums<'a> {
    fn new(b: &'a Builder, scratch: &'a mut Scratch) -> Self {
        let mut buffers = scratch.iter_mut().enumerate();
        let dots = DOT_WIDTHS.map(|n| {
            let (i, buf) = buffers.next().unwrap();
            Dot::new(b, buf, n, i)
        });
        let [
            counters,
            path_side,
            path_copy,
            d0,
            c0,
            d1,
            c1,
            d2,
            c2,
            d3,
            c3,
        ] = dots;
        Self {
            counters,
            diagonal: [d0, d1, d2, d3],
            copied: [c0, c1, c2, c3],
            path_copy,
            path_side,
            fixed: [b.zero(); 18],
            own: [b.zero(); 19],
            pairs: [b.zero(); 4],
            quads: [b.zero(); QUADS.len()],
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
        self.fixed[12] = self.fixed[12] + self.counters.product(b);
        let side = self.path_side.product(b);
        let copy = self.path_copy.product(b);
        self.pair(0, side, copy);
        self.pair(1, side, copy);
        for i in 0..4 {
            self.pair(i, self.diagonal[i].product(b), self.copied[i].product(b));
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
        for (&j, &w) in QUADS.iter().zip(&self.quads) {
            result = result + w * b.dot(&l.columns[j..j + 4], &l.last[14..18]);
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
    prev: Vec<W<'a>>,
    heads: [([W<'a>; 8], [W<'a>; 2]); 2],
    low: [W<'a>; 7],
    sums: &'s mut Sums<'a>,
}

fn shift(x: W<'_>, bits: u32) -> W<'_> {
    x.scale(F::new(1u64 << bits, 0, 0))
}

/// The label, P, the top root and the shape. The label is 12 bytes long, so
/// each word of P and the root gives its halves to two words of the block.
fn key_block<'a>(b: &'a Builder, p: &Path<'a>) -> [W<'a>; 8] {
    let label = [&trace::KEY_LABEL[..], &[0; 4]].concat();
    let [first, second] = words::<2>(&label);
    let mut block = [b.zero(); 8];
    block[0] = b.num(first);
    block[1] = b.num(second);
    block[7] = b.num(u64::from(SHAPE) << 32);
    for (j, &word) in p.p.iter().chain(&p.root).enumerate() {
        let bits = word.bits::<64>();
        block[j + 1] = block[j + 1] + shift(b.pack(&bits[..32]), 32);
        block[j + 2] = block[j + 2] + b.pack(&bits[32..]);
    }
    block
}

impl<'a> Schedule<'a, '_> {
    fn call(&mut self, counter: W<'a>, len: usize) -> usize {
        self.call_with(counter, len, trace::KEYED)
    }
    fn call_with(&mut self, counter: W<'a>, len: usize, flags: u8) -> usize {
        let i = self.next;
        self.next += 1;
        let first = 4 + len.div_ceil(8);
        self.sums.span(first, 14 - first, self.d[i]);
        let tag = F::new(len as u64 | (u64::from(flags) << 32), 0, 0);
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
    fn copy4(&mut self, i: usize, quad: usize, source: usize) {
        self.sums.span(QUADS[quad], 4, self.d[i]);
        self.sums.quads[quad] = self.sums.quads[quad] + self.r[i] * self.e[source];
    }
    fn path(&mut self, mut prev: usize, index: &[W<'a>], base: W<'a>) -> usize {
        for (j, &side) in index.iter().enumerate() {
            // The root of a tree is 1 and the children of h are 2h and 2h + 1.
            let rest = &index[j + 1..];
            let counter = base + self.b.num(1 << rest.len()) + self.b.pack(rest);
            let i = self.call(counter, 32);
            assert_eq!(prev + 1, i);
            let cross = self.prev[i];
            self.sums.pair(0, self.d[i], cross);
            self.sums.path_side.push((side, self.d[i]));
            self.sums.path_copy.push((side, cross));
            prev = i;
        }
        prev
    }
    /// Groups of four, the last of which may be short. The counter runs on
    /// from level to level.
    fn fold(&mut self, nodes: &mut [usize], base: W<'a>, mut counter: u64) -> usize {
        let mut n = nodes.len();
        while n > 1 {
            let groups = n.div_ceil(4);
            for j in 0..groups {
                let width = (n - 4 * j).min(4);
                let i = self.call(base + self.b.num(counter), 16 * width);
                for k in 0..width {
                    self.sums.span(4 + 2 * k, 2, self.d[i]);
                    self.sums.copied[k].push((self.r[i], self.e[nodes[4 * j + k]]));
                }
                nodes[j] = i;
                counter += 1;
            }
            n = groups;
        }
        nodes[0]
    }

    /// The last row of chain c is start-1 plus the inclusive prefix sum
    /// of the step counts. Only seven low index bits and one carry can
    /// change across 89 rows. A zero-length chain has no copied head.
    fn heads(&mut self, start: usize, ds: &wots::Schedule<'a>) {
        let layer = (start - CHAINS) / LAYER;
        assert_eq!(start, CHAINS + layer * LAYER);
        let (bits, high) = self.heads[layer];
        let sources = wots::heads(self.b, ds, bits, high, &self.low);
        for (c, source) in sources.into_iter().enumerate() {
            let dest = start + wots::STEPS + c / 4;
            self.sums.diagonal[c % 4].push((self.d[dest], ds.y[c][0]));
            self.sums.copied[c % 4].push((self.r[dest], source));
        }
    }

    fn wots(&mut self, msg: [W<'a>; 2], chain: W<'a>, fold: W<'a>) -> usize {
        let schedule = wots::schedule(self.b, msg);
        let start = self.next;
        for j in 0..wots::STEPS {
            let i = self.call(chain + schedule.counters[j], 16);
            if j != 0 {
                // The first step consumes a signature node. Every other
                // step copies the preceding output of the same chain.
                let keep = self.b.one() + schedule.last[j - 1];
                self.sums.diagonal[0].push((keep, self.d[i]));
                self.sums.copied[0].push((keep, self.prev[i]));
            }
        }
        self.heads(start, &schedule);
        let mut roots: [usize; 16] =
            std::array::from_fn(|i| self.call(fold + self.b.num(i as u64), 64));
        self.fold(&mut roots, fold, 16)
    }

    fn signature(&mut self, key: [u64; 4], p: &Path<'a>) {
        let b = self.b;
        let msg = self.call(b.zero(), 32);
        self.fix(msg, 0, &key.map(|x| b.num(x)));
        self.fix(msg, 4, &p.finalizer);
        let message_key = self.call(b.num(trace::MESSAGE_KEY), 60);
        self.fix(message_key, 4, &p.salt);
        self.fix(message_key, 8, &p.pk);
        self.fix(message_key, 11, &[b.num(u64::from(SHAPE))]);
        let inner = self.call(b.zero(), 48);
        self.copy4(inner, 0, message_key);
        self.fix(inner, 4, &words::<2>(&trace::FRAME).map(|x| b.num(x)));
        self.copy4(inner, 2, msg);
        let digest = self.call(b.num(trace::SELECTOR), 64);
        self.copy4(digest, 1, inner);
        self.fix(digest, 8, &p.salt);
        self.fix(digest, 14, &p.digest);
        let bits = p.digest.map(|x| x.bits::<64>());
        let window = bits.as_flattened();
        // Each index has 12 of 16 bits. The position is the low 34 bits of
        // the last word.
        let mut position = &window[192..226];
        let at = b.pack(position);
        let mut roots: [usize; TREES] = std::array::from_fn(|t| {
            let index = &window[16 * t..16 * t + TREE_HEIGHT as usize];
            let base = b.num((t as u64) << 12) + shift(at, 16);
            let leaf = self.call(b.num(trace::FORS_LEAF) + base + b.pack(index), 16);
            self.path(leaf, index, b.num(trace::FORS_NODE) + base)
        });
        let mut node = self.fold(&mut roots, b.num(trace::FORS_FOLD) + shift(at, 4), 0);
        for (l, height) in HEIGHTS.into_iter().enumerate() {
            let message = p.messages[l];
            self.fix(node, 14, &message);
            let at = b.pack(position);
            let (path, tree) = position.split_at(height as usize);
            let l = l as u64;
            let chain = b.num(trace::CHAIN | (l << 49)) + shift(at, 8);
            let fold = b.num(trace::CHAIN_FOLD | (l << 49)) + shift(at, 9);
            node = self.wots(message, chain, fold);
            let base = b.num(trace::TREE_NODE | (l << 40)) + shift(b.pack(tree), height);
            node = self.path(node, path, base);
            position = tree;
        }
        self.fix(node, 14, &p.root);
        let key_hash = self.call_with(b.zero(), 64, trace::PLAIN);
        let iv = trace::IV.map(u32::to_le_bytes);
        self.fix(key_hash, 0, &words::<4>(iv.as_flattened()).map(|x| b.num(x)));
        self.fix(key_hash, 4, &key_block(b, p));
        self.fix(key_hash, 14, &p.pk);
        assert_eq!(self.next, CALLS);
        // P keys all other calls. The first has the vote identity, the
        // message a copied key and the last the plain BLAKE3 one.
        let others = [msg, inner, key_hash];
        let key_weight = b.sum(self.r.iter().copied().chain(others.map(|i| self.r[i])));
        let diagonal = b.sum(self.d.iter().copied().chain(others.map(|i| self.d[i])));
        self.sums.span(0, 4, diagonal);
        for j in 0..4 {
            self.sums.fixed[j] = self.sums.fixed[j] + key_weight * p.p[j];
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
) -> (Vec<Source>, arith::PortRoles) {
    let start = index * CALLS;
    let mut ports = Vec::with_capacity(96);
    ports.extend(path.pk.map(W::source));
    ports.extend(path.finalizer.map(W::source));
    ports.extend(path.p.map(W::source));
    ports.extend(path.salt.map(W::source));
    ports.extend(path.digest.map(W::source));
    ports.extend(path.messages.as_flattened().iter().copied().map(W::source));
    ports.extend(path.root.map(W::source));
    // These direct wires come from one link claim and one set of
    // challenge coordinates, shared by every row of this child.
    let at = ports.len();
    ports.extend(l.columns.map(W::source));
    ports.extend(l.last[..18].iter().copied().map(W::source));
    ports.push(l.multiplier.source());
    ports.extend(weights.low.map(W::source));
    let common = at..ports.len();
    let counters = [CHAINS - 1, CHAINS + LAYER - 1].map(|off| {
        let before = start + off;
        let at = ports.len();
        ports.extend((0..8).map(|i| b.num(((before % 128) >> i & 1) as u64).source()));
        let bits = at..ports.len();
        ports.push(weights.high[before / 128].source());
        ports.push(
            weights
                .high
                .get(before / 128 + 1)
                .copied()
                .unwrap_or_else(|| b.zero())
                .source(),
        );
        bits
    });
    (ports, arith::PortRoles { common, counters })
}

/// One shared row. The template has the same topology for every signer.
/// No imported constant is folded during construction.
fn row(
    mode: Mode,
    limit: Group,
    key: [u64; 4],
    sources: &[Source],
    factors: &factors::Factors,
    index: usize,
) -> Result<(Group, F, Vec<F64>, Tape)> {
    row_with_scratch(
        Builder::row(mode, limit, index, None),
        limit,
        key,
        sources,
        factors,
        index,
        &mut Scratch::default(),
    )
}

fn row_with_scratch(
    b: Builder,
    limit: Group,
    key: [u64; 4],
    sources: &[Source],
    factors: &factors::Factors,
    index: usize,
    scratch: &mut Scratch,
) -> Result<(Group, F, Vec<F64>, Tape)> {
    let mode = b.mode();
    let mut next = 0usize;
    let mut read = |wide: bool| {
        let source = sources[next];
        assert!(wide || !source.wide());
        next += 1;
        b.port(next - 1, wide, source.v)
    };
    let path = Path {
        pk: std::array::from_fn(|_| read(false)),
        finalizer: std::array::from_fn(|_| read(false)),
        p: std::array::from_fn(|_| read(false)),
        salt: std::array::from_fn(|_| read(false)),
        digest: std::array::from_fn(|_| read(false)),
        messages: std::array::from_fn(|_| std::array::from_fn(|_| read(false))),
        root: std::array::from_fn(|_| read(false)),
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
    let [r, e, d, prev] = factors.row(&b, index, next + 1);
    let mut sums = Sums::new(&b, scratch);
    Schedule {
        b: &b,
        next: 0,
        r,
        e,
        d,
        prev,
        heads,
        low,
        sums: &mut sums,
    }
    .signature(key, &path);
    let result = sums.terminal(&b, &l);
    assert_eq!(next, sources.len());
    let value = result.value();
    result.equal(b.port(next, true, value));
    let mut tape = b.take()?;
    let data = b.finish()?;
    tape.products.finish_emission()?;
    ensure!(data.size.calls == 0, "compression in signature template");
    let group = Group {
        rows: limit.rows,
        ports: next + 1 + factors::PORTS,
        words: data.size.words,
        gates: data.size.gates,
        narrow: if mode == Mode::Row {
            tape.products.finish_base()?
        } else {
            tape.gate_kinds().filter(|&v| v == rows::Kind::Base).count()
        },
        bits: if mode == Mode::Row {
            tape.products.bits.len()
        } else {
            tape.gate_kinds().filter(|&v| v == rows::Kind::Bit).count()
        },
    };
    if limit.gates != 0 {
        ensure!(group == limit, "variable signature layout");
    }
    Ok((group, value, data.words, tape))
}

pub(super) struct Plan<'a> {
    offset: W<'a>,
    key: [u64; 4],
    inputs: Vec<Vec<Source>>,
    factors: factors::Factors,
    group: Group,
    template: Tape,
}
#[derive(Default)]
pub(super) struct Assignments {
    binary: Vec<bool>,
    shared: Option<rows::Shared>,
    block: Vec<Vec<F64>>,
    table: arith::Cache,
}
impl<'a> Plan<'a> {
    pub fn new(b: &'a Builder, l: &Links<'a>, key: [u64; 4], paths: &[Path<'a>]) -> Result<Self> {
        let weights = Weights::new(b, l);
        let factors = factors::Factors::new(b, &l.random, &l.point);
        let mut roles = None;
        let inputs = paths
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let (ports, layout) = external(b, l, &weights, p, i);
                if let Some(prior) = &roles {
                    assert_eq!(prior, &layout);
                } else {
                    roles = Some(layout);
                }
                ports
            })
            .collect::<Vec<_>>();
        let shape = Group {
            rows: paths.len(),
            ..Default::default()
        };
        let (group, _, _, mut template) = row(Mode::Verify, shape, key, &inputs[0], &factors, 0)?;
        // BitFold uses GFNI byte matrices on Intel and NEON nibble
        // shuffles on ARM64. Keep the ordinary path on other targets.
        const SIMD_FOLD: bool = cfg!(any(
            all(
                target_arch = "x86_64",
                target_feature = "avx2",
                target_feature = "gfni"
            ),
            all(
                target_arch = "aarch64",
                target_feature = "neon",
                target_endian = "little"
            )
        ));
        if SIMD_FOLD && b.values() && group.rows >= 128 {
            template.binary = template.binary_products(group.words, &inputs);
            if (cfg!(all(target_arch = "x86_64", target_os = "linux"))
                || (cfg!(all(target_os = "macos", target_arch = "aarch64"))
                    && std::env::var_os("CROSSLINK_NO_GPU").is_some()))
                && group.rows == 1024
                && low_memory() == 0
            {
                template.shared = template.shared_extensions(group, roles.as_ref().unwrap());
                if template.shared.is_some() && std::env::var_os("CROSSLINK_SME_TRACE").is_some() {
                    eprintln!("signer extensions: backend=shared rows=1024");
                }
            }
        }
        Ok(Self {
            offset: l.offset,
            key,
            inputs,
            factors,
            group,
            template,
        })
    }

    fn assign(&self, output: Option<Vec<proof::Slots<'_>>>) -> Result<Assignments> {
        let Self {
            group,
            key,
            inputs,
            factors,
            ..
        } = self;
        let mask = rows::Mask::new(&self.template.binary, group.narrow)?;
        let shared = self.template.shared.as_ref();
        let emit = if rows::DIRECT {
            shared.and_then(|layout| {
                rows::Emission::compile(layout, &self.template, *group, &DOT_WIDTHS)
            })
        } else {
            None
        };
        let repack = shared.filter(|_| emit.is_none());
        let mut a = Assignments {
            binary: self.template.binary.clone(),
            shared: self.template.shared.clone(),
            ..Default::default()
        };
        a.block.resize_with(inputs.len(), Vec::new);
        a.table.values.resize(inputs.len(), F::ZERO);
        a.table
            .rows
            .resize_with(inputs.len(), rows::Products::default);
        let output =
            output.unwrap_or_else(|| (0..inputs.len()).map(|_| proof::Slots::default()).collect());
        ensure!(
            output.len() == inputs.len() && inputs.len() == group.rows,
            "incorrect assignment row count"
        );
        // A task reuses scratch for several assignments. The three public
        // positions written by each worker stay in their original order.
        inputs
            .par_iter()
            .zip_eq(a.block.par_iter_mut())
            .zip_eq(a.table.values.par_iter_mut())
            .zip_eq(a.table.rows.par_iter_mut())
            .zip_eq(output)
            .enumerate()
            .with_min_len(4)
            .try_for_each_init(
                || (Scratch::default(), Vec::new(), Vec::new()),
                |(scratch, buf, dense),
                 (i, ((((src, dst), terminal), products), slots))|
                 -> Result<()> {
                    let b = Builder::row_reusing(
                        Mode::Row,
                        *group,
                        i,
                        mask.as_ref(),
                        std::mem::take(buf),
                        repack.map(|_| std::mem::take(dense)),
                        emit.as_ref(),
                    );
                    let (_, value, words, tape) =
                        row_with_scratch(b, *group, *key, src, factors, i, scratch)?;
                    if slots.store(&words) {
                        *buf = words;
                    } else {
                        *dst = words;
                    }
                    *terminal = value;
                    *products = tape.products;
                    if let Some(layout) = repack {
                        *dense = layout.pack(products, *group, i)?;
                    }
                    Ok(())
                },
            )?;
        Ok(a)
    }
    pub fn finish(
        self,
        b: &'a Builder,
        session: &mut Session<'_, '_>,
        earlier: Option<Assignments>,
    ) -> Result<()> {
        let Assignments {
            block,
            table,
            binary,
            shared,
        } = if b.mode() == Mode::Witness {
            match earlier {
                Some(a) => a,
                None => self.assign(None)?,
            }
        } else {
            Assignments::default()
        };
        let Self {
            group,
            template,
            mut inputs,
            factors,
            mut offset,
            ..
        } = self;
        ensure!(binary == template.binary, "signer routing mismatch");
        ensure!(
            shared == template.shared,
            "signer extension layout mismatch"
        );
        if b.mode() == Mode::Witness {
            ensure!(
                block.len() == group.rows
                    && table.rows.len() == group.rows
                    && table.values.len() == group.rows,
                "incomplete signer assignment"
            );
        }
        for (i, src) in inputs.iter_mut().enumerate() {
            let term = b.element(if b.mode() == Mode::Witness {
                table.values[i]
            } else {
                F::ZERO
            });
            offset = offset + term;
            src.push(term.source());
        }
        let index = b.group(group, block, table);
        offset.is_zero();
        session.flush(b)?;
        if b.mode() == Mode::Witness {
            b.record(proof::Step::Signers(group, template, inputs, factors));
            Ok(())
        } else {
            rows::reduce(
                session,
                index,
                group,
                template,
                Vec::new(),
                inputs,
                &factors,
            )
        }
    }
}

// Numeric assignments need the same field values but no circuit addresses.
// Use the already parsed child values to start them while the main builder
// establishes their constraints. Only the main builder emits proof steps.
pub(super) fn preview(
    a: &Advice<'_>,
    output: Option<Vec<proof::Slots<'_>>>,
) -> Result<Assignments> {
    let b = Builder::new(Mode::Row);
    let path = |p: &wiring::Path| Path {
        pk: p.pk.map(|v| b.word(v)),
        finalizer: p.finalizer.map(|v| b.word(v)),
        p: p.p.map(|v| b.word(v)),
        salt: p.salt.map(|v| b.word(v)),
        digest: p.digest.map(|v| b.word(v)),
        messages: p.messages.map(|pair| pair.map(|v| b.word(v))),
        root: p.root.map(|v| b.word(v)),
    };
    let paths = a.ctx.paths.iter().map(path).collect::<Vec<_>>();
    let seed = hash::constant(&b, &a.ctx.seed.0);
    let mut reader = Reader::new(&b, Some(&a.tape), seed, a.prefix.len());
    let opening = equations::begin(&mut reader, &equations::Layout(paths.len()));
    b.take()?;
    Plan::new(&b, &opening.links, a.ctx.key, &paths)?.assign(output)
}

#[cfg(test)]
pub(super) fn check<'a>(
    b: &'a Builder,
    session: &mut Session<'_, '_>,
    l: &Links<'a>,
    key: [u64; 4],
    paths: &[Path<'a>],
) -> Result<()> {
    Plan::new(b, l, key, paths)?.finish(b, session, None)
}

/// Independently evaluate the verifier's template on the assigned words.
/// Give every equation a distinct bucket, including each grouped dot,
/// so no two failed checks can cancel. Check operand cache order too.
#[cfg(test)]
#[test]
fn assigned_signer_rows_match_every_template_equation() -> Result<()> {
    let b = Builder::new(Mode::Witness);
    let field = |i: usize| {
        let x = i as u64 + 1;
        b.element(F::new(x * 43, x * x, x ^ 0x8174))
    };
    let l = Links {
        random: (0..20).map(field).collect(),
        point: (20..40).map(field).collect(),
        columns: std::array::from_fn(|i| field(40 + i)),
        last: (58..76).map(field).collect(),
        multiplier: field(76),
        offset: b.zero(),
    };
    let weights = Weights::new(&b, &l);
    let factors = factors::Factors::new(&b, &l.random, &l.point);
    let key = [0, 123, u64::MAX, 1];
    let shape = Group {
        rows: 1024,
        ..Default::default()
    };
    let blank = Path {
        pk: [b.zero(); 3],
        finalizer: [b.zero(); 4],
        p: [b.zero(); 4],
        salt: [b.zero(); 4],
        digest: [b.zero(); 4],
        messages: [[b.zero(); 2]; 2],
        root: [b.zero(); 2],
    };
    // Equal product counts do not suffice if the assignment would
    // route a different set of gates to the packed fold.
    let mut plan = Plan::new(&b, &l, key, std::slice::from_ref(&blank))?;
    plan.template.binary = plan
        .template
        .binary_products(plan.group.words, &plan.inputs);
    let mut altered = plan.assign(None)?;
    let i = altered.binary.iter().position(|&v| v).unwrap();
    let j = altered.binary.iter().position(|&v| !v).unwrap();
    altered.binary.swap(i, j);
    let err = plan
        .finish(&b, &mut Session::Prepare, Some(altered))
        .unwrap_err();
    assert_eq!(err.to_string(), "signer routing mismatch");
    let (blank, roles) = external(&b, &l, &weights, &blank, 0);
    let (g, _, _, tape) = row(Mode::Verify, shape, key, &blank, &factors, 0)?;
    // Every width in this range has the bands that Staging reserves.
    assert!((13569..=13824).contains(&g.words), "{} words", g.words);
    let buckets = tape.selectors((0..g.gates).map(|i| F::new(i as u64, 0, 0)).collect());
    let shared = tape
        .shared_extensions(g, &roles)
        .expect("repeated symbolic signer wires");
    assert!(
        tape.shared_extensions(Group { rows: 1023, ..g }, &roles)
            .is_none()
    );
    let mut altered = roles.clone();
    altered.common.start -= 1;
    assert!(tape.shared_extensions(g, &altered).is_none());
    altered = roles.clone();
    altered.counters[1] = 80..88;
    assert!(tape.shared_extensions(g, &altered).is_none());
    assert!(
        tape.shared_extensions(
            Group {
                ports: g.ports - 1,
                ..g
            },
            &roles
        )
        .is_none()
    );
    assert!(!shared.small.is_empty());
    eprintln!(
        "translated extension pairs {} -> {} wide + {} bit pairs",
        shared.gates.len(),
        shared.picks.len(),
        shared.small.len()
    );
    let emit = rows::Emission::compile(&shared, &tape, g, &DOT_WIDTHS).unwrap();
    let mut wrong = DOT_WIDTHS;
    wrong.swap(0, 1);
    assert!(rows::Emission::compile(&shared, &tape, g, &wrong).is_none());
    assert!(
        rows::Emission::compile(&shared, &tape, Group { rows: 1023, ..g }, &DOT_WIDTHS).is_none()
    );
    let mut first_delta = None;
    for index in [0usize, 1, 63, 64, 255, 256, 511, 512, 1023] {
        let seed = 0xa867_b1ca_98ed_0347u64.wrapping_mul(index as u64 + 1);
        let path = Path {
            pk: std::array::from_fn(|j| b.word(seed.rotate_left(j as u32))),
            finalizer: std::array::from_fn(|j| b.word(seed.rotate_left(17 + j as u32))),
            p: std::array::from_fn(|j| b.word(seed.rotate_left(31 + j as u32))),
            salt: std::array::from_fn(|j| b.word(seed.rotate_left(43 + j as u32))),
            digest: std::array::from_fn(|j| b.word(seed.rotate_right(j as u32))),
            messages: [
                [b.word(if index % 2 == 0 { 0 } else { u64::MAX }); 2],
                [b.word(seed), b.word(!seed)],
            ],
            root: [b.word(!seed), b.word(seed.rotate_left(5))],
        };
        let (src, layout) = external(&b, &l, &weights, &path, index);
        assert_eq!(layout, roles);
        let (_, value, words, cache) = row(Mode::Row, g, key, &src, &factors, index)?;
        // The streaming split must preserve both operand orders, the
        // complete witness and the terminal of the dense assignment.
        let flags = tape.binary_products(g.words, std::slice::from_ref(&src));
        let packed = flags.iter().filter(|&&v| v).count();
        assert!(packed > 0 && packed < g.narrow);
        let mask = rows::Mask::new(&flags, g.narrow)?;
        let direct = Builder::row(Mode::Row, g, index, mask.as_ref());
        let (_, terminal, assigned, direct) = row_with_scratch(
            direct,
            g,
            key,
            &src,
            &factors,
            index,
            &mut Scratch::default(),
        )?;
        let mut reference = cache.products.clone();
        reference.compact(&flags, packed)?;
        assert_eq!(terminal, value);
        assert_eq!(assigned, words);
        assert_eq!(direct.products, reference);
        let mut retained = reference;
        let original = shared.pack(&mut retained, g, index)?;
        if rows::DIRECT {
            let emitted = Builder::row_reusing(
                Mode::Row,
                g,
                index,
                mask.as_ref(),
                Vec::new(),
                None,
                Some(&emit),
            );
            let (_, terminal, assigned, emitted) = row_with_scratch(
                emitted,
                g,
                key,
                &src,
                &factors,
                index,
                &mut Scratch::default(),
            )?;
            assert_eq!(terminal, value);
            assert_eq!(assigned, words);
            assert_eq!(
                emitted.products, retained,
                "direct extension emission at signer {index}"
            );
        }
        let delta = shared.offsets(&retained, &original);
        if let Some(expected) = &first_delta {
            assert_eq!(&delta, expected);
        } else {
            assert!(delta.iter().flatten().any(|&x| x != F::ZERO));
            first_delta = Some(delta);
        }
        let mut ports = src.iter().map(|w| w.v).collect::<Vec<_>>();
        ports.push(value);
        for block in factors.row(&b, index, 0) {
            ports.extend(block.into_iter().map(W::value));
        }
        let cols = words
            .into_iter()
            .map(|x| F::new(x.0, 0, 0))
            .collect::<Vec<_>>();
        let gates = tape.evaluate(&ports, &cols, F::ONE);
        let mut bits = cache.products.bits.into_iter();
        let mut base = cache.products.base.into_iter();
        let mut ext = cache.products.ext.into_iter();
        let mut residuals = vec![F::ZERO; g.gates];
        for ((gate, kind), bucket) in gates.into_iter().zip(tape.gate_kinds()).zip(&buckets) {
            let pair = match kind {
                rows::Kind::Bit => [F::new(bits.next().unwrap() as u64, 0, 0); 2],
                rows::Kind::Base => base.next().unwrap().map(|x| F::new(x.0, 0, 0)),
                rows::Kind::Ext => ext.next().unwrap(),
            };
            assert_eq!(
                pair,
                [gate.x, gate.y],
                "row {index}, equation {}",
                bucket.c0
            );
            residuals[bucket.c0 as usize] += gate.x * gate.y + gate.z;
        }
        assert_eq!((bits.len(), base.len(), ext.len()), (0, 0, 0));
        for (i, r) in residuals.into_iter().enumerate() {
            assert_eq!(r, F::ZERO, "row {index}, equation {i}");
        }
    }
    Ok(())
}
