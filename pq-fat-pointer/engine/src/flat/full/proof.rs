//! One WHIR commitment binds the top-level arithmetic witness with the
//! packed BLAKE3 rows and two aligned blocks of signer assignments. All
//! three are opened together, including the packed ring-switch claim.
use super::arith::{Accum, Data, Mode, Size};
use super::*;
use primitives::field::F192Unreduced as Acc;

#[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
mod early;

pub(super) trait Program {
    /// The verifier evaluates this with absent advice. Public data alone
    /// determines every loop bound, branch and allocated coordinate.
    fn synthesize(&self, b: &Builder, s: &mut Session<'_, '_>) -> Result<()>;
    fn prepare(&self, mode: Mode) -> Result<Data> {
        let b = Builder::new(mode);
        self.synthesize(&b, &mut Session::Prepare)?;
        b.finish()
    }
    fn for_commit(&self) -> Result<(Data, Option<Staging>)> {
        Ok((self.prepare(Mode::Witness)?, None))
    }
}

/// A power-of-two slice of columns from every signer in one child.
/// Rows are contiguous within a band. The last band may have a zero tail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Band {
    pub first: usize,
    pub width: usize,
    pub offset: usize,
}
impl Band {
    pub fn span(self, g: arith::Group) -> usize {
        self.width * g.rows.next_power_of_two()
    }
    pub fn range(self) -> std::ops::Range<usize> {
        self.first..self.first + self.width
    }
}

pub(super) struct Claims<'q> {
    pub bands: &'q [Vec<Band>; 2],
    pub q: &'q [F64],
    pub points: Vec<pcs::StackClaim>,
    pending: Vec<Transpose>,
    scratch: Vec<Triple>,
}

struct Transpose {
    tape: arith::Tape,
    selector: Vec<F>,
    point: Vec<F>,
    beta: F,
    mix: F,
    hash: usize,
    start: usize,
}

impl Claims<'_> {
    /// Top-level terminal weights enter only the final dot product. Add
    /// them while other workers are folding signer rows. Each segment
    /// retains the offsets of the child that generated it.
    pub fn apply_pending(&mut self, a: &mut Accum) {
        let saved = (a.hash, a.start);
        for t in self.pending.drain(..) {
            a.hash = t.hash;
            a.start = t.start;
            t.tape.transpose(
                a,
                arith::Selector::Point(&t.selector),
                &t.point,
                t.beta,
                t.mix,
            );
        }
        (a.hash, a.start) = saved;
    }
}

/// Challenge-independent data recorded as we build the witness. The verifier
/// still synthesizes the public circuit independently. The prover visits
/// these steps in exactly that order, sampling challenges only on replay.
pub(super) enum Step {
    Top(arith::Tape),
    Align(Vec<arith::Source>, Vec<arith::Source>),
    Signers(
        arith::Group,
        arith::Tape,
        Vec<Vec<arith::Source>>,
        factors::Factors,
    ),
    Next {
        hash: usize,
        words: usize,
    },
}

pub(super) enum Session<'a, 't> {
    Prepare,
    Write(&'a mut ProverState, &'a mut Accum, &'a mut Claims<'t>),
    Read(&'a mut Transcript<'t>, &'a mut Accum, &'a mut Claims<'t>),
}

// This is the same low/high tensor as eq_table. Keep the two short
// factors in cache and multiply only for a row carrying a contribution.
// The low nine bits index a contiguous run, including a partial last run.
fn top_weights(point: &[F], gates: usize) -> impl Fn(usize) -> F + Sync + use<> {
    assert_eq!(point.len(), gates.next_power_of_two().ilog2() as usize);
    let bits = point.len().min(9);
    let low = eq_table_serial(&point[..bits]);
    let high = eq_table_serial(&point[bits..]);
    move |i| {
        let w = low[i & (low.len() - 1)];
        if high.len() == 1 {
            w
        } else {
            w * high[i >> bits]
        }
    }
}

// The same low-bit-first fold as gkr::prove_layer. A block owns both
// members of every pair until its live prefix contains just one triple.
// Apply each sampled challenge and compute the next two coefficients while
// that block is hot. A suffix of zero blocks stays zero after every fold.
fn compact_top_layer(
    ps: &mut ProverState,
    rows: &mut Vec<Triple>,
    src: &arith::TopRows,
    weight: impl Fn(usize) -> F + Sync,
) -> Vec<F> {
    const BLOCK: usize = 256;
    const SERIAL: usize = 4096;

    #[inline(always)]
    fn fold(l: Triple, r: Triple, t: F) -> Triple {
        let [x, y] = primitives::field::mul2([t; 2], [l.x + r.x, l.y + r.y]);
        Triple {
            x: l.x + x,
            y: l.y + y,
            z: l.z + t * (l.z + r.z),
        }
    }

    let padded = src.len().next_power_of_two();
    let mut point = Vec::new();
    if src.only_equalities() {
        // Checked equality gates are all (0, 0, 0). Every folded row is
        // zero too. Keep every message and challenge, including padding.
        rows.clear();
        rows.push(Triple::default());
        for _ in 0..padded.ilog2() {
            ps.add_scalars(&[F::ZERO, F::ZERO]);
            point.push(ps.sample());
        }
        return point;
    }
    let len = if src.len() <= SERIAL {
        padded
    } else {
        src.len().next_multiple_of(BLOCK)
    };
    (0..len)
        .into_par_iter()
        .map(|i| src.weighted(i, || weight(i)))
        .collect_into_vec(rows);
    if rows.len() > SERIAL {
        let blocks = rows.len() / BLOCK;
        let mut live = BLOCK;
        while live > 1 && blocks * live > SERIAL {
            let previous = point.last().copied();
            let (xy, delta, z) = rows
                .par_chunks_exact_mut(BLOCK)
                .map(|part| {
                    if let Some(t) = previous {
                        for i in 0..live {
                            part[i] = fold(part[2 * i], part[2 * i + 1], t);
                        }
                    }
                    let (mut xy, mut delta, mut z) = (Acc::ZERO, Acc::ZERO, F::ZERO);
                    for &[l, r] in part[..live].as_chunks::<2>().0 {
                        xy ^= l.x.mul_unreduced(l.y);
                        delta ^= (l.x + r.x).mul_unreduced(l.y + r.y);
                        z += l.z;
                    }
                    (xy, delta, z)
                })
                .reduce(
                    || (Acc::ZERO, Acc::ZERO, F::ZERO),
                    |(a, b, c), (d, e, f)| (a ^ d, b ^ e, c + f),
                );
            ps.add_scalars(&[xy.reduce() + z, delta.reduce()]);
            point.push(ps.sample());
            live /= 2;
        }
        // Consume the final sampled challenge while rejoining the blocks.
        // Each destination precedes the next unread input.
        let t = *point.last().unwrap();
        for block in 0..blocks {
            for i in 0..live {
                let pair = block * BLOCK + 2 * i;
                rows[block * live + i] = fold(rows[pair], rows[pair + 1], t);
            }
        }
        rows.truncate(blocks * live);
    }
    rows.resize(rows.len().next_power_of_two(), Triple::default());
    point.extend(gkr::prove_layer::<1>(ps, rows));
    point
}

impl Session<'_, '_> {
    /// Each segment proves a sum of selector[i] * (a[i]*b[i]+c[i]).
    /// The challenge mixing its three terminals and the challenge adding
    /// that claim to the earlier segments follow all three terminals.
    pub fn flush(&mut self, b: &Builder) -> Result<()> {
        let tape = b.take()?;
        if b.mode() == Mode::Witness {
            b.record(Step::Top(tape));
        } else if matches!(self, Self::Read(..)) {
            self.segment(tape)?;
        }
        Ok(())
    }

