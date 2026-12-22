//! Reduce the virtual 256-word rows to one evaluation on the packed
//! witness. The low six word bits and low call bits are unchanged. The
//! remaining coordinates select a strip and a block within that strip.
use super::super::gkr::{prove_layer, read_layer};
use super::*;
use crate::checked_eq::eq_table_checked;
use native_blake3::engine::Triple;

fn packed_coefficients(calls: &[F], words: &[F], groups: usize, high_log: usize) -> Vec<F> {
    let len = 1 << high_log;
    let populated = 3 * groups;
    assert!(populated <= len);
    let mut coeff = Vec::with_capacity(len);
    while coeff.len() < populated {
        let i = coeff.len();
        coeff.push(calls[i % groups] * words[i / groups]);
    }
    while coeff.len() < len {
        coeff.push(F::ZERO);
    }
    coeff
}

fn coefficients(
    ctx: &impl HashLayout,
    opening: &verifier::BlakeOpening,
    table: impl Fn(&[F]) -> Vec<F>,
) -> (Vec<F>, Vec<F>) {
    let mut point = Vec::with_capacity(opening.point.len());
    let mut i = 0;
    while i < opening.point.len() {
        point.push(from_scalar(opening.point[i]));
        i += 1;
    }
    let pivot = 8 + ctx.block_log();
    let mut low = point[..6].to_vec();
    low.extend_from_slice(&point[8..pivot]);
    let words = table(&point[6..8]);
    let calls = table(&point[pivot..]);
    let coeff = packed_coefficients(&calls, &words, ctx.groups(), ctx.high_log());
    (low, coeff)
}

type Lane = [F; 64];

