//! Sumcheck for the dot product of the public wiring matrix and the
//! packed I/O words. Only the final random point touches WHIR.
use super::*;
use primitives::field::{F192Unreduced as Acc, mul4};
use wiring::{CALLS, GROUPS, GroupedRow, IO, Row};

const ZERO: GroupedRow = [[F::ZERO; GROUPS]; 2];

// Fold the weights and values together. Every column in a group
// uses the same challenge, including the zero-padded upper half.
#[inline]
fn combine(a: &mut GroupedRow, b: &GroupedRow, t: F) {
    let (blocks, tail) = a.as_flattened_mut().as_chunks_mut::<4>();
    let (other, rest) = b.as_flattened().as_chunks::<4>();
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
fn coeff([w, x]: &GroupedRow, high: Option<&GroupedRow>) -> (F, F) {
    let mut s = Acc::ZERO;
    for j in 0..GROUPS {
        s ^= w[j].mul_unreduced(x[j]);
    }
    let s = s.reduce();
    let Some([v, y]) = high else {
        // Both differences reduce to their low terms above the active rows.
        return (s, s);
    };
    let mut d = Acc::ZERO;
    for j in 0..GROUPS {
        d ^= (w[j] + v[j]).mul_unreduced(x[j] + y[j]);
    }
    (s, d.reduce())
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

pub(super) fn prove(ps: &mut ProverState, ctx: &Instance, rows: &[[u64; 64]]) -> Vec<F> {
    let log = ctx.log();
    let rand = primitives::multilinear::eq_table(&ps.sample_vec(log));
    let columns: Row = ps.sample_vec(IO).try_into().unwrap();
    // Store only active rows. Each contains nine weights followed by
    // nine values. The high half can be shorter on the first pass.
    let mut words = zeroed_words(ctx.active() * (size_of::<GroupedRow>() / size_of::<F64>()));
    let table: &mut [GroupedRow] = primitives::cast_slice_mut(&mut words);
    table
        .par_chunks_exact_mut(CALLS)
        .zip_eq(&ctx.paths)
        .enumerate()
        .for_each(|(i, (part, p))| {
            let start = i * CALLS;
            wiring::group(part, &rand[start..], &columns, ctx.key, p, &rows[start..]);
        });
    drop(rand);
    let mut point = Vec::with_capacity(log);
    let mut width = 1 << (log - 1);
    let (lo, hi) = table.split_at(width);
    let mut sums = lo
        .par_iter()
        .enumerate()
        .with_min_len(64)
        .map(|(i, a)| coeff(a, hi.get(i)))
        .reduce(|| (F::ZERO, F::ZERO), add);
    let mut active = table.len();
    while width > 1 {
        let t = round(ps, sums, &mut point);
        let (lo, hi) = table[..active].split_at_mut(width);
        let (a, b) = lo.split_at_mut(width / 2);
        // Consume each pair for the next message as soon as both rows
        // are folded. No later challenge enters this computation.
        sums = a
            .par_iter_mut()
            .zip_eq(b)
            .enumerate()
            .with_min_len(32)
            .map(|(i, (a, b))| {
                combine(a, hi.get(i).unwrap_or(&ZERO), t);
                combine(b, hi.get(i + width / 2).unwrap_or(&ZERO), t);
                coeff(a, Some(b))
            })
            .reduce(|| (F::ZERO, F::ZERO), add);
        active = width;
        width /= 2;
    }
    round(ps, sums, &mut point);
    point.reverse();
    point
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

#[cfg(test)]
mod tests {
    use super::*;

    // Deliberately keep all 18 columns, the entire padding region,
    // and separate passes over both arrays. This also exercises values
    // at unassigned inputs, which must participate in difference terms.
    fn dense(ps: &mut ProverState, ctx: &Instance, rows: &[[u64; 64]]) -> Vec<F> {
        let rand = eq_table_serial(&ps.sample_vec(ctx.log()));
        let columns: Row = ps.sample_vec(IO).try_into().unwrap();
        let mut w = vec![[F::ZERO; IO]; rand.len()];
        let mut x = w.clone();
        for (i, path) in ctx.paths.iter().enumerate() {
            let start = i * CALLS;
            wiring::build(
                &mut w[start..][..CALLS],
                &rand[start..],
                &columns,
                ctx.key,
                path,
            );
        }
        for (dst, row) in x.iter_mut().zip(rows) {
            *dst = std::array::from_fn(|j| F::from(F64(row[j])));
        }
        let mut point = Vec::new();
        let mut width = rand.len();
        while width > 1 {
            width /= 2;
            let mut a = F::ZERO;
            let mut c = F::ZERO;
            for i in 0..width {
                a += dot(&w[i], &x[i]);
                for j in 0..IO {
                    c += (w[i][j] + w[i + width][j]) * (x[i][j] + x[i + width][j]);
                }
            }
            ps.add_scalars(&[a, c]);
            let t = ps.sample();
            point.push(t);
            for table in [&mut w, &mut x] {
                let (lo, hi) = table.split_at_mut(width);
                for (a, &b) in lo.as_flattened_mut().iter_mut().zip(hi.as_flattened()) {
                    *a += t * (*a + b);
                }
            }
        }
        point.reverse();
        point
    }

    #[test]
    fn grouped_rounds_match_every_dense_message() -> Result<()> {
        crate::select_test_guest();
        let batch: Batch =
            bincode::deserialize(include_bytes!("../../../lean/tests/vectors/pair.batch"))?;
        let (statement, prefix, _) = prepare(&batch)?;
        let (mut ctx, _) = Instance::parse(&statement, &prefix)?;
        let paths = ctx.paths.clone();
        // Repeating two schedules exercises arbitrary partial halves and
        // both allocation paths without proving any additional signatures.
        for n in [1, 2, 3, 8, 11, 31, 152] {
            ctx.paths = paths.iter().copied().cycle().take(n).collect();
            let rows: Vec<[u64; 64]> = (0..ctx.active())
                .map(|i| {
                    std::array::from_fn(|j| {
                        ((64 * i + j) as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                    })
                })
                .collect();
            let init = || ProverState::new(domain(1).words(), ctx.seed.words());
            let (mut actual, mut expected) = (init(), init());
            assert_eq!(
                prove(&mut actual, &ctx, &rows),
                dense(&mut expected, &ctx, &rows)
            );
            assert_eq!(actual.into_proof(), expected.into_proof());
        }
        assert!(ctx.active() * size_of::<GroupedRow>() >= ZEROED_BYTES);
        Ok(())
    }
}