    fn segment(&mut self, mut tape: arith::Tape) -> Result<()> {
        let n = tape.gates.len().next_power_of_two();
        let log = n.ilog2() as usize;
        let (rho, point, last, beta, mix, out, queue) = match self {
            Self::Prepare => unreachable!(),
            Self::Write(ps, out, claims) => {
                let selector = ps.sample_vec(log);
                let src = std::mem::take(&mut tape.rows);
                assert_eq!(src.len(), tape.gates.len());
                let point = compact_top_layer(
                    ps,
                    &mut claims.scratch,
                    &src,
                    top_weights(&selector, src.len()),
                );
                let Triple { x, y, z } = claims.scratch[0];
                ps.add_scalars(&[x, y, z]);
                (
                    selector,
                    point,
                    [x, y, z],
                    ps.sample(),
                    ps.sample(),
                    out,
                    Some(&mut claims.pending),
                )
            }
            Self::Read(t, out, _) => {
                let rho = samples(t, log);
                let (point, claim) = gkr::read_layer(t, log, F::ZERO)?;
                let [x, y, z] =
                    [t.next_scalar()?, t.next_scalar()?, t.next_scalar()?].map(from_scalar);
                ensure!(claim == x * y + z, "invalid arithmetic reduction");
                (
                    rho,
                    point,
                    [x, y, z],
                    from_scalar(t.sample()),
                    from_scalar(t.sample()),
                    out,
                    None,
                )
            }
        };
        let [x, y, z] = last;
        out.target += mix * (x + beta * (y + beta * z));
        if let Some(queue) = queue {
            queue.push(Transpose {
                tape,
                selector: rho,
                point,
                beta,
                mix,
                hash: out.hash,
                start: out.start,
            });
        } else {
            tape.transpose(out, arith::Selector::Point(&rho), &point, beta, mix);
        }
        Ok(())
    }
}

pub(super) fn prepare(p: &impl Program, mode: Mode) -> Result<Data> {
    p.prepare(mode)
}

struct Layout {
    size: Size,
    shape: StackShape,
    start: usize,
    top: usize,
    bands: [Vec<Band>; 2],
}

/// Disjoint destinations for one signer, possibly in different bands.
#[derive(Default)]
pub(super) struct Slots<'a>(Vec<(usize, &'a mut [F64])>);

impl Slots<'_> {
    /// Each band addresses its original columns. An unexpected wider row
    /// stays with the ordinary packer. Unused slots start and stay zero.
    pub fn store(self, words: &[F64]) -> bool {
        let mut written = 0;
        for (first, dst) in self.0 {
            if first < words.len() {
                let n = dst.len().min(words.len() - first);
                dst[..n].copy_from_slice(&words[first..first + n]);
                written += n;
            }
        }
        written == words.len()
    }
}

/// Allocate the final stack while the two child builders are still running.
/// The estimate decides storage only. The circuit supplies the actual layout.
pub(super) struct Staging {
    q: pcs::Words,
    layout: Layout,
}

impl Staging {
    pub fn full() -> Result<Self> {
        Self::full_layout().map(Self::new)
    }

    fn full_layout() -> Result<Layout> {
        // Typical public dimensions of two full v5 children. The powers
        // of two reserve the top region without inspecting witness values.
        let group = arith::Group {
            rows: 1024,
            words: 19564,
            ..Default::default()
        };
        Layout::new(Size {
            calls: 1 << 15,
            words: 1 << 21,
            groups: [group; 2],
            ..Default::default()
        })
    }

    fn new(layout: Layout) -> Self {
        Self {
            q: pcs::Words::zeroed(layout.shape.committed_len()),
            layout,
        }
    }

    pub fn rows(&mut self) -> [Vec<Slots<'_>>; 2] {
        let mut rows: [_; 2] = std::array::from_fn(|i| {
            (0..self.layout.size.groups[i].rows)
                .map(|_| Slots::default())
                .collect::<Vec<_>>()
        });
        let mut regions: Vec<_> = self
            .layout
            .bands
            .iter()
            .enumerate()
            .flat_map(|(i, bands)| bands.iter().map(move |&b| (i, b)))
            .collect();
        regions.sort_unstable_by_key(|(_, b)| b.offset);
        let mut out = &mut self.q[..];
        let mut at = 0;
        for (i, b) in regions {
            let size = b.width * rows[i].len();
            let (_, rest) = out.split_at_mut(b.offset - at);
            let (dst, tail) = rest.split_at_mut(size);
            out = tail;
            at = b.offset + size;
            for (slots, part) in rows[i].iter_mut().zip(dst.chunks_exact_mut(b.width)) {
                slots.0.push((b.first, part));
            }
        }
        rows
    }

    /// Restore complete rows on a layout miss, without another synthesis.
    fn reconcile(
        self,
        actual: &Layout,
        blocks: &mut [Vec<Vec<F64>>],
    ) -> Result<Option<pcs::Words>> {
        ensure!(blocks.len() == 2, "expected two direct signer groups");
        let mut keep =
            self.q.len() == actual.shape.committed_len() && self.layout.bands == actual.bands;
        for (i, rows) in blocks.iter().enumerate() {
            ensure!(
                rows.len() == actual.size.groups[i].rows
                    && rows.len() == self.layout.size.groups[i].rows,
                "incorrect staged row count"
            );
            keep &= rows.iter().all(Vec::is_empty);
        }
        if keep {
            return Ok(Some(self.q));
        }
        for (i, rows) in blocks.iter_mut().enumerate() {
            let width = actual.size.groups[i].words;
            for (r, row) in rows.iter_mut().enumerate() {
                if !row.is_empty() {
                    continue;
                }
                row.resize(width, F64::ZERO);
                let mut restored = 0;
                for b in &self.layout.bands[i] {
                    if b.first < width {
                        let n = b.width.min(width - b.first);
                        let pos = b.offset + r * b.width;
                        row[b.first..b.first + n].copy_from_slice(&self.q[pos..pos + n]);
                        restored += n;
                    }
                }
                ensure!(restored == width, "incomplete staged row");
            }
        }
        Ok(None)
    }
}