pub(super) fn prove(
    ps: &mut ProverState,
    ctx: &impl HashLayout,
    opening: &verifier::BlakeOpening,
    rows: &engine::BlockRows,
) -> (pcs::RingSwitchOpen, Option<Vec<Lane>>) {
    let (mut low, coeff) = coefficients(ctx, opening, eq_table_serial);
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
    low.extend(prove_layer::<64>(ps, &mut gates));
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

pub(super) fn packed_dot<T>(weights: &[F], values: &[T], read: impl Fn(&T) -> F) -> F {
    let mut sum = F::ZERO;
    let mut i = 0;
    while i < weights.len() && i < values.len() {
        sum += weights[i] * read(&values[i]);
        i += 1;
    }
    sum
}

fn append_point(output: &mut Vec<verifier::E>, point: &[F]) {
    let mut i = 0;
    while i < point.len() {
        output.push(to_scalar(&point[i]));
        i += 1;
    }
}

pub(super) fn verify(
    t: &mut Transcript<'_>,
    ctx: &impl HashLayout,
    opening: &verifier::BlakeOpening,
) -> Result<(Vec<verifier::E>, Vec<verifier::E>)> {
    let (low, coeff) = coefficients(ctx, opening, eq_table_checked);
    let random = samples(t, 64);
    let dot = |s: &[verifier::E]| packed_dot(&random, s, |x| from_scalar(*x));
    let (point, claim) = read_layer(t, ctx.high_log(), dot(&opening.slices))?;
    let slices = t.next_scalars(64)?;
    let weight = packed_dot(&coeff, &eq_table_checked(&point), |x| *x);
    ensure!(
        claim == weight * dot(&slices),
        "incorrect packed BLAKE3 opening"
    );
    let mut output = Vec::with_capacity(low.len() + point.len());
    append_point(&mut output, &low);
    append_point(&mut output, &point);
    Ok((output, slices))
}

// Fold the low call coordinates first, leaving the 32 words separate.
// One pass now supplies both the last sumcheck message and every WHIR
// lane evaluation. The five word coordinates are sampled only after
// the transcript has absorbed the 32 uncombined values.
type WireRow = [[F; 8]; 4];

fn wire_rows(rows: &[[u64; 64]], calls: &[F], lane_log: Option<usize>) -> Vec<WireRow> {
    assert!(rows.len().is_multiple_of(3 << calls.len()));
    let boundary = lane_log.unwrap_or(calls.len());
    let weights = eq_table_serial(&calls[..boundary]);
    let data = if lane_log.is_some() {
        rows
    } else {
        &rows[..rows.len() / 3]
    };
    // Use a single parallel split. A nested parallel reduction would
    // carry four unreduced SIMD accumulators per work-stealing frame.
    // The tile divides a lane, so all partial rows use its own weights.
    let tile = weights.len().min(
        (data.len() / (4 * rayon::current_num_threads()))
            .max(128)
            .next_power_of_two(),
    );
    let mut partial: Vec<WireRow> = data
        .par_chunks_exact(tile)
        .enumerate()
        .map(|(i, part)| {
            let first = i * tile % weights.len();
            wire_tile(part, &weights[first..first + tile])
        })
        .collect();
    let pieces = weights.len() / tile;
    if pieces > 1 {
        let n = partial.len() / pieces;
        for j in 0..n {
            let mut combined = partial[j * pieces];
            for row in &partial[j * pieces + 1..(j + 1) * pieces] {
                for (sum, &value) in combined
                    .as_flattened_mut()
                    .iter_mut()
                    .zip(row.as_flattened())
                {
                    *sum += value;
                }
            }
            partial[j] = combined;
        }
        partial.truncate(n);
    }
    partial
}

#[inline(never)]
fn wire_tile(rows: &[[u64; 64]], weights: &[F]) -> WireRow {
    use primitives::field::{Prod8, mul_base_splat8};
    // Four sets of unreduced products exceed the AVX2 register file.
    // Keep one group of eight words live while a tile is still in L1.
    if cfg!(all(
        target_arch = "x86_64",
        target_feature = "avx2",
        target_feature = "vpclmulqdq",
        not(target_feature = "avx512f")
    )) && rows.len() >= 512
    {
        let mut acc = [Prod8::ZERO; 4];
        for (part, ws) in rows.chunks(32).zip(weights.chunks(32)) {
            for (j, sum) in acc.iter_mut().enumerate() {
                let mut v = *sum;
                for (row, &w) in part.iter().zip(ws) {
                    let words: &[[F64; 8]] = primitives::cast_slice(&row[..32]);
                    v ^= mul_base_splat8(w, &words[j]);
                }
                *sum = v;
            }
        }
        return acc.map(|v| v.reduce_lanes().to_array());
    }
    let mut acc = [Prod8::ZERO; 4];
    for (row, &w) in rows.iter().zip(weights) {
        let words: &[[F64; 8]] = primitives::cast_slice(&row[..32]);
        for (sum, x) in acc.iter_mut().zip(words) {
            *sum ^= mul_base_splat8(w, x);
        }
    }
    acc.map(|v| v.reduce_lanes().to_array())
}

// Only first-strip blocks are transmitted. WHIR also uses the other
// strips when folding the lanes before computing the claim weights.
fn wire_claims(parts: &[WireRow], low: &[F], lane_log: Option<usize>) -> (Vec<F>, Vec<F>) {
    assert_eq!(low[5], F::ZERO);
    let words = eq_table_serial(&low[..5]);
    let lanes: Vec<F> = parts
        .iter()
        .map(|r| {
            r.as_flattened()
                .iter()
                .zip(&words)
                .map(|(&v, &w)| v * w)
                .sum()
        })
        .collect();
    let Some(log) = lane_log else {
        return (lanes, Vec::new());
    };
    let high = eq_table_serial(&low[6 + log..]);
    let values = lanes[..lanes.len() / 3]
        .chunks_exact(high.len())
        .map(|block| block.iter().zip(&high).map(|(&v, &w)| v * w).sum())
        .collect();
    (values, lanes)
}

/// Standalone version for the synthetic WHIR benchmark.
pub fn wire_values(rows: &[[u64; 64]], low: &[F], lane_log: Option<usize>) -> (Vec<F>, Vec<F>) {
    let parts = wire_rows(rows, &low[6..], lane_log);
    wire_claims(&parts, low, lane_log)
}

pub(super) fn points(
    ps: &mut ProverState,
    ctx: &impl HashLayout,
    rows: &[[u64; 64]],
    point: &[F],
) -> (Vec<pcs::StackClaim>, Vec<F>) {
    let log = ctx.block_log();
    let lane_log = ctx.lane_log();
    let parts = wire_rows(rows, &point[..log], lane_log);
    let boundary = lane_log.unwrap_or(log);
    let first_strip = ctx.groups() << (log - boundary);
    let high = eq_table_serial(&point[boundary..]);
    let mut last = [F::ZERO; 32];
    for (part, w) in parts[..first_strip].iter().zip(high) {
        for (dst, &word) in last.iter_mut().zip(part.as_flattened()) {
            *dst += w * word;
        }
    }
    ps.add_scalars(&last);
    let mut low = ps.sample_vec(5);
    low.push(F::ZERO);
    low.extend(&point[..log]);
    let (values, lanes) = wire_claims(&parts, &low, lane_log);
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

fn opening_claims(
    values: &[verifier::E],
    low: &[F],
    high_log: usize,
) -> Vec<(Vec<verifier::E>, verifier::E)> {
    let mut claims = Vec::with_capacity(values.len());
    let mut i = 0;
    while i < values.len() {
        let mut point = Vec::with_capacity(low.len() + high_log);
        append_point(&mut point, low);
        let mut bit = 0;
        while bit < high_log {
            point.push(verifier::E::new(((i >> bit) & 1) as u64, 0, 0));
            bit += 1;
        }
        claims.push((point, values[i]));
        i += 1;
    }
    claims
}

pub(super) fn verify_points(
    t: &mut Transcript<'_>,
    ctx: &impl HashLayout,
    point: &[F],
    value: F,
) -> Result<Vec<(Vec<verifier::E>, verifier::E)>> {
    let values = t.next_scalars(ctx.groups())?;
    let pivot = 8 + ctx.block_log();
    let mut low = point[..6].to_vec();
    low.extend_from_slice(&point[8..pivot]);
    let eq = eq_table_checked(&point[pivot..]);
    let sum = packed_dot(&eq, &values, |x| from_scalar(*x));
    ensure!(sum == value, "incorrect packed I/O opening");
    Ok(opening_claims(&values, &low, ctx.high_log()))
}

#[test]
fn ring_switch_matches_direct_packed_words() -> Result<()> {
    use verifier::E;
    // Check both generator hypotheses used by RingMap and the binary
    // packing order. Use multiplication for the reference Frobenius.
    let mut orbit = Vec::new();
    let mut x = E::GEN;
    let mut bit = E::ONE;
    for i in 0..64 {
        assert_eq!(bit, E::new(1 << i, 0, 0));
        bit *= E::GEN;
        assert!(!orbit.contains(&x));
        orbit.push(x);
        assert_eq!(x.square(), x * x);
        x *= x;
    }
    assert_eq!(x, E::GEN);
    let basis = |point: &[E], i: usize| {
        point.iter().enumerate().fold(E::ONE, |v, (j, &t)| {
            v * if (i >> j) & 1 == 1 { t } else { t + E::ONE }
        })
    };
    for d in [0, 1, 5, 9] {
        let seed = Digest([d as u8 + 1; 32]);
        let mut reader = Transcript::new(&[], domain(1), seed, true);
        let point = reader.samples(d);
        let query = reader.samples(d);
        let map = reader.samples(16);
        let (f, g) = map.split_at(8);
        let phi = |mut v: E| {
            let mut psi = E::ZERO;
            for &b in g {
                psi += b * v;
                v *= v;
            }
            let mut value = E::ZERO;
            for &a in f {
                value += a * psi;
                for _ in 0..8 {
                    psi *= psi;
                }
            }
            value
        };
        let mut slices = [E::ZERO; 64];
        let mut packed = E::ZERO;
        let mut weight = E::ZERO;
        for i in 0..(1 << d) {
            let word = (i as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let w = basis(&point, i);
            for (j, slice) in slices.iter_mut().enumerate() {
                if word >> j & 1 == 1 {
                    *slice += w;
                }
            }
            let image = phi(w);
            packed += image * E::new(word, 0, 0);
            weight += image * basis(&query, i);
        }
        let mut t = Transcript::new(&[], domain(1), seed, true);
        assert_eq!(t.samples(d), point);
        assert_eq!(t.samples(d), query);
        let (target, eval) = verifier::ring_switch(point, &slices, &mut t);
        assert_eq!(target, packed);
        assert_eq!(eval(&query), weight);
        let z = t.sample();
        assert_eq!(reader.sample(), z);
        t.finish()?;
        let sides: Vec<_> = (0..17).map(|_| reader.samples(d)).collect();
        let actual: Vec<_> = sides.iter().map(|p| verifier::eq_eval(p, &query)).collect();
        for (p, &v) in sides.iter().zip(&actual) {
            let sum: E = (0..1 << d).map(|i| basis(p, i) * basis(&query, i)).sum();
            assert_eq!(v, sum);
        }
        // One through sixteen block evaluations and a final OOD claim.
        // Also include the empty and singleton tails in the fold test.
        for a in [E::ZERO, E::ONE, z] {
            let mut power = E::ONE;
            let mut expected = weight;
            for n in 0..=actual.len() {
                assert_eq!(
                    batch_claims(a, weight, actual[..n].iter().copied()),
                    expected
                );
                if let Some(&v) = actual.get(n) {
                    power *= a;
                    expected += power * v;
                }
            }
        }
    }
    Ok(())
}

#[test]
fn packing_matches_virtual_and_physical_bit_slices() -> Result<()> {
    crate::select_test_guest();
    let batch: Batch =
        bincode::deserialize(include_bytes!("../../../lean/tests/vectors/pair.batch"))?;
    let (statement, prefix, mut calls) = prepare(&batch)?;
    let (mut ctx, _) = Instance::parse(&statement, &prefix)?;
    let mut coverage = [false; 3];
    for n in [1, 3, 10, 17, 19, 32] {
        calls.resize(n, calls[0].clone());
        // Vary the row order without changing any individual compression.
        for (i, group) in calls.iter_mut().enumerate() {
            group.rotate_left(i);
        }
        ctx.paths.resize(n, ctx.paths[0]);
        let stride = ctx.groups() << ctx.block_log();
        let stack = witness_stack(&calls, ctx.active(), stride)?;
        let strips = primitives::cast_slice::<_, [u64; 64]>(&stack);
        let log = ctx.lane_log().unwrap_or_else(|| ctx.block_log());
        let mut ps = ProverState::new(domain(1).words(), ctx.seed.words());
        let (r, rows) =
            engine::reduce_strips_at(strips, ctx.active(), ctx.block_log(), log, |m| {
                ps.add_scalars(m);
                ps.sample()
            })?;
        let mut opening = crate::gkr::prove_scaled(
            &mut ps,
            &r,
            &rows.folded,
            active_weight(&r.point, ctx.active()),
        );
        // Evaluate the raw bits directly, without the packed projection or
        // any prover folds. The map selects a virtual or physical word index.
        let direct = |point: &[F], index: fn(usize, usize) -> usize| {
            let low = eq_table_serial(&point[..8]);
            let high = eq_table_serial(&point[8..]);
            let mut out = [F::ZERO; 64];
            for (i, &F64(mut word)) in stack.iter().enumerate() {
                let j = index(i, stride);
                let weight = low[j % 256] * high[j / 256];
                while word != 0 {
                    out[word.trailing_zeros() as usize] += weight;
                    word &= word - 1;
                }
            }
            out
        };
        let point: Vec<_> = opening.point.iter().copied().map(from_scalar).collect();
        let virtual_slices = direct(&point, |i, stride| {
            let row = i / 64;
            (row % stride) * 256 + (row / stride) * 64 + i % 64
        });
        assert_eq!(
            virtual_slices.map(|x| to_scalar(&x)).as_slice(),
            opening.slices
        );

        // Isolate the packing transcript so both ends see the same initial
        // state, then compare its output at the actual verifier point.
        let mut ps = ProverState::new(domain(1).words(), ctx.seed.words());
        let (ring, lanes) = prove(&mut ps, &ctx, &opening, &rows);
        coverage[if lanes.is_some() {
            1 + ctx.block_log() - log
        } else {
            0
        }] = true;
        let proof = ps.into_proof();
        let read = |opening: &verifier::BlakeOpening| -> Result<_> {
            let mut reader = Transcript::new(&proof, domain(1), ctx.seed, true);
            let result = verify(&mut reader, &ctx, opening)?;
            reader.finish()?;
            Ok(result)
        };
        let (point, slices) = read(&opening)?;
        assert_eq!(ring.offset, 0);
        assert_eq!(ring.claims.len(), 1);
        let claim = &ring.claims[0];
        assert_eq!(
            point,
            claim.suffix_point.iter().map(to_scalar).collect::<Vec<_>>()
        );
        let physical = direct(&claim.suffix_point, |i, _| i);
        assert_eq!(claim.s_hat_v.as_deref(), Some(physical.as_slice()));
        assert_eq!(slices, physical.map(|x| to_scalar(&x)));
        opening.slices[63] += verifier::E::ONE;
        assert!(read(&opening).is_err());
    }
    assert_eq!(coverage, [true; 3]);
    Ok(())
}

#[test]
fn wire_rows_match_direct_messages_blocks_and_lanes() -> Result<()> {
    crate::select_test_guest();
    let batch: Batch =
        bincode::deserialize(include_bytes!("../../../lean/tests/vectors/pair.batch"))?;
    let (statement, prefix, _) = prepare(&batch)?;
    let (mut ctx, _) = Instance::parse(&statement, &prefix)?;
    let mut coverage = [false; 3];
    for n in [1, 3, 8, 10, 13, 17, 19, 32] {
        ctx.paths.resize(n, ctx.paths[0]);
        let stride = ctx.groups() << ctx.block_log();
        let mut rows = vec![[0u64; 64]; 3 * stride];
        for (i, row) in rows.iter_mut().enumerate() {
            if i % stride < ctx.active() {
                *row = std::array::from_fn(|j| {
                    ((64 * i + j + 1) as u64).wrapping_mul(0x517c_c1b7_2722_0a95)
                });
            }
        }
        let mut actual = ProverState::new(domain(1).words(), ctx.seed.words());
        let mut expected = ProverState::new(domain(1).words(), ctx.seed.words());
        let point = actual.sample_vec(ctx.log());
        assert_eq!(point, expected.sample_vec(ctx.log()));
        let (claims, lanes) = points(&mut actual, &ctx, &rows, &point);
        let mut last = [F::ZERO; 32];
        for (row, w) in rows[..stride].iter().zip(eq_table_serial(&point)) {
            for j in 0..32 {
                last[j] += w.mul_base(F64(row[j]));
            }
        }
        expected.add_scalars(&last);
        let mut low = expected.sample_vec(5);
        low.push(F::ZERO);
        low.extend(&point[..ctx.block_log()]);
        let reference = |data: &[[u64; 64]], log: usize| -> Vec<F> {
            let weights = eq_table_serial(&low[..6 + log]);
            data.chunks_exact(1 << log)
                .map(|group| {
                    group
                        .as_flattened()
                        .iter()
                        .zip(&weights)
                        .map(|(&x, &w)| w.mul_base(F64(x)))
                        .sum()
                })
                .collect()
        };
        let values = reference(&rows[..stride], ctx.block_log());
        expected.add_scalars(&values);
        assert_eq!(actual.into_proof(), expected.into_proof());
        assert_eq!(claims.len(), values.len());
        for (i, claim) in claims.into_iter().enumerate() {
            let pcs::StackClaim::Point {
                offset,
                low_point,
                value,
            } = claim;
            assert_eq!(offset, i << low.len());
            assert_eq!(low_point, low);
            assert_eq!(value, values[i]);
        }
        if let Some(log) = ctx.lane_log() {
            coverage[1 + ctx.block_log() - log] = true;
            assert_eq!(lanes, reference(&rows, log));
        } else {
            coverage[0] = true;
            assert!(lanes.is_empty());
        }
    }
    assert_eq!(coverage, [true; 3]);
    Ok(())
}
