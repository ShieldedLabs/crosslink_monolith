// CREDIT: https://github.com/succinctlabs/flock (flock-core), MIT OR Apache-2.0.
//! Stacked batch-mixed opening for the F64-committed PCS.
//!
//! The committed witness is a stack of `2^log_n` [`F64`] words (committed via
//! [`super::whir::commit`], which only encodes and only transmits the lane blocks
//! that carry data, the stack being zero past them), and one WHIR run discharges
//!
//! - **point claims** ([`StackClaim`]): plain multilinear evaluations of
//!   aligned sub-slices of the stack (a claim's weight is `eq(low_point, .)`
//!   supported on `[offset, offset + 2^|low_point|)`, which may reach past the
//!   committed lanes),
//! - **ring-switched claims** ([`RingSwitchOpen`]): bit-MLE evaluation claims
//!   on the packed sub-block `packed = stack[offset .. offset + 2^packed_vars]`, which
//!   may also reach past the committed lanes,
//!   reduced per claim by [`super::ring_switch::prove_prepare`] and the
//!   deferred finish path to an inner-product
//!   claim `<packed, rs_eq_ind> = sumcheck_claim` against the transparent
//!   E-valued weight `rs_eq_ind`.
//!
//! All claims are lambda-folded into ONE combined weight `b_stack` over the
//! whole stack plus one `target`, then proved by
//! `whir::recursive_prover_with_prepared_basis`. The weight is never
//! materialized over the stack: level 0's fold rounds run on its terms (see the `basis`
//! module), and only the one lane block that survives them is built. A verifier recomputes
//! the target from the claims and evaluates `MLE(b_stack)` once, at the final fold
//! point, from the closed form under "The combined weight".
//!
//! ## Transcript order
//!
//! Sample the shared linear map, then one batching challenge for both claim families, then run WHIR. The caller already bound each claim's slices and value through the transcript, so none is observed again here.
//!
//! ## The combined weight
//!
//! With `sel = offset >> packed_vars` the selector coords of the packed slice,
//! the lifted weight at a full-stack point `x = (x_lo, x_hi)` (split at
//! `packed_vars`, LSB-first) is
//!
//! ```text
//! b(x) = eq(sel, x_hi) * sum_i lambda^i * MLE(rs_eq_ind_i)(x_lo)
//!      + sum_j lambda^(n_rs + j) * eq(claim_j, x)
//! ```
//!
//! which is exactly what a dense `b_stack` scatter would produce (each claim's
//! weight lives on its aligned slice, so scattering the low-dimensional eq /
//! rs_eq_ind tensor at the slice offset IS multiplying by the boolean
//! selector eq).
//!
//! Both families take DISJOINT power ranges of ONE challenge, as the table
//! sumcheck's xi ranges do, so every claim carries a distinct power (the
//! batching step of `thm:rbr`).

use fiat_shamir_prover::ProverState;
use primitives::field::{F64, F192, powers};

use super::ntt::Words;
use super::ring_switch;
use super::whir::ProverData;
use verifier::{MAX_STACKED_CLAIMS, WhirConfig};

mod basis;

pub(crate) use basis::Terms;

// ---------------------------------------------------------------------------
// Claim types
// ---------------------------------------------------------------------------

/// An owning point claim folded into the stacked mixed opening.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StackClaim {
    /// `eq(low_point, .)` on the aligned slice
    /// `[offset, offset + 2^|low_point|)`; `offset` must be a multiple of
    /// `2^|low_point|`.
    Point {
        offset: usize,
        low_point: Vec<F192>,
        value: F192,
    },
}

impl StackClaim {
    #[inline]
    pub fn value(&self) -> F192 {
        let StackClaim::Point { value, .. } = self;
        *value
    }

    /// The aligned dyadic range of the stack its weight is supported on.
    fn range(&self) -> (usize, usize) {
        let StackClaim::Point { offset, low_point, .. } = self;
        (*offset, *offset + (1usize << low_point.len()))
    }
}

/// One ring-switched claim on the packed sub-block: the 64 bit-slice MLEs of
/// packed at `suffix_point` (see [`super::ring_switch`]), which has
/// `packed_vars` coords, the same for every claim.
///
/// The caller binds `s_hat_v` before opening. `None` folds the slices from the witness.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RingSwitchClaim {
    pub suffix_point: Vec<F192>,
    pub s_hat_v: Option<Vec<F192>>,
}