impl HashLayout for Layout {
    fn active(&self) -> usize {
        self.size.calls
    }
    fn lane_log(&self) -> Option<usize> {
        None
    }
}

impl Layout {
    fn new(size: Size) -> Result<Self> {
        ensure!(
            size.calls > 0 && size.calls <= 1 << 21 && size.words <= 1 << 28,
            "unsupported circuit size"
        );
        let start = (1usize << stack_shape(size.calls).mu).max(size.words.next_power_of_two());
        let span = (start + size.words).next_power_of_two();
        let mut bands = size.groups.map(|g| {
            let mut out = Vec::new();
            let mut first = 0;
            while first < g.words {
                let rem = g.words - first;
                let width = if rem <= 1024 {
                    rem.next_power_of_two()
                } else {
                    1 << rem.ilog2()
                };
                out.push(Band {
                    first,
                    width,
                    offset: 0,
                });
                first += width;
            }
            out
        });
        let mut ranges = vec![(span, 2, 0)];
        for i in 0..2 {
            for (j, b) in bands[i].iter().enumerate() {
                ranges.push((b.span(size.groups[i]), i, j));
            }
        }
        // First fit, largest alignments first. Only the occupied part
        // of the top block needs storage. Its linear weight vanishes on
        // the tail, which may contain signer bands from either child.
        ranges.sort_by_key(|&(n, i, _)| (std::cmp::Reverse(n), i));
        let mut occupied: Vec<(usize, usize)> = Vec::new();
        let mut top = 0;
        for (align, i, j) in ranges {
            let len = if i == 2 { start + size.words } else { align };
            let mut offset = 0;
            for &(base, end) in &occupied {
                if offset + len <= base {
                    break;
                }
                if offset < end {
                    offset = end.next_multiple_of(align);
                }
            }
            if i == 2 {
                top = offset;
            } else {
                bands[i][j].offset = offset;
            }
            occupied.push((offset, offset + len));
            occupied.sort_unstable();
        }
        let used = occupied.last().unwrap().1;
        let mu = used.next_power_of_two().ilog2() as usize;
        ensure!(mu <= verifier::MAX_STACKED_LOG, "stack limit");
        let n_lanes = used.div_ceil(1 << (mu - verifier::INITIAL_FOLDING_FACTOR));
        Ok(Self {
            size,
            shape: StackShape { mu, n_lanes },
            start,
            top,
            bands,
        })
    }

    /// Write the packed hash, top arithmetic and signer assignments directly
    /// into their committed positions. Only gaps and padding need clearing.
    fn witness(
        &self,
        calls: &[Call],
        words: &[F64],
        blocks: &mut [Vec<Vec<F64>>],
        staged: Option<Staging>,
    ) -> Result<pcs::Words> {
        use std::mem::MaybeUninit;

        const CHUNK: usize = 128 * 1024;
        fn zero(out: &mut [MaybeUninit<F64>]) {
            if out.len() <= CHUNK {
                out.fill(MaybeUninit::new(F64::ZERO));
            } else {
                out.par_chunks_mut(CHUNK)
                    .for_each(|chunk| chunk.fill(MaybeUninit::new(F64::ZERO)));
            }
        }

        ensure!(
            calls.len() == self.active() && words.len() == self.size.words,
            "incomplete top witness"
        );
        let staged = match staged {
            Some(staging) => staging.reconcile(self, blocks)?,
            None => None,
        };
        let prefix = if staged.is_some() { self.top } else { 0 };
        // A band can precede the top region or occupy its unused alignment
        // tail. Only reserve the actual top extent, then walk physical order.
        let mut regions = vec![(self.top, self.start + words.len(), None)];
        ensure!(blocks.len() <= self.bands.len(), "extra signer witness");
        for (i, bands) in self.bands.iter().enumerate() {
            let group = self.size.groups[i];
            if staged.is_some() {
                continue;
            }
            let rows = blocks.get(i).map(Vec::as_slice).unwrap_or_default();
            ensure!(
                rows.len() == group.rows && rows.iter().all(|r| r.len() == group.words),
                "incomplete signer witness"
            );
            for &band in bands {
                let end = (band.first + band.width).min(group.words);
                regions.push((band.offset, band.span(group), Some((band, end, rows))));
            }
        }
        regions.sort_unstable_by_key(|r| r.0);
        let fill = |mut out: &mut [MaybeUninit<F64>]| -> Result<()> {
            let mut cursor = prefix;
            for (offset, len, band) in regions {
                ensure!(offset >= cursor, "overlapping witness regions");
                let (gap, rest) = out.split_at_mut(offset - cursor);
                zero(gap);
                let (dst, tail) = rest.split_at_mut(len);
                if let Some((band, end, rows)) = band {
                    let (active, inactive) = dst.split_at_mut(rows.len() * band.width);
                    active
                        .par_chunks_mut(band.width)
                        .zip_eq(rows.par_iter())
                        .for_each(|(row, src)| {
                            let (data, pad) = row.split_at_mut(end - band.first);
                            data.write_copy_of_slice(&src[band.first..end]);
                            pad.fill(MaybeUninit::new(F64::ZERO));
                        });
                    zero(inactive);
                } else {
                    let stride = self.groups() << self.block_log();
                    let (prefix, arithmetic) = dst.split_at_mut(self.start);
                    let (hash, padding) = prefix.split_at_mut(3 * stride * 64);
                    let (tiles, remainder) = hash.as_chunks_mut::<TILE_WORDS>();
                    assert!(remainder.is_empty());
                    let (a, bc) = tiles.split_at_mut(stride / 8);
                    let (b, c) = bc.split_at_mut(stride / 8);
                    a.par_iter_mut()
                        .zip_eq(b)
                        .zip_eq(c)
                        .enumerate()
                        .try_for_each(|(i, ((a, b), c))| {
                            fill_tile(i, calls.len(), &|k| &calls[k], [a, b, c])
                        })?;
                    zero(padding);
                    arithmetic
                        .par_chunks_mut(CHUNK)
                        .zip_eq(words.par_chunks(CHUNK))
                        .for_each(|(dst, src)| {
                            dst.write_copy_of_slice(src);
                        });
                }
                cursor = offset + len;
                out = tail;
            }
            zero(out);
            Ok(())
        };
        if let Some(mut q) = staged {
            // SAFETY: the fill writes only initialized words, including on error.
            let top = &mut q[prefix..][..self.start + words.len()];
            fill(unsafe { primitives::as_uninit_mut(top) })?;
            return Ok(q);
        }
        // SAFETY: successive splits consume every gap and region, then zero
        // the remainder. Each band fills whole rows and its inactive tail.
        // The top fills three equal strips via fill_tile, pads the prefix,
        // and copies all arithmetic words. Errors free the allocation unread.
        unsafe { pcs::Words::try_filled(self.shape.committed_len(), fill) }
    }

