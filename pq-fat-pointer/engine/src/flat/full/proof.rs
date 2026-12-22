//! One WHIR commitment binds the top-level arithmetic witness with the
//! packed BLAKE3 rows and two aligned blocks of signer assignments. All
//! three are opened together, including the packed ring-switch claim.
use super::arith::{Accum, Data, Mode, Size};
use super::*;
use primitives::field::F192Unreduced as Acc;

pub(super) trait Program {
    /// The verifier evaluates this with absent advice. Public data alone
    /// determines every loop bound, branch and allocated coordinate.
    fn synthesize(&self, b: &Builder, s: &mut Session<'_, '_>) -> Result<()>;
    fn prepare(&self, mode: Mode) -> Result<Data> {
        let b = Builder::new(mode);
        self.synthesize(&b, &mut Session::Prepare)?;
        b.finish()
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
    pub tables: Vec<arith::Cache>,
}

pub(super) enum Session<'a, 't> {
    Prepare,
    Write(&'a mut ProverState, &'a mut Accum, &'a mut Claims<'t>),
    Read(&'a mut Transcript<'t>, &'a mut Accum, &'a mut Claims<'t>),
}

// The top segments have many more gates than a packed hash layer.
// Reduce adjacent pairs in disjoint buffers until the small serial tail.
// Field sums are exact, so the order of worker reductions is immaterial.
fn top_layer(ps: &mut ProverState, rows: &mut Vec<Triple>) -> Vec<F> {
    let mut point = Vec::new();
    let mut next = Vec::new();
    while rows.len() >= 1 << 15 {
        let (xy, delta, z) = rows
            .par_chunks_exact(2)
            .with_min_len(2048)
            .map(|p| {
                let (l, r) = (p[0], p[1]);
                (
                    l.x.mul_unreduced(l.y),
                    (l.x + r.x).mul_unreduced(l.y + r.y),
                    l.z,
                )
            })
            .reduce(
                || (Acc::ZERO, Acc::ZERO, F::ZERO),
                |(a, b, c), (d, e, f)| (a ^ d, b ^ e, c + f),
            );
        ps.add_scalars(&[xy.reduce() + z, delta.reduce()]);
        let t = ps.sample();
        point.push(t);
        rows.par_chunks_exact(2)
            .with_min_len(2048)
            .map(|p| {
                let (l, r) = (p[0], p[1]);
                let [x, y] = primitives::field::mul2([t; 2], [l.x + r.x, l.y + r.y]);
                Triple {
                    x: l.x + x,
                    y: l.y + y,
                    z: l.z + t * (l.z + r.z),
                }
            })
            .collect_into_vec(&mut next);
        std::mem::swap(rows, &mut next);
    }
    point.extend(gkr::prove_layer::<1>(ps, rows));
    point
}

impl Session<'_, '_> {
    /// Each segment proves a sum of selector[i] * (a[i]*b[i]+c[i]).
    /// The challenge mixing its three terminals and the challenge adding
    /// that claim to the earlier segments follow all three terminals.
    pub fn flush(&mut self, b: &Builder) -> Result<()> {
        let mut tape = b.take()?;
        if matches!(self, Self::Prepare) {
            return Ok(());
        }
        let n = tape.gates.len().next_power_of_two();
        let log = n.ilog2() as usize;
        let (rho, point, last, beta, mix, out) = match self {
            Self::Prepare => unreachable!(),
            Self::Write(ps, out, _) => {
                let rho = eq_table_serial(&ps.sample_vec(log));
                let mut rows = std::mem::take(&mut tape.rows);
                rows.par_iter_mut()
                    .zip(&rho)
                    .with_min_len(4096)
                    .for_each(|(g, &w)| {
                        g.x *= w;
                        g.z *= w;
                    });
                rows.resize(n, Triple::default());
                let point = top_layer(ps, &mut rows);
                let Triple { x, y, z } = rows[0];
                ps.add_scalars(&[x, y, z]);
                (rho, point, [x, y, z], ps.sample(), ps.sample(), out)
            }
            Self::Read(t, out, _) => {
                let rho = eq_table_serial(&samples(t, log));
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
                )
            }
        };
        let [x, y, z] = last;
        out.target += mix * (x + beta * (y + beta * z));
        tape.transpose(out, &rho, &eq_table_serial(&point), beta, mix);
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

    fn accumulate(&self, offsets: &[usize], point: &[F], upper: [F; 4], delta: [F; 4]) -> Accum {
        let start = (64 * self.size.calls)
            .max(self.size.words)
            .next_power_of_two();
        assert!(start <= self.start);
        let mut weights = vec![F::ZERO; 2 * start];
        for (&index, w) in offsets.iter().zip(eq_table_serial(point)) {
            for j in 0..4 {
                weights[start + index + j] += w * delta[j];
            }
        }
        Accum {
            start,
            weights,
            target: upper.into_iter().zip(delta).map(|(x, w)| x * w).sum(),
        }
    }
}

// The linear engine touches only the first 64 words per compression row
// and the arithmetic tail. Keep two lanes under one sumcheck. The ring
// opening still authenticates the three full BLAKE3 strips.
struct Lane<'a> {
    offset: usize,
    base: &'a [F64],
    weights: &'a mut [F],
    values: Vec<F>,
}

impl Lane<'_> {
    fn round(&self, width: usize, first: bool) -> (Acc, Acc) {
        let (lo, hi) = self.weights.split_at(width);
        (0..width)
            .into_par_iter()
            .with_min_len(4096)
            .map(|i| {
                let x = lo[i];
                let y = hi[i];
                if first {
                    let v = self.base.get(i).copied().unwrap_or_default();
                    let u = self.base.get(i + width).copied().unwrap_or_default();
                    (x.mul_base_unreduced(v), (x + y).mul_base_unreduced(v + u))
                } else {
                    let v = self.values[i];
                    let u = self.values[i + width];
                    (x.mul_unreduced(v), (x + y).mul_unreduced(v + u))
                }
            })
            .reduce(|| (Acc::ZERO, Acc::ZERO), |(a, b), (c, d)| (a ^ c, b ^ d))
    }