/// Prover-side bundle of the ring-switched claims discharged in the same
/// stacked opening as the [`StackClaim`]s. Each claim may carry its
/// precomputed `s_hat_v`.
#[derive(Clone, Debug)]
pub struct RingSwitchOpen {
    /// packed's offset inside the committed stack; must be a multiple of
    /// `2^packed_vars` (an aligned slice).
    pub offset: usize,
    pub claims: Vec<RingSwitchClaim>,
}

impl RingSwitchOpen {
    /// log2 of packed's length in F64 words, its claims' point length; the
    /// opener slices `packed = stack[offset .. offset + 2^packed_vars]` (no
    /// separate copy).
    pub(crate) fn packed_vars(&self) -> usize {
        self.claims.first().map_or(0, |claim| claim.suffix_point.len())
    }
}

// ---------------------------------------------------------------------------
// Prover
// ---------------------------------------------------------------------------

/// Open the committed `F64` stack: discharge every `point_claims` slice
/// evaluation AND the ring-switched packed claims (`ring`) in ONE WHIR
/// run, reusing the caller's [`super::whir::commit`] output as L0.
///
/// `stack` is the committed message (not stored in [`ProverData`]), consumed: it goes once nothing reads it, after
/// level 0's fold rounds or, when the commit kept no codeword, after the L0 open. It is the `2^log_n`-word stack truncated
/// to the lane blocks that carry data, zero past them. `config.log_inv_rates[0]` must be the commit's
/// `log_inv_rate` (enforced by shape asserts inside the WHIR prover).
pub fn open_batch_mixed_whir_stacked(
    ps: &mut ProverState,
    log_n: usize,
    stack: impl Into<Words>,
    prover_data: ProverData,
    config: &WhirConfig,
    point_claims: &[StackClaim],
    ring: &RingSwitchOpen,
) {
    open_stacked_with_lanes(ps, log_n, stack.into(), prover_data, config, point_claims, ring, None)
}

/// Low-coordinate evaluations for every committed lane, in stack order before the codeword's lane reversal.
pub struct LaneEvaluations {
    /// One column per point claim, including the OOD sample.
    pub points: Vec<Vec<F192>>,
    /// All committed lanes projected onto the low variables of a single aligned ring claim.
    pub ring: Vec<[F192; 64]>,
}

impl LaneEvaluations {
    /// Complete a prepared ring and OOD projection with the ordinary point
    /// columns. Projection P depends on the points and the committed words,
    /// never on the claim batching coefficients in A. Reuse the normal PCS
    /// pattern sharing, including the fixed bits of short aligned slices.
    pub fn with_projected_points(
        stack: &[F64],
        log_n: usize,
        points: &[StackClaim],
        ood: Vec<F192>,
        ring: Vec<[F192; 64]>,
    ) -> Self {
        let lane_vars = log_n - verifier::INITIAL_FOLDING_FACTOR;
        let width = 1usize << lane_vars;
        assert!(stack.len().is_multiple_of(width));
        assert_eq!(ring.len(), stack.len() / width);
        assert_eq!(ood.len(), ring.len());
        assert!(!points.is_empty());
        let empty = RingSwitchOpen {
            offset: 0,
            claims: Vec::new(),
        };
        let mut terms = basis::initial_basis(
            stack,
            log_n,
            lane_vars,
            points,
            &vec![F192::ONE; points.len()],
            &empty,
            &[],
        )
        .terms;
        let rows = tracing::info_span!("Project points").in_scope(|| terms.project(stack));
        let mut columns = vec![Vec::with_capacity(ring.len()); points.len()];
        for row in rows.chunks_exact(points.len()) {
            for (dst, &x) in columns.iter_mut().zip(row) {
                dst.push(x);
            }
        }
        columns.push(ood);
        Self { points: columns, ring }
    }
}

