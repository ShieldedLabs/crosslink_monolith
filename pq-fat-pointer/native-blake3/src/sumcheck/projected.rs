//! Retain the bit-sliced witness instead of all adder inputs on the
//! complete Intel flat batch. Each later round needs only the XOR of
//! two halves. This commutes with the linear wiring of the supplied
//! witness, including the carries. The all-active IV cancels.

use super::{
    CARRY_BITS, F, Pair, PlaneSums, Reduction, USED_BITS, byte_tables, columns, early_curvature,
    folded_products, for_each_wire_at, packed_keys, paired_keys, round_two_reads_pairs, transpose,
};
use anyhow::Result;
use primitives::bit_fold::BitFold;
use primitives::multilinear::eq_table_serial;
use rayon::prelude::*;

type Plane = [u64; USED_BITS];
const _: () = assert!(USED_BITS.is_multiple_of(64));
const _: () = assert!(size_of::<Plane>().is_multiple_of(size_of::<F>()));
const _: () = assert!(4 * size_of::<Plane>() >= (USED_BITS + 1) * size_of::<F>());

// All four early rounds consume only the GFNI sums. Keep their gate
// pairs in a worker buffer while transposing straight into the cache.
fn prepare(
    read: &(impl Fn(usize, usize) -> u64 + Sync),
    planes: &mut [Plane],
    weights: &[F],
) -> Vec<PlaneSums> {
    let folds: Vec<_> = weights
        .par_chunks_exact(columns::GATES)
        .map(BitFold::new)
        .collect();
    planes
        .par_iter_mut()
        .enumerate()
        .with_min_len(8)
        .map_init(
            || vec![[0; 2]; CARRY_BITS],
            |scratch, (i, bits)| {
                for (word, dst) in bits.as_chunks_mut::<64>().0.iter_mut().enumerate() {
                    *dst = core::array::from_fn(|lane| read(64 * i + lane, word));
                    transpose(dst);
                }
                columns::plane(bits, u64::MAX, scratch, &folds, weights)
            },
        )
        .collect()
}

// For 128 calls this projects four 16-bit differences, two 32-bit
// differences, or one 64-bit difference into one gate evaluation.
// In the first case the groups are interleaved (a0, b0, a1, b1).
fn difference<const WIDTH: usize>(a: &Plane, b: &Plane, dst: &mut [Pair]) {
    let read = |i: usize| {
        let (x, y) = (a[i], b[i]);
        match WIDTH {
            16 => {
                ((x ^ (x >> 16)) & 0x0000_ffff_0000_ffff)
                    | ((y ^ (y << 16)) & 0xffff_0000_ffff_0000)
            }
            32 => {
                ((x ^ (x >> 32)) & 0x0000_0000_ffff_ffff)
                    | ((y ^ (y << 32)) & 0xffff_ffff_0000_0000)
            }
            64 => x ^ y,
            _ => unreachable!(),
        }
    };
    for_each_wire_at(read, 0u64, |i, g| {
        if i < CARRY_BITS {
            dst[i] = [g.x, g.y];
        }
    });
}

fn late(planes: &[Plane], weights: &[F], point: &[F], pairs: usize) -> Vec<F> {
    let eq = eq_table_serial(point);
    let width = eq.len();
    let span = if width == 128 { 4 } else { 2 };
    let outputs = span * 32 / width;
    let mut out = vec![F::ZERO; pairs];
    let tables = if width < 64 {
        byte_tables(&eq)
    } else {
        Vec::new()
    };
    let fold = (width >= 64).then(|| BitFold::new(&eq));
    let zeros = vec![[0; 2]; CARRY_BITS];
    // Every group is complete. Any remaining domain slots are zero.
    let live = planes.len() / span * outputs;
    out[..live]
        .par_chunks_exact_mut(outputs)
        .zip_eq(planes.par_chunks_exact(span))
        .with_min_len(8)
        .for_each_init(
            || vec![[0; 2]; CARRY_BITS * (span / 2)],
            |tmp, (dst, p)| match width {
                16 => {
                    difference::<16>(&p[0], &p[1], tmp);
                    let t = tables.as_slice().try_into().unwrap();
                    dst[..2].copy_from_slice(&paired_keys(tmp, weights, t, u64::to_le_bytes));
                    dst[2..].copy_from_slice(&paired_keys(tmp, weights, t, |v| {
                        (v >> 16).to_le_bytes()
                    }));
                }
                32 => {
                    difference::<32>(&p[0], &p[1], tmp);
                    let t = tables.as_slice().try_into().unwrap();
                    dst[0] = packed_keys::<4>(tmp, weights, t, u64::to_le_bytes);
                    dst[1] = packed_keys::<4>(tmp, weights, t, |v| (v >> 32).to_le_bytes());
                }
                64 => {
                    difference::<64>(&p[0], &p[1], tmp);
                    dst[0] =
                        folded_products::<8>(&[tmp, &zeros], weights, 0, fold.as_ref().unwrap());
                }
                128 => {
                    let (a, b) = tmp.split_at_mut(CARRY_BITS);
                    difference::<64>(&p[0], &p[2], a);
                    difference::<64>(&p[1], &p[3], b);
                    dst[0] = folded_products::<16>(
                        &[a, b, &zeros, &zeros],
                        weights,
                        0,
                        fold.as_ref().unwrap(),
                    );
                }
                _ => unreachable!(),
            },
        );
    out
}

