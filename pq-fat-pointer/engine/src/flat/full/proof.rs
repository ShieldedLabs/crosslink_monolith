//! One WHIR commitment. Its prefix holds the packed compression rows,
//! followed by the arithmetic witness. All segments and hash outputs are
//! constrained before requesting the single stacked opening.
use super::arith::{Accum, Data, Mode, Size};
use super::*;
use primitives::field::F192Unreduced as Acc;

pub(super) trait Program {
    /// The verifier evaluates this with absent advice. Public data alone
    /// determines every loop bound, branch and allocated coordinate.
    fn synthesize(&self, b: &Builder, s: &mut Session<'_, '_>) -> Result<()>;
}

pub(super) enum Session<'a, 't> {
    Prepare,
    Write(&'a mut ProverState, &'a mut Accum),
    Read(&'a mut Transcript<'t>, &'a mut Accum),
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
            Self::Write(ps, out) => {
                let rho = eq_table_serial(&ps.sample_vec(log));
                let mut rows = std::mem::take(&mut tape.rows);
                for (g, &w) in rows.iter_mut().zip(&rho) {
                    g.x *= w;
                    g.z *= w;
                }
                rows.resize(n, Triple::default());
                let point = gkr::prove_layer::<1>(ps, &mut rows);
                let Triple { x, y, z } = rows[0];
                ps.add_scalars(&[x, y, z]);
                (rho, point, [x, y, z], ps.sample(), ps.sample(), out)
            }
            Self::Read(t, out) => {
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
    let b = Builder::new(mode);
    p.synthesize(&b, &mut Session::Prepare)?;
    b.finish()
}

struct Layout {
    size: Size,
    shape: StackShape,
    start: usize,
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
        let start = 1usize << stack_shape(size.calls).mu;
        let words = start + size.words;
        let mu = words.next_power_of_two().ilog2() as usize;
        ensure!(mu <= verifier::MAX_STACKED_LOG, "stack limit");
        let n_lanes = words.div_ceil(1 << (mu - verifier::INITIAL_FOLDING_FACTOR));
        Ok(Self {
            size,
            shape: StackShape { mu, n_lanes },
            start,
        })
    }

    fn accumulate(&self, offsets: &[usize], point: &[F], upper: [F; 4], delta: [F; 4]) -> Accum {
        let mut weights = vec![F::ZERO; self.start + self.size.words];
        for (&index, w) in offsets.iter().zip(eq_table_serial(point)) {
            for j in 0..4 {
                weights[self.start + index + j] += w * delta[j];
            }
        }
        Accum {
            start: self.start,
            weights,
            target: upper.into_iter().zip(delta).map(|(x, w)| x * w).sum(),
        }
    }
}

fn dot_claim(ps: &mut ProverState, q: &[F64], mu: usize, mut a: Accum) -> Result<pcs::StackClaim> {
    // Fold high bits first, including the virtual zero suffix. The initial
    // iteration reads base words directly. Following iterations use the
    // extension-valued half table.
    let mut width = 1usize << (mu - 1);
    let mut values = vec![F::ZERO; width];
    let mut point = Vec::with_capacity(mu);
    let mut target = a.target;
    while width != 0 {
        let first = point.is_empty();
        let (lo, hi) = a.weights.split_at_mut(width);
        let (s, c) = (0..width)
            .into_par_iter()
            .with_min_len(4096)
            .map(|i| {
                let x = lo[i];
                let y = hi.get(i).copied().unwrap_or_default();
                if first {
                    let v = q[i];
                    let u = q.get(width + i).copied().unwrap_or_default();
                    (x.mul_base_unreduced(v), (x + y).mul_base_unreduced(v + u))
                } else {
                    let v = values[i];
                    let u = values[width + i];
                    (x.mul_unreduced(v), (x + y).mul_unreduced(v + u))
                }
            })
            .reduce(|| (Acc::ZERO, Acc::ZERO), |(a, b), (c, d)| (a ^ c, b ^ d));
        let (s, c) = (s.reduce(), c.reduce());
        ps.add_scalars(&[s, c]);
        let t = ps.sample();
        target = s + t * (target + c + t * c);
        point.push(t);
        let (left, right) = values.split_at_mut(width);
        lo.par_iter_mut()
            .zip_eq(left)
            .enumerate()
            .with_min_len(4096)
            .for_each(|(i, (w, v))| {
                *w += t * (*w + hi.get(i).copied().unwrap_or_default());
                if first {
                    let x = q[i];
                    let y = q.get(width + i).copied().unwrap_or_default();
                    *v = F::new(x.0, 0, 0) + t.mul_base(x + y);
                } else {
                    *v += t * (*v + right[i]);
                }
            });
        a.weights.truncate(width);
        values.truncate(width);
        width /= 2;
    }
    ensure!(
        target == values[0] * a.weights[0],
        "inconsistent arithmetic witness"
    );
    ps.add_scalar(values[0]);
    point.reverse();
    Ok(pcs::StackClaim::Point {
        offset: 0,
        low_point: point,
        value: values[0],
    })
}

fn read_claim(
    t: &mut Transcript<'_>,
    mu: usize,
    a: Accum,
) -> Result<(Vec<verifier::E>, verifier::E)> {
    let (mut point, claim) = gkr::read_layer(t, mu, a.target)?;
    point.reverse();
    let value = t.next_scalar()?;
    let (lo, hi) = point.split_at(mu / 2);
    let low = eq_table_serial(lo);
    let high = eq_table_serial(hi);
    let eval: F = a
        .weights
        .par_chunks(low.len())
        .zip(&high)
        .map(|(slice, &w)| {
            let dot = slice
                .iter()
                .zip(&low)
                .fold(Acc::ZERO, |s, (&x, &y)| s ^ x.mul_unreduced(y));
            w * dot.reduce()
        })
        .sum();
    ensure!(eval * from_scalar(value) == claim, "invalid linear opening");
    Ok((point.iter().map(to_scalar).collect(), value))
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
    } = prepare(p, Mode::Witness)?;
    let ctx = Layout::new(size)?;
    let stride = ctx.groups() << ctx.block_log();
    let mut q = Vec::with_capacity(ctx.shape.committed_len());
    let stack = witness_with(ctx.active(), stride, |i| &calls[i])?;
    q.extend_from_slice(&stack);
    drop((stack, calls));
    q.resize(ctx.start, F64::ZERO);
    q.extend_from_slice(&words);
    drop(words);
    q.resize(ctx.shape.committed_len(), F64::ZERO);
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
    let strips = primitives::cast_slice::<_, [u64; 64]>(&q[..3 * stride * 64]);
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
            upper[j] += w.mul_base(q[ctx.start + i + j]);
        }
    }
    let opening = gkr::prove_outputs(
        &mut ps,
        &r,
        &reductions.folded,
        active_weight(&r.point, ctx.active()),
        Some(upper),
    );
    let (ring, _) = packing::prove(&mut ps, &ctx, &opening, &reductions);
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
    p.synthesize(&b, &mut Session::Write(&mut ps, &mut a))?;
    ensure!(b.finish()?.size == size, "different arithmetic layout");
    if low_memory() > 0 {
        allocator::release();
    }
    mark("arithmetic");
    let claim = dot_claim(&mut ps, &q, ctx.shape.mu, a)?;
    if low_memory() > 0 {
        allocator::release();
    }
    mark("linear");
    pcs::open(&mut ps, commitment, q, &[claim], &ring);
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
    p.synthesize(&b, &mut Session::Read(&mut t, &mut a))?;
    ensure!(b.finish()?.size == size, "different verifier layout");
    let claim = read_claim(&mut t, ctx.shape.mu, a)?;
    let (target, weight) = verifier::ring_switch(point, &slices, &mut t);
    let mix = t.sample();
    let target = batch_claims(mix, target, [claim.1, ood].into_iter());
    let prefix = ctx.start.ilog2() as usize;
    let basis = move |x: &[verifier::E]| {
        let (local, extra) = x.split_at(prefix);
        let ring = extra
            .iter()
            .fold(weight(local), |v, &bit| v * (verifier::E::ONE + bit));
        batch_claims(
            mix,
            ring,
            [verifier::eq_eval(&claim.0, x), verifier::eq_eval(&z, x)].into_iter(),
        )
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
