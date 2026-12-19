//! Sumcheck for the dot product of the public wiring matrix and the
//! packed I/O words. Only the final random point touches WHIR.
use super::*;
use primitives::field::{F64, F192Unreduced as Acc, mul4};
use wiring::{CALLS, IO, Row};

// Combine 18 columns in groups of four where the CPU supports it.
#[inline]
fn combine(a: &mut Row, b: &Row, t: F) {
    let (blocks, tail) = a.as_chunks_mut::<4>();
    let (other, rest) = b.as_chunks::<4>();
    for (lo, hi) in blocks.iter_mut().zip(other) {
        let delta = mul4(std::array::from_fn(|j| lo[j] + hi[j]), [t; 4]);
        for (x, d) in lo.iter_mut().zip(delta) {
            *x += d;
        }
    }
    for (x, y) in tail.iter_mut().zip(rest) {
        *x += t * (*x + *y);
    }
}

#[inline]
fn coeff(a: &Row, b: &Row, x: &Row, y: &Row) -> (F, F) {
    // Addition in the binary field commutes with polynomial reduction.
    // Reduce once per accumulated coefficient instead of once per word.
    let mut s = Acc::ZERO;
    let mut d = Acc::ZERO;
    for j in 0..IO {
        s ^= a[j].mul_unreduced(x[j]);
        d ^= (a[j] + b[j]).mul_unreduced(x[j] + y[j]);
    }
    (s.reduce(), d.reduce())
}
fn add((a, b): (F, F), (x, y): (F, F)) -> (F, F) {
    (a + x, b + y)
}
fn round(ps: &mut ProverState, (a, c): (F, F), point: &mut Vec<F>) -> F {
    ps.add_scalars(&[a, c]);
    let t = ps.sample();
    point.push(t);
    t
}

pub fn prove(ps: &mut ProverState, ctx: &Instance, rows: &[[u64; 64]]) -> pcs::StackClaim {
    let log = ctx.log();
    let rand = eq_table_serial(&ps.sample_vec(log));
    let columns: Row = ps.sample_vec(IO).try_into().unwrap();
    let mut weights = vec![[F::ZERO; IO]; ctx.active()];
    weights
        .par_chunks_mut(CALLS)
        .zip(&ctx.paths)
        .enumerate()
        .for_each(|(i, (part, p))| {
            wiring::build(part, &rand[i * CALLS..], &columns, ctx.key, p);
        });
    let mut point = Vec::new();
    let mut width = 1 << (log - 1);
    let (lo, hi) = weights.split_at_mut(width);
    // Padding contributes zero to both polynomials. After the high
    // weights end, the two products coincide on every remaining row.
    let first = lo
        .par_iter()
        .enumerate()
        .with_min_len(64)
        .map(|(i, a)| {
            let mut s = Acc::ZERO;
            for j in 0..IO {
                s ^= a[j].mul_base_unreduced(F64(rows[i][j]));
            }
            let s = s.reduce();
            let Some(b) = hi.get(i) else {
                return (s, s);
            };
            let y = &rows[i + width];
            let mut c = Acc::ZERO;
            for j in 0..IO {
                c ^= (a[j] + b[j]).mul_base_unreduced(F64(rows[i][j] ^ y[j]));
            }
            (s, c.reduce())
        })
        .reduce(|| (F::ZERO, F::ZERO), add);
    let t = round(ps, first, &mut point);
    let mut vals: Vec<Row> = lo
        .par_iter_mut()
        .enumerate()
        .with_min_len(64)
        .map(|(i, a)| {
            combine(a, hi.get(i).unwrap_or(&[F::ZERO; IO]), t);
            let y = rows.get(i + width).unwrap_or(&[0; 64]);
            std::array::from_fn(|j| F::new(rows[i][j], 0, 0) + t.mul_base(F64(rows[i][j] ^ y[j])))
        })
        .collect();
    while width > 1 {
        let (a, b) = weights[..width].split_at_mut(width / 2);
        let (x, y) = vals[..width].split_at_mut(width / 2);
        width /= 2;
        // Keep late rounds local. Small tasks cost more to distribute
        // across worker queues than the remaining field operations.
        let sums = (0..width)
            .into_par_iter()
            .with_min_len(64)
            .map(|i| coeff(&a[i], &b[i], &x[i], &y[i]))
            .reduce(|| (F::ZERO, F::ZERO), add);
        let t = round(ps, sums, &mut point);
        a.par_iter_mut()
            .zip(x)
            .enumerate()
            .with_min_len(64)
            .for_each(|(i, (w, v))| {
                combine(w, &b[i], t);
                combine(v, &y[i], t);
            });
    }
    point.reverse();
    // Pad the 18-word query to a 32-word subcube. Include the 14 real
    // carry words there before sampling the final five coordinates.
    let eq = eq_table_serial(&point);
    let mut last = [F::ZERO; 32];
    last[..IO].copy_from_slice(&vals[0]);
    let tail = rows
        .par_iter()
        .zip(&eq)
        .with_min_len(64)
        .fold(
            || [F::ZERO; 32 - IO],
            |mut v, (r, &e)| {
                for j in IO..32 {
                    v[j - IO] += e.mul_base(F64(r[j]));
                }
                v
            },
        )
        .reduce(
            || [F::ZERO; 32 - IO],
            |a, b| std::array::from_fn(|i| a[i] + b[i]),
        );
    last[IO..].copy_from_slice(&tail);
    ps.add_scalars(&last);
    let mut low = ps.sample_vec(5);
    let value = dot(&eq_table_serial(&low), &last);
    low.resize(8, F::ZERO);
    low.extend(point);
    pcs::StackClaim::Point {
        offset: 0,
        low_point: low,
        value,
    }
}

fn dot(a: &[F], b: &[F]) -> F {
    a.iter().zip(b).map(|(&x, &y)| x * y).sum()
}

pub fn verify(t: &mut Transcript<'_>, ctx: &Instance) -> Result<(Vec<F>, F)> {
    let log = ctx.log();
    let rand = samples(t, log);
    let columns: Row = samples(t, IO).try_into().unwrap();
    let mut rounds = Vec::new();
    for _ in 0..log {
        rounds.push((
            from_scalar(t.next_scalar()?),
            from_scalar(t.next_scalar()?),
            from_scalar(t.sample()),
        ));
    }
    let point: Vec<_> = rounds.iter().rev().map(|r| r.2).collect();
    let (constant, w) = wiring::evaluate(&ctx.paths, &rand, &point, &columns, ctx.key)?;
    let claim = rounds
        .into_iter()
        .fold(constant, |s, (a, c, t)| a + t * (s + c + t * c));
    let last: Vec<_> = t.next_scalars(32)?.into_iter().map(from_scalar).collect();
    ensure!(claim == dot(&w, &last[..IO]), "signature wiring failed");
    let mut low = samples(t, 5);
    let value = dot(&eq_table_serial(&low), &last);
    low.resize(8, F::ZERO);
    low.extend(point);
    Ok((low, value))
}