pub(super) fn rounds(
    read: &(impl Fn(usize, usize) -> u64 + Sync),
    call_log: usize,
    storage: &mut [u64],
    reduction: &mut Reduction,
    advance: &mut impl FnMut(&mut Reduction, Vec<F>) -> Result<F>,
) -> Result<()> {
    let (planes, rest) = storage.as_chunks_mut::<USED_BITS>();
    assert!(rest.is_empty() && planes.len().is_multiple_of(4));
    let mut columns = prepare(read, planes, &reduction.weights[..CARRY_BITS]);
    assert!(!round_two_reads_pairs(&columns));
    let empty = vec![&[] as &[Pair]; columns.len()];
    for i in 0..4 {
        let pairs = 1 << (call_log - i - 1);
        let d = early_curvature(
            &mut columns,
            &empty,
            &reduction.weights[..CARRY_BITS],
            &reduction.point,
            pairs,
        );
        advance(reduction, d)?;
    }
    drop(columns);
    for i in 4..8 {
        let d = late(
            planes,
            &reduction.weights[..CARRY_BITS],
            &reduction.point,
            1 << (call_log - i - 1),
        );
        advance(reduction, d)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::for_each_wire;
    use crate::sumcheck::{LowMemory, curvature, prove_inner};
    use crate::{Call, compress, engine::try_witness};
    use fiat_shamir_prover::ProverState;

    fn field(i: usize) -> F {
        let x = (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        F::new(x ^ 277, x.rotate_left(19), x.rotate_right(13))
    }

    // No assumption of valid carries is needed for the linear map.
    #[test]
    fn all_projected_operands_and_padded_curvatures_match() {
        let mut bits = vec![0u64; 4 * USED_BITS];
        let mut seed = 0x1319_8a2e_0370_7344;
        for v in &mut bits[USED_BITS..] {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            *v = seed;
        }
        let planes = bits.as_chunks::<USED_BITS>().0;
        let mut pairs = vec![[0; 2]; 4 * CARRY_BITS];
        for (p, chunk) in planes.iter().zip(pairs.chunks_exact_mut(CARRY_BITS)) {
            for_each_wire(p, u64::MAX, |i, g| {
                if i < CARRY_BITS {
                    chunk[i] = [g.x, g.y];
                }
            });
        }
        let mut raw: Vec<_> = pairs.chunks_exact(CARRY_BITS).collect();
        let mut scratch = vec![[u64::MAX; 2]; CARRY_BITS];
        for width in [16, 32, 64] {
            match width {
                16 => difference::<16>(&planes[0], &planes[1], &mut scratch),
                32 => difference::<32>(&planes[0], &planes[1], &mut scratch),
                _ => difference::<64>(&planes[0], &planes[1], &mut scratch),
            }
            for (i, pair) in scratch.iter().enumerate() {
                for lane in 0..2 {
                    let halves = |plane: usize, shift: usize| {
                        let x = raw[plane][i][lane] >> shift;
                        (x ^ (x >> width)) & ((1u64 << width) - 1)
                    };
                    let want = match width {
                        16 => {
                            halves(0, 0)
                                | halves(1, 0) << 16
                                | halves(0, 32) << 32
                                | halves(1, 32) << 48
                        }
                        32 => halves(0, 0) | halves(1, 0) << 32,
                        _ => raw[0][i][lane] ^ raw[1][i][lane],
                    };
                    assert_eq!(pair[lane], want, "width={width}, gate={i}, side={lane}");
                }
            }
        }
        let zero = vec![[0; 2]; CARRY_BITS];
        raw.resize(16, &zero);
        let weights = (0..CARRY_BITS).map(field).collect::<Vec<_>>();
        for p in [
            [F::ZERO; 7],
            [F::ONE; 7],
            core::array::from_fn(|i| field(i + 181)),
        ] {
            for round in 4..8 {
                let count = 1 << (10 - round - 1);
                let want = curvature(&raw, &weights, &p[..round], count, 257);
                assert_eq!(late(planes, &weights, &p[..round], count), want);
            }
        }
    }

    #[test]
    fn transcript_rows_and_claim_agree_on_a_partial_domain() -> Result<()> {
        const ACTIVE: usize = 5 * 256;
        const STRIDE: usize = 2048;
        let mut strips = vec![[0; 64]; 3 * STRIDE];
        for i in 0..ACTIVE {
            let mut call: Call =
                core::array::from_fn(|j| ((i * 36 + j) as u32).wrapping_mul(0x9e37_79b9));
            call[24..28].copy_from_slice(&[i as u32, 0, 64, 27]);
            let digest = compress(call[..28].try_into().unwrap());
            call[28..].copy_from_slice(&digest);
            let record = try_witness(&call).unwrap();
            for s in 0..3 {
                strips[s * STRIDE + i].copy_from_slice(&record[s * 64..][..64]);
            }
        }
        let run = |width: usize| -> Result<_> {
            let mut storage = vec![[u64::MAX; 2]; ACTIVE / 64 * width];
            let mut ps = ProverState::from_label(b"transposed witness");
            let ((r, all), rows) = prove_inner(
                |msg| {
                    ps.add_scalars(msg);
                    ps.sample()
                },
                |i, j| strips[i + j / 64 * STRIDE][j % 64],
                Some((&strips, STRIDE)),
                ACTIVE,
                11,
                Some(10),
                &mut storage,
                LowMemory {
                    dense_log: 8,
                    recompute_pairs: false,
                },
            )?;
            Ok((
                ps.into_proof(),
                all,
                r.claim(),
                r.point,
                rows.blocks,
                rows.folded,
            ))
        };
        assert_eq!(run(CARRY_BITS)?, run(USED_BITS / 2)?);
        Ok(())
    }
}