    fn fold(&mut self, width: usize, first: bool, t: F) {
        let (lo, hi) = self.weights.split_at_mut(width);
        let (left, right) = self.values.split_at_mut(width);
        lo.par_iter_mut()
            .zip_eq(left)
            .enumerate()
            .with_min_len(4096)
            .for_each(|(i, (w, v))| {
                *w += t * (*w + hi[i]);
                if first {
                    let x = self.base.get(i).copied().unwrap_or_default();
                    let y = self.base.get(i + width).copied().unwrap_or_default();
                    *v = F::new(x.0, 0, 0) + t.mul_base(x + y);
                } else {
                    *v += t * (*v + right[i]);
                }
            });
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
    let mut lanes = [head, tail].map(|weights| Lane {
        offset: ctx.top,
        base: &q[ctx.top..],
        weights,
        values: vec![F::ZERO; width],
    });
    lanes[1].offset += ctx.start;
    lanes[1].base = &q[lanes[1].offset..];
    let mut point = Vec::with_capacity(n.ilog2() as usize);
    let mut target = a.target;
    while width != 0 {
        let first = point.is_empty();
        let [left, right] = &mut lanes;
        let ((s1, c1), (s2, c2)) =
            rayon::join(|| left.round(width, first), || right.round(width, first));
        let (s, c) = ((s1 ^ s2).reduce(), (c1 ^ c2).reduce());
        ps.add_scalars(&[s, c]);
        let t = ps.sample();
        target = s + t * (target + c + t * c);
        point.push(t);
        rayon::join(
            || left.fold(width, first, t),
            || right.fold(width, first, t),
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
    let Data {
        size,
        calls,
        words,
        uppers,
        blocks,
        tables,
    } = prepare(p, Mode::Witness)?;
    let ctx = Layout::new(size)?;
    let stride = ctx.groups() << ctx.block_log();
    // The opener consumes a Words buffer. Allocate it once and clear it
    // in parallel so every gap and every inactive row stays zero.
    // SAFETY: par_chunks_mut partitions the entire output, including any
    // final partial chunk. Every chunk is initialized before returning.
    let mut q = unsafe {
        pcs::Words::filled(ctx.shape.committed_len(), |out| {
            out.par_chunks_mut(128 * 1024)
                .for_each(|chunk| chunk.fill(std::mem::MaybeUninit::new(F64::ZERO)));
        })
    };
    let stack = witness_with(ctx.active(), stride, |i| &calls[i])?;
    q[ctx.top..ctx.top + stack.len()].copy_from_slice(&stack);
    drop((stack, calls));
    q[ctx.top + ctx.start..][..size.words].copy_from_slice(&words);
    drop(words);
    for (i, rows) in blocks.into_iter().enumerate() {
        let group = size.groups[i];
        ensure!(group.rows == rows.len(), "incomplete signer witness");
        for band in &ctx.bands[i] {
            let end = (band.first + band.width).min(group.words);
            q[band.offset..][..band.span(group)]
                .par_chunks_mut(band.width)
                .zip(rows.par_iter())
                .for_each(|(dst, row)| {
                    dst[..end - band.first].copy_from_slice(&row[band.first..end]);
                });
        }
    }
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
    let commitment = pcs::commit(&mut ps, &q, ctx.shape, v5::RATE);
    if low_memory() > 0 {
        allocator::release();
    }
    mark("commit");
    let mut workspace = Workspace::default();
    workspace.set_low_memory(low_memory());
    workspace.prepare(ctx.active());
    let strips = primitives::cast_slice::<_, [u64; 64]>(&q[ctx.top..][..3 * stride * 64]);
    let (r, reductions) = workspace.reduce_strips_at(
        strips,
        ctx.active(),
        ctx.block_log(),
        ctx.block_log(),
        |msg| {
            ps.add_scalars(msg);
            ps.sample()
        },
    )?;
    drop(workspace);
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
    let mut a = ctx.accumulate(
        &uppers,
        &r.point,
        upper,
        std::array::from_fn(|_| ps.sample()),
    );
    let b = Builder::new(Mode::Prove);
    let mut claims = Claims {
        bands: &ctx.bands,
        q: &q,
        tables,
        points: Vec::new(),
    };
    p.synthesize(&b, &mut Session::Write(&mut ps, &mut a, &mut claims))?;
    ensure!(b.finish()?.size == size, "different arithmetic layout");
    if low_memory() > 0 {
        allocator::release();
    }
    mark("arithmetic");
    let mut points = claims.points;
    points.extend(dot_claim(&mut ps, &q, &ctx, a)?);
    if low_memory() > 0 {
        allocator::release();
    }
    mark("linear");
    pcs::open_with_lanes(&mut ps, commitment, q, &points, &ring, None);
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
        tables: Vec::new(),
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
}
