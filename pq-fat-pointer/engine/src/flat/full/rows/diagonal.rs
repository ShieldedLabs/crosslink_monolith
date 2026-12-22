//! For each signer sum the 192-bit field weights selected by its bit gates.
//! One SME plane holds 256 rows plus the kernel's four extra key lanes.
use super::*;
use crosslink_sme::{KEY_WORDS, Shape, TAIL_BITS, WEIGHT_BITS, count_index, tail_count_index};

pub(super) const LANES: usize = 64 * KEY_WORDS + TAIL_BITS;

// Gate i contributes exactly when its stored byte equals one. Multiplication
// gathers the eight low bits of the comparison bytes into the high byte.
fn mask(bits: &[u8]) -> u32 {
    let (groups, tail) = bits.as_chunks::<8>();
    let mut bytes = [0; 4];
    for (dst, group) in bytes.iter_mut().zip(groups) {
        let x = u64::from_le_bytes(group.map(|b| u8::from(b == 1)));
        *dst = (x.wrapping_mul(0x0102_0408_1020_4080) >> 56) as u8;
    }
    if !tail.is_empty() {
        for (j, &v) in tail.iter().enumerate() {
            bytes[groups.len()] |= u8::from(v == 1) << j;
        }
    }
    u32::from_le_bytes(bytes)
}

// Transpose once per child. Each u32 holds one weight bit across 32 gates.
// The XNOR correction includes the last group's zero-padded gates.
fn prepare(shape: Shape, weights: &[F]) -> (Vec<u32>, [u32; WEIGHT_BITS]) {
    let mut table = vec![0u32; shape.weights_len()];
    let mut corr = [0u32; WEIGHT_BITS];
    for (g, group) in weights.chunks(32).enumerate() {
        for (j, octet) in group.chunks(8).enumerate() {
            for limb in 0..3 {
                let mut input = [0; 64];
                for (dst, w) in input.as_chunks_mut::<8>().0.iter_mut().zip(octet) {
                    *dst = w.to_limbs()[limb].to_le_bytes();
                }
                let mut cols = [0; 64];
                primitives::bits::bit_transpose_64bytes(&input, &mut cols);
                for (b, byte) in cols.into_iter().enumerate() {
                    let t = 64 * limb + b;
                    table[((t / 32) * shape.groups + g) * 32 + t % 32] |=
                        u32::from(byte) << (8 * j);
                    corr[t] += byte.count_ones();
                }
            }
        }
    }
    (
        table,
        corr.map(|x| x.wrapping_sub(32 * shape.groups as u32)),
    )
}

fn index(shape: Shape, row: usize, bit: usize) -> usize {
    if row < 256 {
        count_index(shape.groups, row / 64, row % 64, bit)
    } else {
        tail_count_index(row - 256, bit)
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

pub(super) fn sums(
    rows: &[Products],
    weights: &[F],
    kernel: impl Fn(Shape, &[u32], &[u32], &[u32], &mut [u32]) + Sync,
) -> Vec<F> {
    let shape = Shape {
        groups: weights.len().div_ceil(32),
    };
    let (table, corr) = prepare(shape, weights);
    let mut out = vec![F::ZERO; rows.len()];
    out.par_chunks_mut(LANES)
        .zip_eq(rows.par_chunks(LANES))
        .for_each(|(dst, plane)| {
            let mut keys = vec![0; shape.keys_len()];
            let mut tail = vec![0; shape.tail_len()];
            let mut totals = [0u32; LANES];
            for (i, row) in plane.iter().enumerate() {
                for (g, gates) in row.bits.chunks(32).enumerate() {
                    let bits = mask(gates);
                    if i < 256 {
                        keys[((i / 32) * shape.groups + g) * 32 + i % 32] = bits;
                    } else {
                        tail[g * 16 + i - 256] = bits;
                    }
                    totals[i] += bits.count_ones();
                }
            }
            let mut counts = vec![0; shape.counts_len()];
            kernel(shape, &keys, &tail, &table, &mut counts);
            for (i, value) in dst.iter_mut().enumerate() {
                let mut limbs = [0u64; 3];
                for t in (0..WEIGHT_BITS).step_by(16) {
                    let at = index(shape, i, t);
                    let bits = row_parities(
                        counts[at..at + 16].try_into().unwrap(),
                        totals[i],
                        corr[t..t + 16].try_into().unwrap(),
                    );
                    limbs[t / 64] |= u64::from(bits) << (t % 64);
                }
                *value = F::new(limbs[0], limbs[1], limbs[2]);
            }
        });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Emulate BMOPA's XNOR counts on raw kernel buffers, so Linux exercises
    // the same packing, group padding, output strides and correction.
    fn emulate(shape: Shape, keys: &[u32], tail: &[u32], weights: &[u32], counts: &mut [u32]) {
        for i in 0..LANES {
            for t in 0..WEIGHT_BITS {
                let mut count = 0;
                for g in 0..shape.groups {
                    let a = if i < 256 {
                        keys[(i / 32 * shape.groups + g) * 32 + i % 32]
                    } else {
                        tail[16 * g + i - 256]
                    };
                    let b = weights[(t / 32 * shape.groups + g) * 32 + t % 32];
                    count += (!(a ^ b)).count_ones();
                }
                counts[index(shape, i, t)] = count;
            }
        }
    }

    #[test]
    fn sme_diagonal_matches_cpu_for_padded_rows_and_gate_tails() {
        let mut seed = 0x4c27_8169_c309_342du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for (n, k) in [
            (1usize, 1usize),
            (257, 31),
            (259, 32),
            (261, 33),
            (513, 65),
            (260, 513),
        ] {
            let weights: Vec<_> = (0..k).map(|_| F::new(next(), next(), next())).collect();
            let rows: Vec<_> = (0..n)
                .map(|i| Products {
                    bits: (0..k)
                        .map(|j| match i {
                            0 => 1,
                            1 => 0,
                            2 => [2, 3, 255][j % 3],
                            _ => (next() & 1) as u8,
                        })
                        .collect(),
                    ..Default::default()
                })
                .collect();
            let expected = diagonal_cpu(&rows, &weights);
            assert_eq!(
                sums(&rows, &weights, emulate),
                expected,
                "{n} rows, {k} gates"
            );
            #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
            if crosslink_sme::available() {
                assert_eq!(sums(&rows, &weights, crosslink_sme::plane_counts), expected);
            }
            assert_eq!(diagonal_sums(&rows, &weights), expected);
        }
    }
}
