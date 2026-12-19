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
// The challenge is fixed before folding. Each worker folds two rows
// and immediately consumes them for the next polynomial, saving a
// separate read of both full tables.
fn fold_and_coeff(
    weights: &mut [Row],
    values: &mut [Row],
    fold: impl Fn(usize, &mut Row, &mut Row) + Sync,
) -> (F, F) {
    let half = weights.len() / 2;
    let (a, b) = weights.split_at_mut(half);
    let (x, y) = values.split_at_mut(half);
    a.par_iter_mut()
        .zip_eq(b)
        .zip_eq(x)
        .zip_eq(y)
        .enumerate()
        .with_min_len(32)
        .map(|(i, (((a, b), x), y))| {
            fold(i, a, x);
            fold(i + half, b, y);
            coeff(a, b, x, y)
        })
        .reduce(|| (F::ZERO, F::ZERO), add)
}

fn round(ps: &mut ProverState, (a, c): (F, F), point: &mut Vec<F>) -> F {
    ps.add_scalars(&[a, c]);
    let t = ps.sample();
    point.push(t);
    t
}

fn wiring_point(ps: &mut ProverState, ctx: &Instance, rows: &[[u64; 64]]) -> (Vec<F>, Row) {
    let log = ctx.log();
    let rand = primitives::multilinear::eq_table(&ps.sample_vec(log));
    let columns: Row = ps.sample_vec(IO).try_into().unwrap();
    let len = 1 << log;
    // A row is an array of F192s, each represented by three u64 limbs.
    // Only one backing buffer is allocated. It dies with the final fold.
    let (mut small, mut words);
    let weights: &mut [Row] = if len * size_of::<Row>() < ZEROED_BYTES {
        small = vec![[F::ZERO; IO]; len];
        &mut small
    } else {
        words = vec![0u64; len * (size_of::<Row>() / size_of::<u64>())];
        primitives::cast_slice_mut(&mut words)
    };
    weights[..ctx.active()]
        .par_chunks_exact_mut(CALLS)
        .zip_eq(&ctx.paths)
        .enumerate()
        .for_each(|(i, (part, p))| {
            wiring::build(part, &rand[i * CALLS..], &columns, ctx.key, p);
        });
    drop(rand);
    let mut point = Vec::with_capacity(log);
    let mut width = 1 << (log - 1);
    let (lo, hi) = weights.split_at_mut(width);
    let active_hi = &hi[..ctx.active() - width];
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
            let Some(b) = active_hi.get(i) else {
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
    // The high half can hold the I/O values once its weights have been folded.
    let vals = hi;
    let mut sums = fold_and_coeff(lo, vals, |i, a, x| {
        combine(a, x, t);
        let y = rows.get(i + width).unwrap_or(&[0; 64]);
        *x = std::array::from_fn(|j| F::new(rows[i][j], 0, 0) + t.mul_base(F64(rows[i][j] ^ y[j])));
    });
    while width > 2 {
        let t = round(ps, sums, &mut point);
        let (a, b) = lo[..width].split_at_mut(width / 2);
        let (x, y) = vals[..width].split_at_mut(width / 2);
        sums = fold_and_coeff(a, x, |i, w, v| {
            combine(w, &b[i], t);
            combine(v, &y[i], t);
        });
        width /= 2;
    }
    // Only the evaluation of the I/O table is needed after the last round.
    let t = round(ps, sums, &mut point);
    let (x, y) = vals.split_at_mut(1);
    combine(&mut x[0], &y[0], t);
    point.reverse();
    (point, vals[0])
}

pub fn prove(ps: &mut ProverState, ctx: &Instance, rows: &[[u64; 64]]) -> pcs::StackClaim {
    let (point, output) = wiring_point(ps, ctx, rows);
    // Pad the 18-word query to a 32-word subcube. Include the 14 real
    // carry words there before sampling the final five coordinates.
    let mut last = [F::ZERO; 32];
    last[..IO].copy_from_slice(&output);
    let eq = primitives::multilinear::eq_table(&point);
    let tail = rows[..ctx.active()]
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

#[test]
fn large_wiring_table_matches_direct_io_fold() -> Result<()> {
    crate::select_test_guest();
    let batch: Batch =
        bincode::deserialize(include_bytes!("../../../lean/tests/vectors/pair.batch"))?;
    let (statement, prefix, _) = prepare(&batch)?;
    let (mut ctx, _) = Instance::parse(&statement, &prefix)?;
    // Repeat an existing path to cross the 65,536-row boundary. These
    // synthetic rows exercise the fold only, without proving a vote.
    ctx.paths.resize(117, ctx.paths[0]);
    assert!((1 << ctx.log()) * size_of::<Row>() >= ZEROED_BYTES);
    let rows: Vec<[u64; 64]> = (0..ctx.active())
        .map(|i| std::array::from_fn(|j| ((64 * i + j) as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)))
        .collect();
    let mut ps = ProverState::new(domain(1).words(), ctx.seed.words());
    let (point, folded) = wiring_point(&mut ps, &ctx, &rows);
    let eq = eq_table_serial(&point);
    let mut expected = [F::ZERO; IO];
    for (row, weight) in rows.iter().zip(eq) {
        for j in 0..IO {
            expected[j] += weight.mul_base(F64(row[j]));
        }
    }
    assert_eq!(folded, expected);
    Ok(())
}

#[test]
fn fused_round_matches_separate_passes() {
    let t = F::new(23, 41, 97);
    for width in [2, 4, 64, 128, 1024] {
        let table = |offset: u64| -> Vec<Row> {
            (0..width)
                .map(|i| {
                    std::array::from_fn(|j| {
                        let n = (i * IO + j) as u64 + offset;
                        F::new(n, n * n, n.rotate_left(31))
                    })
                })
                .collect()
        };
        let mut weights = table(1);
        let mut values = table(17);
        values[width / 3..].fill([F::ZERO; IO]);
        let next = table(7);
        let mut expected = weights.clone();
        for i in 0..width {
            for j in 0..IO {
                expected[i][j] += t * (weights[i][j] + values[i][j]);
            }
        }
        // Reuse the high weights for values as soon as each row is folded.
        let actual = fold_and_coeff(&mut weights, &mut values, |i, w, v| {
            combine(w, v, t);
            *v = next[i];
        });
        let mid = width / 2;
        let sums = (0..mid)
            .map(|i| coeff(&expected[i], &expected[i + mid], &next[i], &next[i + mid]))
            .fold((F::ZERO, F::ZERO), add);
        assert_eq!(actual, sums);
        assert_eq!(weights, expected);
        assert_eq!(values, next);
    }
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
