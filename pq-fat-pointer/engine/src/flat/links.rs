//! Sumcheck for the dot product of the public wiring matrix and the
//! packed I/O words. Only the final random point touches WHIR.
use super::packing::packed_dot;
use super::*;
use primitives::field::{F192Unreduced as Acc, mul4};
use wiring::{CALLS, GroupedRow, IO, Row};

type Pair<const N: usize> = [[F; N]; 2];

#[cfg(test)]
const ZERO: GroupedRow = [[F::ZERO; wiring::GROUPS]; 2];

#[derive(Clone, Copy)]
enum Fold {
    TakeHigh,
    Add(F),
}

// a + t(a + b) = (1 + t)(a + q b). Carry the common factor in
// the messages, squared because both the weights and values fold.
// At t = 1 the exact result is b and no division is needed.
fn normalize(t: F, scale: &mut F) -> Fold {
    if t == F::ONE {
        Fold::TakeHigh
    } else {
        let u = F::ONE + t;
        *scale *= u.square();
        Fold::Add(t * u.inv())
    }
}

#[inline]
fn combine<const N: usize>(a: &mut Pair<N>, b: Option<&Pair<N>>, fold: Fold) {
    let Fold::Add(q) = fold else {
        *a = b.copied().unwrap_or([[F::ZERO; N]; 2]);
        return;
    };
    // Nothing to write for a zero-padded upper row.
    let Some(b) = b else { return };
    let (blocks, tail) = a.as_flattened_mut().as_chunks_mut::<4>();
    let (other, rest) = b.as_flattened().as_chunks::<4>();
    for (lo, hi) in blocks.iter_mut().zip(other) {
        let delta = mul4(*hi, [q; 4]);
        for (x, d) in lo.iter_mut().zip(delta) {
            *x += d;
        }
    }
    for (x, y) in tail.iter_mut().zip(rest) {
        *x += q * *y;
    }
}

#[inline]
fn dot_wide<const N: usize>([w, x]: &Pair<N>) -> Acc {
    let mut s = Acc::ZERO;
    for j in 0..N {
        s ^= w[j].mul_unreduced(x[j]);
    }
    s
}

#[inline]
fn coeff<const N: usize>(low: &Pair<N>, high: Option<&Pair<N>>) -> (F, F) {
    let [w, x] = low;
    let s = dot_wide(low).reduce();
    let Some([v, y]) = high else {
        // Both differences reduce to their low terms above the active rows.
        return (s, s);
    };
    let mut d = Acc::ZERO;
    for j in 0..N {
        d ^= (w[j] + v[j]).mul_unreduced(x[j] + y[j]);
    }
    (s, d.reduce())
}

fn add((a, b): (F, F), (x, y): (F, F)) -> (F, F) {
    (a + x, b + y)
}

fn round(ps: &mut ProverState, (a, c): (F, F), scale: F, point: &mut Vec<F>) -> F {
    ps.add_scalars(&[scale * a, scale * c]);
    let t = ps.sample();
    point.push(t);
    t
}