    fn empty_accumulator(&self) -> Accum {
        let start = (64 * self.size.calls)
            .max(self.size.words)
            .next_power_of_two();
        assert!(start <= self.start);
        let weights = if start >= 1 << 17 {
            (0..2 * start)
                .into_par_iter()
                .with_min_len(32 * 1024)
                .map(|_| F::ZERO)
                .collect::<Vec<_>>()
        } else {
            vec![F::ZERO; 2 * start]
        };
        Accum {
            hash: 0,
            start,
            weights,
            target: F::ZERO,
        }
    }

    fn accumulate(&self, offsets: &[usize], point: &[F], upper: [F; 4], delta: [F; 4]) -> Accum {
        let mut a = self.empty_accumulator();
        a.bind_outputs(offsets, point, upper, delta);
        a
    }
}

impl Accum {
    fn bind_outputs(&mut self, offsets: &[usize], point: &[F], upper: [F; 4], delta: [F; 4]) {
        for (&index, w) in offsets.iter().zip(eq_table_serial(point)) {
            for j in 0..4 {
                self.weights[self.start + index + j] += w * delta[j];
            }
        }
        self.target = upper.into_iter().zip(delta).map(|(x, w)| x * w).sum();
    }
}

// The linear engine touches only the first 64 words per compression row
// and the arithmetic tail. Keep two lanes under one sumcheck. The ring
// opening still authenticates the three full BLAKE3 strips.
struct Lane<'a> {
    offset: usize,
    base: &'a [F64],
    weights: &'a mut [F],
    // Initially the high half of the weights. The first fold consumes
    // each weight before replacing it with the lifted base-field value.
    values: &'a mut [F],
}

impl Lane<'_> {
    fn round(&self) -> (Acc, Acc) {
        let width = self.weights.len();
        (0..width)
            .into_par_iter()
            .with_min_len(4096)
            .map(|i| {
                let x = self.weights[i];
                let y = self.values[i];
                let v = self.base.get(i).copied().unwrap_or_default();
                let u = self.base.get(i + width).copied().unwrap_or_default();
                (x.mul_base_unreduced(v), (x + y).mul_base_unreduced(v + u))
            })
            .reduce(|| (Acc::ZERO, Acc::ZERO), |(a, b), (c, d)| (a ^ c, b ^ d))
    }

    // Fold both halves of the next high-bit pair, accumulating that
    // round's coefficients before the folded entries leave the core.
    fn fold_round(&mut self, width: usize, first: bool, t: F) -> (Acc, Acc) {
        let (weights, high_w) = self.weights.split_at_mut(width);
        let (values, high_v) = self.values.split_at_mut(width);
        let fold = |i: usize, w: &mut F, v: &mut F| {
            if first {
                *w += t * (*w + *v);
                let x = self.base.get(i).copied().unwrap_or_default();
                let y = self.base.get(i + width).copied().unwrap_or_default();
                *v = F::new(x.0, 0, 0) + t.mul_base(x + y);
            } else {
                let [dw, dv] = primitives::field::mul2([t; 2], [*w + high_w[i], *v + high_v[i]]);
                *w += dw;
                *v += dv;
            }
        };
        if width == 1 {
            fold(0, &mut weights[0], &mut values[0]);
            return (Acc::ZERO, Acc::ZERO);
        }
        let half = width / 2;
        let (x, y) = weights.split_at_mut(half);
        let (v, u) = values.split_at_mut(half);
        (x, y, v, u)
            .into_par_iter()
            .enumerate()
            .with_min_len(2048)
            .map(|(i, (x, y, v, u))| {
                fold(i, x, v);
                fold(i + half, y, u);
                (x.mul_unreduced(*v), (*x + *y).mul_unreduced(*v + *u))
            })
            .reduce(|| (Acc::ZERO, Acc::ZERO), |(a, b), (c, d)| (a ^ c, b ^ d))
    }
}

fn dot_claim(
    ps: &mut ProverState,
    q: &[F64],
    ctx: &Layout,
    mut a: Accum,
) -> Result<[pcs::StackClaim; 2]> {
    let n = a.start;
    let (head, tail) = a.weights.split_at_mut(n);
    let mut width = n / 2;
    let mut lanes = [head, tail].map(|weights| {
        let (weights, values) = weights.split_at_mut(width);
        Lane {
            offset: ctx.top,
            base: &q[ctx.top..],
            weights,
            values,
        }
    });
    lanes[1].offset += ctx.start;
    lanes[1].base = &q[lanes[1].offset..];
    let mut point = Vec::with_capacity(n.ilog2() as usize);
    let mut target = a.target;
    let [left, right] = &mut lanes;
    let mut msg = rayon::join(|| left.round(), || right.round());
    while width != 0 {
        let first = point.is_empty();
        let ((s1, c1), (s2, c2)) = msg;
        let (s, c) = ((s1 ^ s2).reduce(), (c1 ^ c2).reduce());
        ps.add_scalars(&[s, c]);
        let t = ps.sample();
        target = s + t * (target + c + t * c);
        point.push(t);
        msg = rayon::join(
            || left.fold_round(width, first, t),
            || right.fold_round(width, first, t),
        );
        width /= 2;
    }
    ensure!(
        target == lanes.iter().map(|l| l.values[0] * l.weights[0]).sum::<F>(),
        "inconsistent arithmetic witness"
    );
    point.reverse();
    ps.add_scalars(&[lanes[0].values[0], lanes[1].values[0]]);
    Ok(lanes.map(|lane| pcs::StackClaim::Point {
        offset: lane.offset,
        low_point: point.clone(),
        value: lane.values[0],
    }))
}

