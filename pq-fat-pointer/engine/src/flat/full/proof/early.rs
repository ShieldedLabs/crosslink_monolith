//! Ring projection for a complete lane x = j + 4*(lo + (hi << LOW)).
//! Project 64 bit rows of each of four interleaved sub-blocks against the
//! same 192 low-weight bits. The high factors are ordinary field weights.
//! This is a different factorization of the same eq tensor, local to P.

use crosslink_sme::{Shape, WEIGHT_BITS, count_index};
use primitives::bits::bit_transpose_64bytes;
use primitives::field::F192Unreduced;
use primitives::field::{F64, F192};
use primitives::multilinear::eq_table_serial;

const ROWS: usize = 64;

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use super::{Layout, Result, low_memory};

use super::pcs;
const LOW: usize = 13;

// Only when each committed lane holds complete planes and the ring
// includes all lane coordinates. Never assume a fixed number of signers.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(super) fn eligible(ctx: &Layout) -> bool {
    let bits = ctx
        .shape
        .mu
        .saturating_sub(verifier::INITIAL_FOLDING_FACTOR);
    low_memory() == 0
        && bits >= LOW + 2
        && super::stack_shape(ctx.size.calls).mu >= bits
        && ctx.shape.committed_len() >= 1 << 20
        && rayon::current_num_threads() >= 4
        && crosslink_sme::available()
}

