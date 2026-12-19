//! Reduce the virtual 256-word rows to one evaluation on the packed
//! witness. The low six word bits and low call bits are unchanged. The
//! remaining coordinates select a strip and a block within that strip.
use super::super::gkr::{prove_layer, read_layer};
use super::*;
use native_blake3::engine::Triple;

fn coefficients(ctx: &Instance, opening: &verifier::BlakeOpening) -> (Vec<F>, Vec<F>) {
    let point: Vec<F> = opening.point.iter().copied().map(from_scalar).collect();
    let mut low = point[..6].to_vec();
    low.extend(&point[8..8 + ctx.block_log()]);
    let words = eq_table_serial(&point[6..8]);
    let calls = eq_table_serial(&point[8 + ctx.block_log()..]);
    let mut coeff = vec![F::ZERO; 1 << ctx.high_log()];
    for i in 0..3 * ctx.groups() {
        coeff[i] = calls[i % ctx.groups()] * words[i / ctx.groups()];
    }
    (low, coeff)
}

type Lane = [F; 64];

pub(super) fn prove(
    ps: &mut ProverState,
    ctx: &Instance,
    opening: &verifier::BlakeOpening,
    rows: &engine::BlockRows,
) -> (pcs::RingSwitchOpen, Option<Vec<Lane>>) {
    let (mut low, coeff) = coefficients(ctx, opening);
    let lane_log = ctx.lane_log();
    let row_log = lane_log.unwrap_or_else(|| ctx.block_log());
    let subblocks = eq_table_serial(&low[6 + row_log..]);
    let per_block = subblocks.len();
    let lanes = rows.strip_slices(ctx.groups() * per_block, low.first_chunk().unwrap());
    let random = ps.sample_vec(64);
    let mut gates = vec![Triple::default(); coeff.len() * 64];
    for (i, group) in gates.as_chunks_mut::<64>().0.iter_mut().enumerate() {
        for (g, &a) in group.iter_mut().zip(&random) {
            g.x = a * coeff[i];
        }
        if i >= 3 * ctx.groups() {
            continue;
        }
        // Fold only the remaining call coordinates to recover the
        // original block evaluations before the next transcript step.
        for (lane, &w) in lanes[i * per_block..].iter().zip(&subblocks) {
            for (g, &bit) in group.iter_mut().zip(lane) {
                g.y += w * bit;
            }
        }
    }
    low.extend(prove_layer(ps, &mut gates, 64));
    let slices: Vec<_> = gates.iter().map(|g| g.y).collect();
    ps.add_scalars(&slices);
    let ring = pcs::RingSwitchOpen {
        offset: 0,
        claims: vec![pcs::RingSwitchClaim {
            suffix_point: low,
            s_hat_v: Some(slices),
        }],
    };
    (ring, lane_log.map(|_| lanes))
}

pub(super) fn verify(
    t: &mut Transcript<'_>,
    ctx: &Instance,
    opening: &verifier::BlakeOpening,
) -> Result<(Vec<verifier::E>, Vec<verifier::E>)> {
    let (mut low, coeff) = coefficients(ctx, opening);
    let random = samples(t, 64);
    let dot = |s: &[verifier::E]| -> F {
        random
            .iter()
            .zip(s)
            .map(|(&w, &b)| w * from_scalar(b))
            .sum()
    };
    let (point, claim) = read_layer(t, ctx.high_log(), dot(&opening.slices))?;
    let slices = t.next_scalars(64)?;
    let weight: F = coeff
        .iter()
        .zip(eq_table_serial(&point))
        .map(|(&a, b)| a * b)
        .sum();
    ensure!(
        claim == weight * dot(&slices),
        "incorrect packed BLAKE3 opening"
    );
    low.extend(point);
    Ok((low.iter().map(to_scalar).collect(), slices))
}

/// Only the first strip contributes to the transmitted block values.
/// The initial WHIR rounds also need the wiring query on the other
/// strips, because they combine lanes before evaluating the weights.
pub fn wire_values(rows: &[[u64; 64]], low: &[F], lane_log: Option<usize>) -> (Vec<F>, Vec<F>) {
    use primitives::field::{F192Unreduced as Acc, Weights8, dot_base};

    assert_eq!(low[5], F::ZERO);
    let boundary = lane_log.map_or(low.len(), |bits| bits + 6);
    assert!(rows.len().is_multiple_of(3 << (low.len() - 6)));
    let stride = rows.len() / 3;
    let data = if lane_log.is_some() {
        rows
    } else {
        &rows[..stride]
    };
    // Every row uses the same 32 column weights. Pack them once for
    // leanVM's mixed base/extension-field dot product.
    let words: Vec<_> = eq_table_serial(&low[..5])
        .as_chunks::<8>()
        .0
        .iter()
        .map(Weights8::new)
        .collect();
    let calls = eq_table_serial(&low[6..boundary]);
    // Accumulate complete row products before reducing once per lane.
    let lanes: Vec<F> = data
        .par_chunks(calls.len())
        .map(|block| {
            block
                .par_iter()
                .zip(&calls)
                .with_min_len(128)
                .map(|(row, &r)| {
                    dot_base(&words, primitives::cast_slice(&row[..32]))
                        .reduce()
                        .mul_unreduced(r)
                })
                .reduce(|| Acc::ZERO, |a, b| a ^ b)
                .reduce()
        })
        .collect();
    if lane_log.is_none() {
        return (lanes, Vec::new());
    }
    let high = eq_table_serial(&low[boundary..]);
    let values = lanes[..stride / calls.len()]
        .chunks_exact(high.len())
        .map(|block| block.iter().zip(&high).map(|(&v, &w)| v * w).sum())
        .collect();
    (values, lanes)
}

pub(super) fn points(
    ps: &mut ProverState,
    ctx: &Instance,
    rows: &[[u64; 64]],
    claim: pcs::StackClaim,
) -> (Vec<pcs::StackClaim>, Vec<F>) {
    let pcs::StackClaim::Point { low_point, .. } = claim;
    let mut low = low_point[..6].to_vec();
    low.extend(&low_point[8..8 + ctx.block_log()]);
    let (values, lanes) = wire_values(rows, &low, ctx.lane_log());
    ps.add_scalars(&values);
    let claims = values
        .into_iter()
        .enumerate()
        .map(|(i, value)| pcs::StackClaim::Point {
            offset: i << low.len(),
            low_point: low.clone(),
            value,
        })
        .collect();
    (claims, lanes)
}

pub(super) fn verify_points(
    t: &mut Transcript<'_>,
    ctx: &Instance,
    point: &[F],
    value: F,
) -> Result<Vec<(Vec<verifier::E>, verifier::E)>> {
    let values = t.next_scalars(ctx.groups())?;
    let mut low = point[..6].to_vec();
    low.extend(&point[8..8 + ctx.block_log()]);
    let eq = eq_table_serial(&point[8 + ctx.block_log()..]);
    let sum: F = values
        .iter()
        .zip(eq)
        .map(|(&x, w)| w * from_scalar(x))
        .sum();
    ensure!(sum == value, "incorrect packed I/O opening");
    Ok(values
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            let mut p: Vec<_> = low.iter().map(to_scalar).collect();
            for b in 0..ctx.high_log() {
                p.push(verifier::E::new(((i >> b) & 1) as u64, 0, 0));
            }
            (p, v)
        })
        .collect())
}