pub(super) fn prove(
    ps: &mut ProverState,
    ctx: &Instance,
    rows: &[[u64; 64]],
    scratch: &mut [u64],
) -> Vec<F> {
    let log = ctx.log();
    let rand = primitives::multilinear::eq_table(&ps.sample_vec(log));
    let columns: Row = ps.sample_vec(IO).try_into().unwrap();
    // Store only active rows. Each contains nine weights followed by
    // nine values. The high half can be shorter on the first pass.
    // One signature leaves part of the low half unused as well, and
    // prove_dot reads that half whole.
    let width = 1 << (log - 1);
    let words = ctx.active().max(width) * (size_of::<GroupedRow>() / size_of::<u64>());
    let mut local;
    let table: &mut [GroupedRow] = if let Some(buf) = scratch.get_mut(..words) {
        primitives::cast_slice_mut(buf)
    } else {
        local = zeroed_words(words);
        primitives::cast_slice_mut(&mut local)
    };
    table[ctx.active()..].fill([[F::ZERO; wiring::GROUPS]; 2]);
    // A low row without a high partner contributes the same dot product
    // to both coefficients. Accumulate these rows while they are hot.
    let high = table.len() - width;
    let unpaired = table
        .par_chunks_exact_mut(CALLS)
        .zip_eq(&ctx.paths)
        .enumerate()
        .map(|(i, (part, p))| {
            let start = i * CALLS;
            wiring::group(part, &rand[start..], &columns, ctx.key, p, &rows[start..]);
            // Intersect this signature's rows with [high, width).
            let local = |i: usize| i.saturating_sub(start).min(CALLS);
            part[local(high)..local(width)]
                .iter()
                .fold(Acc::ZERO, |sum, row| sum ^ dot_wide(row))
        })
        .reduce(|| Acc::ZERO, |a, b| a ^ b)
        .reduce();
    drop(rand);
    prove_dot(ps, log, table, Some(unpaired))
}

/// Sumcheck over call rows. Both circuits commit the same I/O layout,
/// though signature wiring groups columns with identical coefficients.
/// The caller may supply the sum for low rows with implicit zero partners.
pub(super) fn prove_dot<const N: usize>(
    ps: &mut ProverState,
    log: usize,
    table: &mut [Pair<N>],
    unpaired: Option<F>,
) -> Vec<F> {
    let mut point = Vec::with_capacity(log);
    let mut width = 1 << (log - 1);
    let (lo, hi) = table.split_at(width);
    let lo = if unpaired.is_some() {
        &lo[..hi.len()]
    } else {
        lo
    };
    let mut sums = lo
        .par_iter()
        .enumerate()
        .with_min_len(64)
        .map(|(i, a)| coeff(a, hi.get(i)))
        .reduce(|| (F::ZERO, F::ZERO), add);
    if let Some(s) = unpaired {
        sums = add(sums, (s, s));
    }
    let mut active = table.len();
    let mut scale = F::ONE;
    while width > 1 {
        let t = round(ps, sums, scale, &mut point);
        let fold = normalize(t, &mut scale);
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
                combine(a, hi.get(i), fold);
                combine(b, hi.get(i + width / 2), fold);
                coeff(a, Some(b))
            })
            .reduce(|| (F::ZERO, F::ZERO), add);
        active = width;
        width /= 2;
    }
    round(ps, sums, scale, &mut point);
    point.reverse();
    point
}

#[cfg(test)]
fn dot(a: &[F], b: &[F]) -> F {
    a.iter().zip(b).map(|(&x, &y)| x * y).sum()
}

pub fn verify(t: &mut Transcript<'_>, ctx: &Instance) -> Result<(Vec<F>, F)> {
    let log = ctx.log();
    let rand = samples(t, log);
    let columns: Row = samples(t, IO).try_into().unwrap();
    verify_dot(t, log, |point| {
        wiring::evaluate_with(
            &ctx.paths,
            &rand,
            point,
            &columns,
            ctx.key,
            crate::checked_eq::eq_table_checked,
        )
    })
}

type LinkRound = (F, F, F);

fn read_rounds(t: &mut Transcript<'_>, log: usize) -> Result<Vec<LinkRound>> {
    let mut rounds = Vec::with_capacity(log);
    while rounds.len() < log {
        let a = from_scalar(t.next_scalar()?);
        let c = from_scalar(t.next_scalar()?);
        let r = from_scalar(t.sample());
        rounds.push((a, c, r));
    }
    Ok(rounds)
}

fn reversed_point(rounds: &[LinkRound]) -> Vec<F> {
    let mut point = Vec::with_capacity(rounds.len());
    let mut remaining = rounds.len();
    while remaining != 0 {
        remaining -= 1;
        point.push(rounds[remaining].2);
    }
    point
}