// Check exactly the shape for which the opener can reuse this projection.
// A ring can reach the implicit zero suffix beyond the committed lanes.
// Other layouts, including claims requesting s_hat_v from the opener,
// retain the ordinary PCS path and all of its input checks.
fn projection_point(
    stack_len: usize,
    log_n: usize,
    lane_count: usize,
    ring: &pcs::RingSwitchOpen,
) -> Option<&[F192]> {
    let [claim] = ring.claims.as_slice() else {
        return None;
    };
    let bits = log_n.checked_sub(verifier::INITIAL_FOLDING_FACTOR)?;
    let vars = claim.suffix_point.len();
    if log_n > verifier::MAX_STACKED_LOG
        || bits < LOW + 2
        || !(bits..=log_n).contains(&vars)
        || claim.s_hat_v.as_ref()?.len() != ROWS
    {
        return None;
    }
    let capacity = 1usize << log_n;
    let width = 1usize << bits;
    let span = 1usize << vars;
    if stack_len == 0
        || stack_len > capacity
        || !stack_len.is_multiple_of(width)
        || stack_len / width != lane_count
        || !ring.offset.is_multiple_of(span)
        || ring.offset > capacity - span
    {
        return None;
    }
    Some(&claim.suffix_point[..bits])
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(super) fn run(
    stack: &[F64],
    log_n: usize,
    ring: &pcs::RingSwitchOpen,
    ood: Option<Vec<F192>>,
    arithmetic: impl FnOnce() -> Result<Vec<pcs::StackClaim>>,
) -> Result<(Vec<pcs::StackClaim>, Option<pcs::LaneEvaluations>)> {
    let Some(ood) = ood else {
        return Ok((arithmetic()?, None));
    };
    let Some(point) = projection_point(stack.len(), log_n, ood.len(), ring) else {
        return Ok((arithmetic()?, None));
    };
    // The transcript is used only in arithmetic. The ring's low point
    // and the immutable stack are already fixed by packing::prove.
    let (points, lanes) = overlap::<LOW, _>(stack, point, crosslink_sme::plane_counts, arithmetic);
    let points = points?;
    if points.is_empty() {
        return Ok((points, None));
    }
    if std::env::var_os("CROSSLINK_SME_TRACE").is_some() {
        eprintln!(
            "whir ring: backend=sme-early lanes={} planes={}",
            lanes.len(),
            stack.len() >> (LOW + 2)
        );
    }
    let prepared = pcs::LaneEvaluations::with_projected_points(stack, log_n, &points, ood, lanes);
    Ok((points, Some(prepared)))
}

// One limb of the kernel weights. Group g holds
// the 32 input words at offsets 32*g..32*g+32. No indexing by their bits.
#[inline]
fn pack(words: &[F64; 32], dst: &mut [u32], totals: &mut [u32], group: usize) {
    let mut cols = [[0u8; 64]; 4];
    for (bytes, col) in primitives::cast_slice::<F64, [u8; 64]>(words)
        .iter()
        .zip(&mut cols)
    {
        bit_transpose_64bytes(bytes, col);
    }
    let stride = dst.len() / 2;
    for side in 0..2 {
        let at = side * stride + group * 32;
        for (b, slot) in dst[at..at + 32].iter_mut().enumerate() {
            let i = side * 32 + b;
            *slot = u32::from_le_bytes([cols[0][i], cols[1][i], cols[2][i], cols[3][i]]);
            totals[i] += slot.count_ones();
        }
    }
}

// Each group of four adjacent F64 words is eight 32-bit lanes. The
// transpose used by the BLAKE3 sumcheck packs 64 such groups, or two
// consecutive 32-bit reductions per key slice.
fn pack_plane(input: &[F64], keys: &mut [u32], totals: &mut [[u32; ROWS]; 4]) {
    let n = input.len() / 4;
    let columns = primitives::cast_slice::<F64, [u32; 8]>(input);
    for (g, source) in columns.as_chunks::<64>().0.iter().enumerate() {
        let mut planes = [[0u64; 32]; 8];
        #[cfg(target_arch = "aarch64")]
        {
            use crosslink_sme::lanes::{U32x8, calls_to_gates};
            let words = core::array::from_fn(|i| U32x8::load(&source[i]));
            calls_to_gates(&words, &mut planes);
        }
        #[cfg(not(target_arch = "aarch64"))]
        for (i, words) in source.iter().enumerate() {
            for (plane, &v) in planes.iter_mut().zip(words) {
                for (b, out) in plane.iter_mut().enumerate() {
                    *out |= u64::from((v >> b) & 1) << i;
                }
            }
        }
        for (j, (dst, plane)) in keys.chunks_exact_mut(n).zip(&planes).enumerate() {
            let (lo, hi) = dst[64 * g..64 * g + 64].split_at_mut(32);
            let sums = &mut totals[j / 2][(j % 2) * 32..][..32];
            for (i, &mask) in plane.iter().enumerate() {
                lo[i] = mask as u32;
                hi[i] = (mask >> 32) as u32;
                sums[i] += mask.count_ones();
            }
        }
    }
}

#[cfg(target_arch = "aarch64")]
use crosslink_sme::lanes::row_parities;
#[cfg(not(target_arch = "aarch64"))]
fn row_parities(counts: &[u32; 16], total: u32, corr: &[u32; 16]) -> u16 {
    (0..16).fold(0, |s, j| {
        s | ((crosslink_sme::parity(counts[j], total, corr[j]) as u16) << j)
    })
}

// Split only the immutable stack and disjoint ring outputs. Two stripes
// bound concurrent use of the shared matrix unit. The calling thread can
// progress the ordinary reductions on the same Rayon pool.
fn overlap<const LOG: usize, T>(
    stack: &[F64],
    point: &[F192],
    kernel: impl Fn(Shape, &[u32], &[u32], &[u32], &mut [u32]) + Sync,
    arithmetic: impl FnOnce() -> T,
) -> (T, Vec<[F192; ROWS]>) {
    const { assert!(LOG >= 6 && LOG <= 20) };
    let n = 1 << LOG;
    let shape = Shape { groups: n / 32 };
    let stride = 2 * n;
    let lane_len = 1 << point.len();
    assert!(lane_len >= 4 * n && !stack.is_empty() && stack.len().is_multiple_of(lane_len));
    // The two least significant coordinates select j. Restore their
    // factors when combining the four interleaved outputs.
    let low = eq_table_serial(&point[2..2 + LOG]);
    let high = eq_table_serial(&[&point[..2], &point[2 + LOG..]].concat());
    let mut table = vec![0; shape.weights_len()];
    let mut corr = [0; WEIGHT_BITS];
    for (g, chunk) in low.as_chunks::<32>().0.iter().enumerate() {
        for (limb, dst) in table.chunks_exact_mut(stride).enumerate() {
            let words = chunk.map(|w| F64(w.to_limbs()[limb]));
            pack(&words, dst, &mut corr[64 * limb..], g);
        }
    }
    let corr = corr.map(|c| c.wrapping_sub(n as u32));
    // The kernel always has four extra key bits, all zero for this use.
    let tail = vec![0; shape.tail_len()];
    let project = |words: &[F64], out: &mut [[F192; ROWS]]| {
        let mut keys = vec![0; shape.keys_len()];
        let mut counts = vec![0; shape.counts_len()];
        for (data, lane) in words.chunks_exact(lane_len).zip(out) {
            let mut sums = [F192Unreduced::ZERO; ROWS];
            for (plane, hi) in data.chunks_exact(4 * n).zip(high.as_chunks::<4>().0) {
                let mut totals = [[0; ROWS]; 4];
                pack_plane(plane, &mut keys, &mut totals);
                kernel(shape, &keys, &tail, &table, &mut counts);
                for (j, &w) in hi.iter().enumerate() {
                    for (bit, sum) in sums.iter_mut().enumerate() {
                        let mut limbs = [0u64; 3];
                        for t in (0..WEIGHT_BITS).step_by(16) {
                            let at = count_index(shape.groups, j, bit, t);
                            let v = row_parities(
                                counts[at..at + 16].try_into().unwrap(),
                                totals[j][bit],
                                corr[t..t + 16].try_into().unwrap(),
                            );
                            limbs[t / 64] |= u64::from(v) << (t % 64);
                        }
                        *sum ^= w.mul_unreduced(F192::new(limbs[0], limbs[1], limbs[2]));
                    }
                }
            }
            *lane = sums.map(F192Unreduced::reduce);
        }
    };
    let mut lanes = vec![[F192::ZERO; ROWS]; stack.len() / lane_len];
    let stripe = lanes.len().div_ceil(2);
    let value = rayon::in_place_scope(|scope| {
        for (words, dst) in stack
            .chunks(stripe * lane_len)
            .zip(lanes.chunks_mut(stripe))
        {
            let project = &project;
            scope.spawn(move |_| project(words, dst));
        }
        arithmetic()
    });
    (value, lanes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emulate(shape: Shape, keys: &[u32], tail: &[u32], weights: &[u32], counts: &mut [u32]) {
        assert!(tail.iter().all(|&v| v == 0));
        for j in 0..4 {
            for b in 0..64 {
                for t in 0..WEIGHT_BITS {
                    let mut sum = 0;
                    for g in 0..shape.groups {
                        let a = keys[((2 * j + b / 32) * shape.groups + g) * 32 + b % 32];
                        let w = weights[((t / 32) * shape.groups + g) * 32 + t % 32];
                        sum += (!(a ^ w)).count_ones();
                    }
                    counts[count_index(shape.groups, j, b, t)] = sum;
                }
            }
        }
    }

    #[test]
    fn projection_requires_complete_lanes_and_an_aligned_supplied_ring() {
        const BITS: usize = LOW + 2;
        const WIDTH: usize = 1 << BITS;
        const LOG: usize = BITS + verifier::INITIAL_FOLDING_FACTOR;
        let mut ring = pcs::RingSwitchOpen {
            offset: 2 * WIDTH,
            claims: vec![pcs::RingSwitchClaim {
                suffix_point: vec![F192::ONE; BITS + 1],
                s_hat_v: Some(vec![F192::ZERO; ROWS]),
            }],
        };
        let supports = |r: &pcs::RingSwitchOpen| projection_point(3 * WIDTH, LOG, 3, r).is_some();
        // The second half of this aligned ring is implicitly all zero.
        assert_eq!(
            projection_point(3 * WIDTH, LOG, 3, &ring),
            Some(&[F192::ONE; BITS][..])
        );
        assert!(projection_point(3 * WIDTH - 1, LOG, 3, &ring).is_none());
        assert!(projection_point(3 * WIDTH, LOG, 2, &ring).is_none());
        assert!(projection_point(3 * WIDTH, LOG - 1, 6, &ring).is_none());
        assert!(projection_point(3 * WIDTH, usize::MAX, 3, &ring).is_none());
        for offset in [WIDTH - 1, WIDTH, 1 << LOG, usize::MAX] {
            ring.offset = offset;
            assert!(!supports(&ring));
        }
        ring.offset = 0;
        ring.claims[0].suffix_point.resize(BITS, F192::ONE);
        assert!(supports(&ring));
        for n in [BITS - 1, LOG + 1] {
            ring.claims[0].suffix_point.resize(n, F192::ONE);
            assert!(!supports(&ring));
        }
        ring.claims[0].suffix_point.resize(LOG, F192::ONE);
        assert!(supports(&ring));
        ring.claims.push(ring.claims[0].clone());
        assert!(!supports(&ring));
        ring.claims.pop();
        ring.claims[0].s_hat_v = Some(vec![F192::ONE; ROWS - 1]);
        assert!(!supports(&ring));
        ring.claims[0].s_hat_v = None;
        assert!(!supports(&ring));
        ring.claims.clear();
        assert!(!supports(&ring));
    }

    #[test]
    #[should_panic]
    fn rejects_incomplete_lane() {
        overlap::<7, _>(&[F64::ZERO; 511], &[F192::ONE; 9], emulate, || ());
    }

    #[test]
    fn early_projection_preserves_every_lane_and_callback() {
        let mut seed = 0x23456789abcdef01u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let point: Vec<_> = (0..10).map(|_| F192::new(next(), next(), next())).collect();
        let width = 1 << point.len();
        let mut stack: Vec<_> = (0..5 * width).map(|_| F64(next())).collect();
        stack[..width].fill(F64::ZERO);
        stack[width..2 * width].fill(F64(u64::MAX));
        let eq = eq_table_serial(&point);
        let expected: Vec<_> = stack
            .chunks_exact(width)
            .map(|lane| {
                let mut out = [F192::ZERO; ROWS];
                for (v, &w) in lane.iter().zip(&eq) {
                    for (b, acc) in out.iter_mut().enumerate() {
                        if v.0 >> b & 1 == 1 {
                            *acc += w;
                        }
                    }
                }
                out
            })
            .collect();
        let mut count = 0;
        let (value, got) = overlap::<7, _>(&stack, &point, emulate, || {
            count += 1;
            59
        });
        assert_eq!((value, count), (59, 1));
        assert_eq!(got, expected);
        if crosslink_sme::available() {
            let (_, got) = overlap::<7, _>(&stack, &point, crosslink_sme::plane_counts, || ());
            assert_eq!(got, expected);
        }
    }
}