fn read_claim(t: &mut Transcript<'_>, ctx: &Layout, a: Accum) -> Result<[pcs::StackClaim; 2]> {
    let log = a.start.ilog2() as usize;
    let (mut point, claim) = gkr::read_layer(t, log, a.target)?;
    point.reverse();
    let values = [t.next_scalar()?, t.next_scalar()?].map(from_scalar);
    let (lo, hi) = point.split_at(log / 2);
    let low = eq_table_serial(lo);
    let high = eq_table_serial(hi);
    let mut sum = F::ZERO;
    for (weights, v) in a.weights.chunks_exact(a.start).zip(values) {
        let eval: F = weights
            .par_chunks(low.len())
            .zip_eq(&high)
            .map(|(slice, &w)| {
                let dot = slice
                    .iter()
                    .zip(&low)
                    .fold(Acc::ZERO, |s, (&x, &y)| s ^ x.mul_unreduced(y));
                w * dot.reduce()
            })
            .sum();
        sum += eval * v;
    }
    ensure!(sum == claim, "invalid linear opening");
    Ok(std::array::from_fn(|i| pcs::StackClaim::Point {
        offset: ctx.top + i * ctx.start,
        low_point: point.clone(),
        value: values[i],
    }))
}

pub(super) fn prove(p: &impl Program, iv: Digest, seed: Digest) -> Result<Vec<u8>> {
    let mut stamp = Instant::now();
    let trace = std::env::var_os("CROSSLINK_STAGE_RUSAGE").is_some();
    let mut mark = |name: &str| {
        if trace {
            eprintln!("stage={name} wall_s={:.4}", stamp.elapsed().as_secs_f64());
            stamp = Instant::now();
        }
    };
    let (data, staged) = p.for_commit()?;
    let Data {
        size,
        calls,
        words,
        uppers,
        mut blocks,
        tables,
        steps,
    } = data;
    let ctx = Layout::new(size)?;
    let stride = ctx.groups() << ctx.block_log();
    let q = ctx.witness(&calls, &words, &mut blocks, staged)?;
    drop((calls, words, blocks));
    if trace {
        eprintln!(
            "full_pair {size:?} mu={} lanes={}",
            ctx.shape.mu, ctx.shape.n_lanes
        );
    }
    if low_memory() > 0 {
        allocator::release();
    }
    mark("witness");
    let mut ps = ProverState::new(iv.words(), seed.words());
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let (commitment, ood) = if early::eligible(&ctx) {
        let (c, values) = pcs::commit_with_lanes(&mut ps, &q, ctx.shape, v5::RATE);
        (c, Some(values))
    } else {
        (pcs::commit(&mut ps, &q, ctx.shape, v5::RATE), None)
    };
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    let commitment = pcs::commit(&mut ps, &q, ctx.shape, v5::RATE);
    if low_memory() > 0 {
        allocator::release();
    }
    mark("commit");
    let strips = primitives::cast_slice::<_, [u64; 64]>(&q[ctx.top..][..3 * stride * 64]);
    let log = ctx.block_log();
    // The top linear coefficients are all zero until after the hash proof.
    // Each plane of 64 calls needs 10,752 pairs (172,032 bytes). The two
    // lanes provide at least 2 * 64 * 64 fields per plane (196,608 bytes).
    // Keep GPU, reduced-memory and small traces on their usual paths.
    let borrow = (cfg!(all(target_os = "linux", target_arch = "x86_64"))
        || (cfg!(all(target_os = "macos", target_arch = "aarch64"))
            && std::env::var_os("CROSSLINK_NO_GPU").is_some()))
        && low_memory() == 0
        && ctx.shape.n_lanes == 49
        && ctx.active() >= 8192;
    let mut reserved = borrow.then(|| ctx.empty_accumulator());
    if borrow && std::env::var_os("CROSSLINK_SME_TRACE").is_some() {
        eprintln!("blake3 scratch: backend=borrowed");
    }
    let challenge = |msg: &[F]| {
        ps.add_scalars(msg);
        ps.sample()
    };
    let (r, reductions) = if let Some(a) = reserved.as_mut() {
        engine::reduce_strips_borrowed(strips, ctx.active(), log, log, &mut a.weights, challenge)?
    } else {
        let mut workspace = Workspace::default();
        workspace.set_low_memory(low_memory());
        workspace.prepare(ctx.active());
        workspace.reduce_strips_at(strips, ctx.active(), log, log, challenge)?
    };
    let mut upper = [F::ZERO; 4];
    for (&i, w) in uppers.iter().zip(eq_table_serial(&r.point)) {
        for j in 0..4 {
            upper[j] += w.mul_base(q[ctx.top + ctx.start + i + j]);
        }
    }
    let opening = gkr::prove_outputs(
        &mut ps,
        &r,
        &reductions.folded,
        active_weight(&r.point, ctx.active()),
        Some(upper),
    );
    let (mut ring, _) = packing::prove(&mut ps, &ctx, &opening, &reductions);
    ring.offset = ctx.top;
    drop(reductions);
    if low_memory() > 0 {
        allocator::release();
    }
    mark("hash");
    let arithmetic = || -> Result<Vec<pcs::StackClaim>> {
        let mut a = reserved.unwrap_or_else(|| ctx.empty_accumulator());
        a.bind_outputs(
            &uppers,
            &r.point,
            upper,
            std::array::from_fn(|_| ps.sample()),
        );
        let mut claims = Claims {
            bands: &ctx.bands,
            q: &q,
            pending: Vec::new(),
            scratch: Vec::new(),
            points: Vec::new(),
        };
        let start = a.start;
        let mut groups = tables.into_iter().enumerate();
        let mut count = 0;
        for step in steps {
            let mut s = Session::Write(&mut ps, &mut a, &mut claims);
            match step {
                Step::Top(tape) => {
                    count += 1;
                    s.segment(tape)?;
                }
                Step::Align(words, low) => align::reduce(&mut s, &words, &low)?,
                Step::Signers(g, tape, inputs, factors) => {
                    let (i, table) = groups
                        .next()
                        .ok_or_else(|| anyhow::anyhow!("missing signer assignments"))?;
                    ensure!(size.groups[i] == g, "different signer layout");
                    rows::reduce(&mut s, i, g, tape, table.rows, inputs, &factors)?;
                }
                Step::Next { hash, words } => {
                    a.hash = hash;
                    a.start = start + words;
                }
            }
        }
        ensure!(
            count == size.segments && groups.next().is_none(),
            "different arithmetic layout"
        );
        claims.apply_pending(&mut a);
        a.start = start;
        a.hash = 0;
        if low_memory() > 0 {
            allocator::release();
        }
        mark("arithmetic");
        drop(claims.scratch);
        let mut points = claims.points;
        points.extend(dot_claim(&mut ps, &q, &ctx, a)?);
        if low_memory() > 0 {
            allocator::release();
        }
        mark("linear");
        Ok(points)
    };
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let (points, lanes) = early::run(&q, commitment.mu, &ring, ood, arithmetic)?;
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    let (points, lanes) = (arithmetic()?, None);
    pcs::open_with_lanes(&mut ps, commitment, q, &points, &ring, lanes);
    mark("opening");
    Ok(ps.into_proof())
}