/// Open the stack with optional lane evaluations. No additional data enters the transcript.
#[allow(clippy::too_many_arguments)]
pub fn open_stacked_with_lanes(
    ps: &mut ProverState,
    log_n: usize,
    stack: Words,
    prover_data: ProverData,
    config: &WhirConfig,
    point_claims: &[StackClaim],
    ring: &RingSwitchOpen,
    lanes: Option<LaneEvaluations>,
) {
    let packed_len = 1usize << ring.packed_vars();
    assert!(
        ring.offset.is_multiple_of(packed_len),
        "packed offset must be 2^packed_vars-aligned"
    );
    assert!(
        ring.offset + packed_len <= 1 << log_n,
        "packed slice must fit inside the stack"
    );
    assert!(
        point_claims.iter().all(|c| c.range().1 <= 1 << log_n),
        "every claim must live inside the stack"
    );
    assert!(
        ring.claims.len() + point_claims.len() <= MAX_STACKED_CLAIMS,
        "at most MAX_STACKED_CLAIMS stacked claims"
    );
    let span = tracing::info_span!("Ring switch").entered();

    // 1. Ring-switch reduction: prepare every claim's s_hat_v (the caller bound
    //    them upstream), then sample one shared linear map.
    // The part of packed the stack holds, zero past it.
    let packed = &stack[ring.offset.min(stack.len())..(ring.offset + packed_len).min(stack.len())];
    let mut rs_states = Vec::with_capacity(ring.claims.len());
    for claim in &ring.claims {
        assert_eq!(
            claim.suffix_point.len(),
            ring.packed_vars(),
            "every ring-switch suffix point must have packed_vars coords"
        );
        rs_states.push(ring_switch::prove_prepare(
            packed,
            &claim.suffix_point,
            claim.s_hat_v.as_deref(),
        ));
    }
    let map_challenges = ring_switch::sample_map_challenges(ps);
    let coordinate_weights = ring_switch::build_coordinate_weights(&map_challenges);

    // 2. The ONE batching challenge both families take disjoint power ranges of. Nothing is
    //    observed first: every claim value reached the caller through a binding stream read, so
    //    the challenge already depends on all of them (`the engine PCS adapter`).
    let lambdas = powers(ps.sample(), ring.claims.len() + point_claims.len());
    let (lambdas_rs, lambdas_pd) = lambdas.split_at(ring.claims.len());

    let rs_outputs: Vec<_> = rs_states
        .into_iter()
        .zip(lambdas_rs.iter().copied())
        .map(|(state, lambda)| ring_switch::prove_finish_deferred(state, &coordinate_weights, lambda))
        .collect();
    drop(span);

    // 3. Combined target and lifted stack weight b_stack: the lambda-weighted
    //    rs_eq_ind sum scattered at the packed slice, plus the point-claim
    //    eq tensors scattered at their offsets (the weight itself stays factored).
    let target = rs_outputs.iter().map(|out| out.batched_sumcheck_claim).sum::<F192>()
        + point_claims
            .iter()
            .zip(lambdas_pd)
            .map(|(claim, &lambda)| lambda * claim.value())
            .sum();

    // Level 0's fold rounds run on the weight's terms and projections of lanes onto them, so the
    // lifted weight over the stack is never built.
    let lane_vars = log_n - config.folds[0];
    let rings: Vec<_> = rs_outputs.into_iter().map(|output| output.weight).collect();
    let mut initial_basis = tracing::info_span!("Basis")
        .in_scope(|| basis::initial_basis(&stack, log_n, lane_vars, point_claims, lambdas_pd, ring, &rings));
    if let Some(lanes) = lanes {
        assert_eq!(config.folds[0], verifier::INITIAL_FOLDING_FACTOR);
        assert_eq!(ring.claims.len(), 1);
        // The aligned subrange was checked above. It must cover complete
        // low lanes so the offset only selects the high coordinates.
        assert!(ring.packed_vars() >= lane_vars);
        assert_eq!(lanes.ring.len(), stack.len() >> lane_vars);
        initial_basis.terms.set_lanes(lanes, point_claims, ring);
    }

    // 4. One WHIR over the full stack against the combined claim (the
    //    prover takes the stack; no copy).
    super::whir::recursive_prover_with_prepared_basis(config, log_n, stack, initial_basis, target, prover_data, ps);
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{Rng, SeedableRng, rngs::StdRng};

    use crate::whir::tests::{fold_ref, msg_ref};
    use crate::whir_lanes::LaneRounds;

    /// A partial stack, a point spanning two lanes, an OOD point and a full-stack ring with zero padding.
    fn check_lane_projection(change: Option<&str>) {
        use primitives::multilinear::{eq_table_serial, mle_eval, mle_eval_par};
        const LANE: usize = 12;
        const LOG_N: usize = LANE + 6;
        let mut rng = StdRng::seed_from_u64(0x53ba);
        let mut stack: Vec<F64> = (0..5 << LANE).map(|_| rng.random()).collect();
        stack.copy_within(0..1024, 1024);
        let suffix: Vec<F192> = (0..LOG_N).map(|_| rng.random()).collect();
        let eq = eq_table_serial(&suffix);
        let bits = ring_switch::fold_1b_rows(&stack, &eq[..stack.len()]);
        let ring = RingSwitchOpen {
            offset: 0,
            claims: vec![RingSwitchClaim {
                suffix_point: suffix.clone(),
                s_hat_v: Some(bits.to_vec()),
            }],
        };
        let state = ring_switch::prove_prepare(&stack, &suffix, Some(&bits));
        let weight = ring_switch::prove_finish_deferred(state, &rng.random(), rng.random()).weight;
        let mut points = Vec::new();
        let mut columns = Vec::new();
        for (offset, vars) in [(2 << LANE, LANE + 1), (0, LOG_N)] {
            let low_point: Vec<F192> = (0..vars).map(|_| rng.random()).collect();
            let value = mle_eval_par(&stack[offset..stack.len().min(offset + (1 << vars))], &low_point);
            columns.push(
                stack
                    .as_chunks::<{ 1 << LANE }>()
                    .0
                    .iter()
                    .map(|v| mle_eval(v, &low_point[..LANE]))
                    .collect(),
            );
            points.push(StackClaim::Point {
                offset,
                low_point,
                value,
            });
        }
        let low = eq_table_serial(&suffix[..LANE]);
        let mut lanes = LaneEvaluations {
            points: columns,
            ring: stack
                .as_chunks::<{ 1 << LANE }>()
                .0
                .iter()
                .map(|s| ring_switch::fold_1b_rows(s, &low))
                .collect(),
        };
        match change {
            Some("point") => lanes.points[0][2] += F192::ONE,
            Some("ring") => lanes.ring[3][63] += F192::ONE,
            _ => {}
        }
        let mut terms = basis::initial_basis(
            &stack,
            LOG_N,
            LANE,
            &points,
            &rng.random::<[F192; 2]>(),
            &ring,
            &[weight],
        )
        .terms;
        let expected = terms.project(&stack);
        terms.set_lanes(lanes, &points, &ring);
        assert_eq!(terms.project(&stack), expected);
    }

    fn check_offset_projection(change: Option<&str>) {
        use primitives::multilinear::{eq_table_serial, mle_eval, mle_eval_par};
        const LANE: usize = 12;
        const WIDTH: usize = 1 << LANE;
        const LOG_N: usize = LANE + verifier::INITIAL_FOLDING_FACTOR;
        let mut rng = StdRng::seed_from_u64(0x456c2c);
        let stack: Vec<F64> = (0..5 * WIDTH).map(|_| rng.random()).collect();
        let suffix: Vec<F192> = (0..LANE + 1).map(|_| rng.random()).collect();
        let low = eq_table_serial(&suffix[..LANE]);
        let slices = stack
            .chunks_exact(WIDTH)
            .map(|v| ring_switch::fold_1b_rows(v, &low))
            .collect();
        let bits = ring_switch::fold_1b_rows(&stack[2 * WIDTH..4 * WIDTH], &eq_table_serial(&suffix));
        let ring = RingSwitchOpen {
            offset: 2 * WIDTH,
            claims: vec![RingSwitchClaim {
                suffix_point: suffix.clone(),
                s_hat_v: Some(bits.to_vec()),
            }],
        };
        let weight = ring_switch::RingWeight::new(core::array::from_fn(|_| rng.random()), suffix);
        // The first point fixes low as well as high coordinates. The
        // second crosses two lanes. OOD includes the implicit zero suffix.
        let mut points = Vec::new();
        for (offset, vars) in [(WIDTH + 1024, 10), (2 * WIDTH, LANE + 1), (0, LOG_N)] {
            let low_point: Vec<F192> = (0..vars).map(|_| rng.random()).collect();
            let value = mle_eval_par(&stack[offset..stack.len().min(offset + (1 << vars))], &low_point);
            points.push(StackClaim::Point {
                offset,
                low_point,
                value,
            });
        }
        let StackClaim::Point { low_point: z, .. } = &points[2];
        let ood = stack.chunks_exact(WIDTH).map(|v| mle_eval(v, &z[..LANE])).collect();
        let mut lanes = LaneEvaluations::with_projected_points(&stack, LOG_N, &points[..2], ood, slices);
        match change {
            Some("ring") => lanes.ring[3][0] += F192::ONE,
            Some("short") => lanes.points[0][1] += F192::ONE,
            Some("ood") => lanes.points[2][0] += F192::ONE,
            _ => {}
        }
        let mut terms = basis::initial_basis(
            &stack,
            LOG_N,
            LANE,
            &points,
            &rng.random::<[F192; 3]>(),
            &ring,
            &[weight],
        )
        .terms;
        let expected = terms.project(&stack);
        terms.set_lanes(lanes, &points, &ring);
        assert_eq!(terms.project(&stack), expected);
    }

    #[test]
    fn offset_projection_matches_all_direct_lanes() {
        check_offset_projection(None)
    }

    #[test]
    #[should_panic(expected = "inconsistent ring lane folds")]
    fn offset_projection_rejects_wrong_slice() {
        check_offset_projection(Some("ring"))
    }

    #[test]
    #[should_panic(expected = "inconsistent point lane folds")]
    fn offset_projection_rejects_wrong_short_point() {
        check_offset_projection(Some("short"))
    }

    #[test]
    #[should_panic(expected = "inconsistent point lane folds")]
    fn offset_projection_rejects_wrong_ood() {
        check_offset_projection(Some("ood"))
    }

    #[test]
    fn prepared_lanes_match_direct_projection() {
        check_lane_projection(None)
    }

    #[test]
    #[should_panic(expected = "inconsistent point lane folds")]
    fn reject_changed_point_lane() {
        check_lane_projection(Some("point"))
    }

    #[test]
    #[should_panic(expected = "inconsistent ring lane folds")]
    fn reject_changed_ring_lane() {
        check_lane_projection(Some("ring"))
    }

    /// The level-0 rounds on a projected basis must send the messages of the dense rounds on the transposed stack and
    /// dense weight, and leave the same lane and weight, across claims inside
    /// one lane and spanning lanes, strides above the lane bit, shared and distinct points, one over the whole stack
    /// past its lanes, and a packed ring both spanning lanes and selected by lane bits, over a stack with runs of
    /// equal blocks.
    #[test]
    fn projected_lane_rounds_match_the_dense_rounds() {
        const LANE_ROUNDS: usize = 6;
        let mut rng = StdRng::seed_from_u64(0xBA515);
        for (lane_vars, lanes_count, packed_vars) in [
            (6usize, 1usize, 6usize),
            (6, 3, 7),
            (8, 13, 10),
            (8, 13, 8),
            (8, 5, 6),
            (10, 37, 12),
            (12, 5, 13),
            // Sixteen blocks a lane: the claims' sums run eight blocks at a time.
            (14, 3, 15),
            // Sixty-four blocks a lane: runs of equal blocks cross the projection's sweeps and the lane fold's tasks.
            (16, 3, 17),
        ] {
            let lane_block = 1usize << lane_vars;
            let mut stack: Vec<F64> = (0..lanes_count * lane_block).map(|_| rng.random()).collect();
            // Runs of equal blocks across lane boundaries and the lane fold's tasks, changing in some lanes only.
            let block = 1usize << basis::LOW_VARS;
            for b in (1..stack.len() / block).filter(|&b| b % 5 != 0 && b % 7 != 3) {
                stack.copy_within((b - 1) * block..b * block, b * block);
            }
            let packed_len = 1usize << packed_vars;
            for offset in [0, packed_len] {
                if offset + packed_len > stack.len() {
                    continue;
                }
                let ring = RingSwitchOpen {
                    offset,
                    claims: (0..2)
                        .map(|_| RingSwitchClaim {
                            suffix_point: (0..packed_vars).map(|_| rng.random()).collect(),
                            s_hat_v: None,
                        })
                        .collect(),
                };
                let coordinates = rng.random();
                let rs_outputs: Vec<_> = ring
                    .claims
                    .iter()
                    .map(|claim| {
                        let state =
                            ring_switch::prove_prepare(&stack[offset..offset + packed_len], &claim.suffix_point, None);
                        ring_switch::prove_finish_deferred(state, &coordinates, rng.random())
                    })
                    .collect();
                let last_lane = (lanes_count - 1) * lane_block;
                let shared: Vec<F192> = (0..lane_vars).map(|_| rng.random()).collect();
                // Two claims on one low point at separated offsets: a pattern active on some blocks only.
                let separated: Vec<F192> = (0..10).map(|_| rng.random()).collect();
                let mut shapes = vec![
                    (1024, 10, Some(separated.clone())),
                    (6144, 10, Some(separated)),
                    (offset, packed_vars, None),
                    (offset, packed_vars, None),
                    (last_lane, lane_vars, Some(shared.clone())),
                    (0, lane_vars, Some(shared)),
                    (last_lane, lane_vars, None),
                    (8, 3, None),
                    (8, 3, None),
                    (0, 0, None),
                    (last_lane + 4, 2, None),
                ];
                for spanned in 1..=2 {
                    if lanes_count >= 1 << spanned {
                        shapes.push((0, lane_vars + spanned, None));
                    }
                }
                shapes.retain(|&(offset, vars, _)| offset + (1 << vars) <= stack.len());
                // The whole stack, past the committed lanes.
                shapes.push((0, lane_vars + LANE_ROUNDS, None));
                let claims: Vec<_> = shapes
                    .into_iter()
                    .map(|(offset, vars, point)| StackClaim::Point {
                        offset,
                        low_point: point.unwrap_or_else(|| (0..vars).map(|_| rng.random()).collect()),
                        value: rng.random(),
                    })
                    .collect();
                let lambdas: Vec<F192> = (0..claims.len()).map(|_| rng.random()).collect();

                // Oracle: the dense weight written out naively, one eq entry at a time.
                let mut dense = vec![F192::ZERO; lane_block << LANE_ROUNDS];
                ring_switch::combine_deferred_chunk(&rs_outputs, &mut dense[offset..offset + packed_len]);
                for (claim, &lambda) in claims.iter().zip(&lambdas) {
                    let StackClaim::Point { offset, low_point, .. } = claim;
                    for j in 0..1usize << low_point.len() {
                        let w = low_point.iter().enumerate().fold(lambda, |w, (i, &p_i)| {
                            w * if (j >> i) & 1 == 1 { p_i } else { F192::ONE + p_i }
                        });
                        dense[offset + j] += w;
                    }
                }

                let rings: Vec<_> = rs_outputs.iter().map(|output| output.weight.clone()).collect();
                let projected = basis::initial_basis(
                    &stack,
                    lane_vars + LANE_ROUNDS,
                    lane_vars,
                    &claims,
                    &lambdas,
                    &ring,
                    &rings,
                );
                let mut lanes = LaneRounds::new(Words::copy_of(&stack), projected, lane_block);
                let context =
                    format!("lane_vars={lane_vars}, lanes={lanes_count}, packed_vars={packed_vars}, offset={offset}");
                // The reference: the stack and the weight coefficient by coefficient, lanes interleaved, the stack's
                // absent ones zero.
                let stride = 1usize << LANE_ROUNDS;
                let transpose = |v: &dyn Fn(usize) -> F192| -> Vec<F192> {
                    (0..lane_block * stride)
                        .map(|i| v(i % stride * lane_block + i / stride))
                        .collect()
                };
                let mut f = transpose(&|i| stack.get(i).map_or(F192::ZERO, |&word| F192::from(word)));
                let mut w = transpose(&|i| dense[i]);
                for round in 0..LANE_ROUNDS {
                    let r = rng.random();
                    assert_eq!(lanes.message(), msg_ref(&f, &w), "{context}, round {round}");
                    (f, w) = (fold_ref(&f, r), fold_ref(&w, r));
                    lanes.fold(r);
                }
                let (p, b, _) = lanes.finish(false);
                assert_eq!(p, f, "{context}, lane");
                assert_eq!(b, w, "{context}, weight");
            }
        }
    }
}