fn fold_rounds(rounds: &[LinkRound], mut claim: F) -> F {
    let mut i = 0;
    while i < rounds.len() {
        let (a, c, r) = rounds[i];
        claim = a + r * (claim + c + r * c);
        i += 1;
    }
    claim
}

pub(super) fn verify_dot(
    t: &mut Transcript<'_>,
    log: usize,
    evaluate: impl FnOnce(&[F]) -> Result<(F, Row)>,
) -> Result<(Vec<F>, F)> {
    let rounds = read_rounds(t, log)?;
    let point = reversed_point(&rounds);
    let (claim, weights) = evaluate(&point)?;
    let claim = fold_rounds(&rounds, claim);
    let last = t.next_scalars(32)?;
    let checked = packed_dot(&weights, &last[..IO], |x| from_scalar(*x));
    ensure!(claim == checked, "packed wiring failed");
    let mut low = samples(t, 5);
    let eq = crate::checked_eq::eq_table_checked(&low);
    let value = packed_dot(&eq, &last, |x| from_scalar(*x));
    low.extend_from_slice(&[F::ZERO; 3]);
    low.extend_from_slice(&point);
    Ok((low, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_folds_include_zero_one_and_missing_rows() {
        let row = |x| -> GroupedRow {
            std::array::from_fn(|i| {
                std::array::from_fn(|j| F::new(x + i as u64, j as u64 + 1, x + j as u64))
            })
        };
        for challenge in [F::ZERO, F::ONE, F::new(7, 13, 3)] {
            for high in [None, Some(row(17))] {
                let mut low = row(2);
                let mut expected = low;
                let other = high.as_ref().unwrap_or(&ZERO);
                for (a, b) in expected
                    .as_flattened_mut()
                    .iter_mut()
                    .zip(other.as_flattened())
                {
                    *a += challenge * (*a + *b);
                }
                let mut scale = F::ONE;
                combine(&mut low, high.as_ref(), normalize(challenge, &mut scale));
                assert_eq!(scale * coeff(&low, None).0, coeff(&expected, None).0);
                let multiplier = if challenge == F::ONE {
                    F::ONE
                } else {
                    F::ONE + challenge
                };
                for (a, b) in low.as_flattened().iter().zip(expected.as_flattened()) {
                    assert_eq!(multiplier * *a, *b);
                }
            }
        }
    }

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
            let batch = pq_statement::compact::fixture_pair();
        let (statement, prefix, _) = v5::witness(&batch)?;
        let (mut ctx, _) = v5::parse(&statement, &prefix)?;
        let paths = ctx.paths.clone();
        // Repeating two schedules exercises arbitrary partial halves and
        // both allocation paths without proving any additional signatures.
        for n in [1, 2, 3, 7, 8, 11, 14, 15, 31, 192] {
            ctx.paths = paths.iter().copied().cycle().take(n).collect();
            let rows: Vec<[u64; 64]> = (0..ctx.active())
                .map(|i| {
                    std::array::from_fn(|j| {
                        ((64 * i + j) as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                    })
                })
                .collect();
            let init = || ProverState::new(v5::iv().words(), ctx.seed.words());
            let mut expected = init();
            let point = dense(&mut expected, &ctx, &rows);
            let transcript = expected.into_proof();
            let len = ctx.active().max(1 << (ctx.log() - 1));
            let words = len * (size_of::<GroupedRow>() / size_of::<u64>());
            let mut dirty = vec![u64::MAX; words + 1];
            for scratch in [&mut [][..], &mut dirty[..]] {
                let mut actual = init();
                assert_eq!(prove(&mut actual, &ctx, &rows, scratch), point);
                assert_eq!(actual.into_proof(), transcript);
            }
            assert_eq!(dirty[words], u64::MAX);
        }
        assert!(ctx.active() * size_of::<GroupedRow>() >= ZEROED_BYTES);
        Ok(())
    }
}