pub(super) fn verify(p: &impl Program, iv: Digest, seed: Digest, packet: &[u8]) -> Result<()> {
    let Data { size, uppers, .. } = prepare(p, Mode::Count)?;
    let ctx = Layout::new(size)?;
    let mut t = Transcript::new(packet, iv, seed, true);
    let root = t.next_digest()?;
    let z = t.samples(ctx.shape.mu);
    let ood = t.next_scalar()?;
    let mut r = Reduction::new(from_scalar(t.sample()), samples(&mut t, ctx.log()));
    for _ in 0..ctx.log() {
        let c = [t.next_scalar()?, t.next_scalar()?, t.next_scalar()?].map(from_scalar);
        r.round(c, from_scalar(t.sample()))?;
    }
    let (opening, upper) =
        gkr::verify_outputs(&mut t, &r, active_weight(&r.point, ctx.active()), true)?;
    let (point, slices) = packing::verify(&mut t, &ctx, &opening)?;
    let mut a = ctx.accumulate(
        &uppers,
        &r.point,
        upper,
        std::array::from_fn(|_| from_scalar(t.sample())),
    );
    let b = Builder::new(Mode::Verify);
    let mut claims = Claims {
        bands: &ctx.bands,
        q: &[],
        pending: Vec::new(),
        scratch: Vec::new(),
        points: Vec::new(),
    };
    p.synthesize(&b, &mut Session::Read(&mut t, &mut a, &mut claims))?;
    ensure!(b.finish()?.size == size, "different verifier layout");
    let mut points = claims.points;
    points.extend(read_claim(&mut t, &ctx, a)?);
    let (target, weight) = verifier::ring_switch(point, &slices, &mut t);
    let mix = t.sample();
    let target = batch_claims(
        mix,
        target,
        points.iter().map(|p| to_scalar(&p.value())).chain([ood]),
    );
    let prefix = stack_shape(size.calls).mu;
    let basis = move |x: &[verifier::E]| {
        let place = |offset: usize, n: usize| {
            x[n..]
                .iter()
                .enumerate()
                .fold(verifier::E::ONE, |v, (i, &bit)| {
                    v * if (offset >> (i + n)) & 1 == 1 {
                        bit
                    } else {
                        verifier::E::ONE + bit
                    }
                })
        };
        let ring = weight(&x[..prefix]) * place(ctx.top, prefix);
        let terms = points.iter().map(
            |pcs::StackClaim::Point {
                 offset, low_point, ..
             }| {
                let p = low_point.iter().map(to_scalar).collect::<Vec<_>>();
                verifier::eq_eval(&p, &x[..p.len()]) * place(*offset, p.len())
            },
        );
        batch_claims(mix, ring, terms.chain([verifier::eq_eval(&z, x)]))
    };
    verify_opening(
        Opening {
            transcript: t,
            shape: ctx.shape,
            root,
            target,
            basis,
        },
        v5::RATE,
    )
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn fused_linear_matches_dense_transcript_and_both_openings() -> Result<()> {
        let state = || ProverState::new(Digest([13; 32]).words(), Digest([37; 32]).words());
        for (n, present) in [(64usize, 0), (1024, 1024), (32768, 20481)] {
            let mut size = Size {
                calls: 1,
                words: n,
                ..Default::default()
            };
            if n > 1024 {
                size.groups[0].rows = 64;
                size.groups[0].words = 8192;
            }
            let ctx = Layout::new(size)?;
            let offsets = [ctx.top, ctx.top + ctx.start];
            let q: Vec<_> = (0..offsets[1] + present)
                .map(|i| F64((i as u64 + 7).wrapping_mul(0x9e3779b97f4a7c15)))
                .collect();
            let weights: Vec<_> = (0..2 * n as u64)
                .map(|i| F::new(1 + i, 19 * i, i * i + 11))
                .collect();

            // Lift the two complete lanes into extension values, including
            // the implicit zeros, and materialize every high-bit-first fold.
            let mut rows = [0, 1].map(|lane| {
                (0..n)
                    .map(|i| {
                        let v = q.get(offsets[lane] + i).copied().unwrap_or_default();
                        (weights[lane * n + i], F::new(v.0, 0, 0))
                    })
                    .collect::<Vec<_>>()
            });
            let target = rows.iter().flatten().map(|&(w, v)| w * v).sum();
            let (mut dense, mut fused) = (state(), state());
            let mut point = Vec::new();
            while rows[0].len() > 1 {
                let width = rows[0].len() / 2;
                let (mut s, mut c) = (F::ZERO, F::ZERO);
                for row in &rows {
                    for i in 0..width {
                        let ((x, v), (y, u)) = (row[i], row[i + width]);
                        s += x * v;
                        c += (x + y) * (v + u);
                    }
                }
                dense.add_scalars(&[s, c]);
                let t = dense.sample();
                point.push(t);
                for row in &mut rows {
                    for i in 0..width {
                        let ((x, v), (y, u)) = (row[i], row[i + width]);
                        row[i] = (x + t * (x + y), v + t * (v + u));
                    }
                    row.truncate(width);
                }
            }
            point.reverse();
            dense.add_scalars(&[rows[0][0].1, rows[1][0].1]);
            let expected = [0, 1].map(|lane| pcs::StackClaim::Point {
                offset: offsets[lane],
                low_point: point.clone(),
                value: rows[lane][0].1,
            });
            let a = Accum {
                hash: 0,
                start: n,
                weights,
                target,
            };
            assert_eq!(dot_claim(&mut fused, &q, &ctx, a)?, expected);
            assert_eq!(fused.into_proof(), dense.into_proof(), "lane length {n}");
        }
        Ok(())
    }

    #[test]
    fn parallel_layer_replays_every_serial_message_and_terminal() {
        let state = || ProverState::new(Digest([11; 32]).words(), Digest([29; 32]).words());
        for log in [0, 14, 15, 16, 17] {
            let mut rows: Vec<_> = (0u64..1 << log)
                .map(|i| Triple {
                    x: F::new(i + 1, i * i, 11 + i),
                    y: F::new(i << 20, 29 + i, 333),
                    z: F::new(7, i * i + 11, i * 5),
                })
                .collect();
            let mut expected = rows.clone();
            let (mut serial, mut parallel) = (state(), state());
            assert_eq!(
                top_layer(&mut parallel, &mut rows),
                gkr::prove_layer::<1>(&mut serial, &mut expected)
            );
            assert_eq!(rows.len(), 1);
            let Triple { x, y, z } = rows[0];
            assert_eq!([x, y, z], [expected[0].x, expected[0].y, expected[0].z]);
            assert_eq!(parallel.into_proof(), serial.into_proof());
        }
    }

    #[test]
    fn direct_witness_matches_zeroed_stack_at_every_word() -> Result<()> {
        let mut shifted_top = false;
        let mut reused_tail = false;
        for (n, count, groups) in [
            (1, 0, [(0, 0), (0, 0)]),
            (9, 129, [(3, 1031), (6, 1283)]),
            (33, 20001, [(63, 8193), (5, 1025)]),
            (2049, 147019, [(2, 4096), (9, 723)]),
        ] {
            let mut size = Size {
                calls: n,
                words: count,
                ..Default::default()
            };
            let mut blocks: Vec<Vec<Vec<F64>>> = Vec::new();
            for (i, (rows, width)) in groups.into_iter().enumerate() {
                size.groups[i].rows = rows;
                size.groups[i].words = width;
                if rows != 0 {
                    blocks.push(
                        (0..rows)
                            .map(|r| {
                                (0..width)
                                    .map(|j| F64((((i + 1) << 24) + (r << 16) + j + 1) as u64))
                                    .collect()
                            })
                            .collect(),
                    );
                }
            }
            let ctx = Layout::new(size)?;
            shifted_top |= ctx.top != 0;
            let stride = ctx.groups() << ctx.block_log();
            let mut calls: Vec<Call> = (0..n)
                .map(|i| {
                    let input: [u32; 28] = std::array::from_fn(|j| (29 * i + j + 1) as u32);
                    let mut c = [0; 36];
                    c[..28].copy_from_slice(&input);
                    c[28..].copy_from_slice(&native_blake3::compress(&input));
                    c
                })
                .collect();
            let words: Vec<_> = (0..count).map(|i| F64(i as u64 + 1)).collect();

            // Reference implementation: clear the whole buffer, then copy
            // from a separately checked hash stack and each active row.
            let mut expected = vec![F64::ZERO; ctx.shape.committed_len()];
            let stack = witness_with(n, stride, |i| &calls[i])?;
            expected[ctx.top..][..stack.len()].copy_from_slice(&stack);
            expected[ctx.top + ctx.start..][..count].copy_from_slice(&words);
            for (i, rows) in blocks.iter().enumerate() {
                for &band in &ctx.bands[i] {
                    reused_tail |= band.offset > ctx.top && band.offset < ctx.top + 2 * ctx.start;
                    let end = (band.first + band.width).min(size.groups[i].words);
                    for (r, row) in rows.iter().enumerate() {
                        let src = &row[band.first..end];
                        expected[band.offset + r * band.width..][..src.len()].copy_from_slice(src);
                    }
                }
            }
            let actual = ctx.witness(&calls, &words, &mut blocks, None)?;
            assert_eq!(actual.len(), expected.len());
            assert_eq!(
                actual.iter().zip(&expected).position(|(a, b)| a != b),
                None,
                "first mismatched word with {n} calls"
            );
            calls[n - 1][28] ^= 1;
            assert!(ctx.witness(&calls, &words, &mut blocks, None).is_err());
        }
        assert!(shifted_top && reused_tail);
        Ok(())
    }

    #[test]
    fn full_fixture_uses_the_predicted_bands() -> Result<()> {
        let g = arith::Group {
            rows: 1024,
            words: 19564,
            ..Default::default()
        };
        let actual = Layout::new(Size {
            calls: 30194,
            words: 2003128,
            groups: [g; 2],
            ..Default::default()
        })?;
        let predicted = Staging::full_layout()?;
        assert_eq!(predicted.bands, actual.bands);
        assert_eq!(
            predicted.shape.committed_len(),
            actual.shape.committed_len()
        );
        // These concrete addresses are reduced by FullStaging.lean.
        for (layout, stride, top_end) in [
            (&predicted, 32768usize, 44040192usize),
            (&actual, 30720usize, 43946168usize),
        ] {
            assert_eq!(layout.top, 33554432);
            assert_eq!(layout.start, 8388608);
            assert_eq!(layout.top + layout.start + layout.size.words, top_end);
            assert_eq!(layout.groups() << layout.block_log(), stride);
            assert_eq!(layout.shape.committed_len(), 51380224);
            let bands = layout.bands.each_ref().map(|group| {
                group
                    .iter()
                    .map(|b| (b.first, b.width, b.offset))
                    .collect::<Vec<_>>()
            });
            assert_eq!(
                bands,
                [
                    vec![
                        (0, 16384, 0),
                        (16384, 2048, 44040192),
                        (18432, 1024, 48234496),
                        (19456, 128, 50331648)
                    ],
                    vec![
                        (0, 16384, 16777216),
                        (16384, 2048, 46137344),
                        (18432, 1024, 49283072),
                        (19456, 128, 50462720)
                    ],
                ]
            );
        }
        Ok(())
    }

    #[test]
    fn staged_bands_match_the_ordinary_stack_and_repack_on_mismatch() -> Result<()> {
        let mut c = [0u32; 36];
        c[24..28].copy_from_slice(&[0, 0, 64, 27]);
        let hash = native_blake3::compress(c[..28].try_into().unwrap());
        c[28..].copy_from_slice(&hash);
        for (rows, width, expected, direct) in [
            (32, 19564, 19564, true),
            (3, 19564, 20123, false),
            (3, 2053, 1216, false),
            (2, 65, 65, true),
        ] {
            let layout = |words| {
                let g = arith::Group {
                    rows,
                    words,
                    ..Default::default()
                };
                Layout::new(Size {
                    calls: 1,
                    words: 1,
                    groups: [g; 2],
                    ..Default::default()
                })
            };
            let ctx = layout(width)?;
            let mut blocks: Vec<Vec<Vec<F64>>> = (0..2)
                .map(|i| {
                    (0..rows)
                        .map(|r| {
                            (0..width)
                                .map(|k| F64(((i * rows + r) * width + k + 1) as u64))
                                .collect()
                        })
                        .collect()
                })
                .collect();
            let want = ctx.witness(&[c], &[F64(9)], &mut blocks, None)?;
            let mut stage = Staging::new(layout(expected)?);
            let ptr = stage.q.as_ptr();
            for (slots, row) in stage
                .rows()
                .into_iter()
                .flatten()
                .zip(blocks.iter_mut().flatten())
            {
                if slots.store(row) {
                    row.clear();
                }
            }
            let got = ctx.witness(&[c], &[F64(9)], &mut blocks, Some(stage))?;
            if direct {
                assert_eq!(ptr, got.as_ptr());
            }
            assert_eq!(got.len(), want.len());
            assert_eq!(got.iter().zip(&*want).position(|(a, b)| a != b), None);
        }
        Ok(())
    }

    #[test]
    fn every_signer_band_is_aligned_disjoint_and_covers_its_columns() -> Result<()> {
        let mut reused = false;
        for count in 1..=1024 {
            for other in [1, 17, 512, 1024] {
                let mut size = Size {
                    calls: 30194,
                    words: 1978558,
                    ..Default::default()
                };
                for (group, n) in size.groups.iter_mut().zip([count, other]) {
                    group.rows = n;
                    group.words = if n % 2 == 0 { 26023 } else { 25561 };
                }
                let ctx = Layout::new(size)?;
                let bound = ctx.shape.committed_len();
                assert_eq!(ctx.top % (ctx.start * 2), 0);
                assert!(ctx.top + (ctx.start * 2) <= 1 << ctx.shape.mu);
                let mut intervals = vec![(ctx.top, ctx.top + ctx.start + size.words)];
                for (i, bands) in ctx.bands.iter().enumerate() {
                    let g = size.groups[i];
                    let mut column = 0;
                    for &band in bands {
                        let len = band.span(g);
                        assert!(len.is_power_of_two());
                        assert_eq!(band.offset % len, 0);
                        assert_eq!(band.first, column);
                        assert_eq!(column % band.width, 0);
                        column += band.width;
                        intervals.push((band.offset, band.offset + len));
                        if band.offset > ctx.top && band.offset < ctx.top + (ctx.start * 2) {
                            reused = true;
                        }
                    }
                    assert!((g.words..=g.width()).contains(&column));
                }
                intervals.sort_unstable();
                assert!(intervals.windows(2).all(|w| w[0].1 <= w[1].0));
                assert!(intervals.last().unwrap().1 <= bound);
            }
        }
        assert!(reused);
        Ok(())
    }

    fn top_layer(ps: &mut ProverState, rows: &mut Vec<Triple>) -> Vec<F> {
        let src = arith::TopRows::dense(std::mem::take(rows));
        compact_top_layer(ps, rows, &src, |_| F::ONE)
    }

    #[test]
    fn top_selector_tensor_matches_dense_at_block_edges() {
        for log in [0usize, 1, 8, 9, 10, 13] {
            let point = (0..log)
                .map(|i| F::new(i as u64 + 9, 56, 73))
                .collect::<Vec<_>>();
            for p in [point, vec![F::ZERO; log], vec![F::ONE; log]] {
                let weight = top_weights(&p, 1 << log);
                for (i, w) in eq_table_serial(&p).into_iter().enumerate() {
                    assert_eq!(weight(i), w);
                }
            }
        }
    }

    #[test]
    fn compact_top_values_and_transcript_match_dense_gates() -> Result<()> {
        let state = || ProverState::new(Digest([73; 32]).words(), Digest([5; 32]).words());
        let mut scratch = Vec::new();
        for (n, equalities) in [(2051u64, false), (4099, true), (7, false), (1, true)] {
            let b = Builder::new(Mode::Witness);
            let mut dense = Vec::new();
            for i in 0..n {
                let x = b.word(i + 3);
                x.equal(b.num(i + 3));
                dense.push(Triple::default());
                if equalities {
                    continue;
                }
                let bit = b.bit(i % 2 != 0).value();
                dense.push(Triple {
                    x: bit,
                    y: bit,
                    z: bit,
                });
                let y = b.word(13 * i + 9);
                for x in [x, b.element(F::new(i + 1, i + 2, i + 3))] {
                    let z = x * y;
                    dense.push(Triple {
                        x: x.value(),
                        y: y.value(),
                        z: z.value(),
                    });
                }
            }
            let tape = b.take()?;
            assert_eq!(tape.gates.len(), dense.len());
            assert_eq!(tape.rows.only_equalities(), equalities);
            let (mut serial, mut candidate) = (state(), state());
            dense.resize(dense.len().next_power_of_two(), Triple::default());
            let log = dense.len().ilog2() as usize;
            let weights = eq_table_serial(&serial.sample_vec(log));
            let selector = candidate.sample_vec(log);
            for (i, (row, w)) in dense.iter_mut().zip(weights).enumerate() {
                row.x *= w;
                row.z *= w;
                assert_eq!(tape.rows.weighted(i, || w), *row);
            }
            let expected = gkr::prove_layer::<1>(&mut serial, &mut dense);
            let point = compact_top_layer(
                &mut candidate,
                &mut scratch,
                &tape.rows,
                top_weights(&selector, tape.rows.len()),
            );
            assert_eq!(point, expected);
            assert_eq!(scratch, dense);
            assert_eq!(candidate.into_proof(), serial.into_proof());
        }
        let b = Builder::new(Mode::Witness);
        b.word(7).equal(b.num(8));
        assert!(b.take().is_err());
        Ok(())
    }

    #[test]
    fn implicit_padding_matches_a_dense_serial_layer() {
        let state = || ProverState::new(Digest([73; 32]).words(), Digest([5; 32]).words());
        for n in [0, 1, 3, 4095, 4096, 4097, 8194, 16385, 32767, 65539] {
            let mut rows: Vec<_> = (0..n)
                .map(|i: u64| Triple {
                    x: F::new(i, i * 43, 999),
                    y: F::new(1 << (i % 64), 5, i + 11),
                    z: F::new(i + 7, 1, i * i + 97),
                })
                .collect();
            let mut expected = rows.clone();
            expected.resize(rows.len().next_power_of_two(), Triple::default());
            let (mut serial, mut parallel) = (state(), state());
            let log = expected.len().ilog2() as usize;
            let dense = eq_table_serial(&serial.sample_vec(log));
            let selector = parallel.sample_vec(log);
            for (g, &w) in expected.iter_mut().zip(&dense) {
                g.x *= w;
                g.z *= w;
            }
            let src = arith::TopRows::dense(std::mem::take(&mut rows));
            assert_eq!(
                compact_top_layer(
                    &mut parallel,
                    &mut rows,
                    &src,
                    top_weights(&selector, src.len())
                ),
                gkr::prove_layer::<1>(&mut serial, &mut expected),
                "point for {n} gates",
            );
            assert_eq!(rows.len(), 1);
            let Triple { x, y, z } = rows[0];
            assert_eq!([x, y, z], [expected[0].x, expected[0].y, expected[0].z]);
            assert_eq!(parallel.into_proof(), serial.into_proof(), "{n} gates");
        }
    }
}
