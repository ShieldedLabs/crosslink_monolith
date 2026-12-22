//! Dependency-free signer geometry and sample position decoding for the v5 walk.
//! Kept separate so Charon can translate the production function directly.

pub const CALLS_PER_SIGNER: usize = 561;

/// (log_calls, block_log, groups, high_log, mu, lanes), in protocol order.
pub type Geometry = (usize, usize, usize, usize, usize, usize);

/// Both callers have x >= 2, so this is exactly (x - 1).ilog2() + 1.
fn ceil_log(x: usize) -> usize {
    (usize::BITS - (x - 1).leading_zeros()) as usize
}

fn at_least_ten(x: usize) -> usize {
    if x < 10 { 10 } else { x }
}

pub fn shape(n: usize) -> Option<Geometry> {
    if n == 0 {
        return None;
    }
    if n > 1024 {
        return None;
    }
    let calls = CALLS_PER_SIGNER * n;
    let log = at_least_ten(ceil_log(calls));
    let block = at_least_ten(log - 4);
    let groups = calls.div_ceil(1 << block);
    let strips = 3 * groups;
    let high = ceil_log(strips);
    let mu = block + 6 + high;
    let lanes = strips * (1 << (6 - high));
    Some((log, block, groups, high, mu, lanes))
}

/// A 64-bit position can straddle at most two consecutive limbs. A 128-bit
/// mask keeps depth = 64 valid even with overflow checks enabled.
#[inline]
fn window(lo: u64, hi: u64, shift: usize, depth: usize) -> u64 {
    let pair = (lo as u128) + ((hi as u128) << 64);
    ((pair >> shift) & ((1u128 << depth) - 1)) as u64
}

/// Extract the j-th complete little-endian group from one sampled scalar.
/// Check j before multiplying. Incomplete high bits are never sampled.
#[inline]
pub fn position(x: (u64, u64, u64), depth: usize, j: usize) -> Option<u64> {
    if depth == 0 || depth > 64 || j >= 192 / depth {
        return None;
    }
    let start = j * depth;
    if start < 64 {
        Some(window(x.0, x.1, start, depth))
    } else if start < 128 {
        Some(window(x.1, x.2, start - 64, depth))
    } else {
        Some(window(x.2, 0, start - 128, depth))
    }
}

/// One native sample, returned as three low-first 64-bit limbs.
pub trait Sampler {
    fn sample_words(&mut self) -> (u64, u64, u64);
}

#[cfg_attr(test, derive(Debug, PartialEq))]
pub enum PositionError {
    Depth,
    Index,
}

#[inline]
fn append(out: &mut Vec<u64>, x: (u64, u64, u64), depth: usize, size: usize) -> bool {
    let mut j = 0;
    while j < size {
        match position(x, depth, j) {
            Some(q) => out.push(q),
            None => return false,
        }
        j += 1;
    }
    true
}

/// Sample once per batch, storing exactly count positions in order.
/// The last draw may contribute fewer than a full batch.
#[inline]
pub fn positions<R: Sampler>(
    t: &mut R,
    depth: usize,
    count: usize,
) -> Result<Vec<u64>, PositionError> {
    if depth == 0 || depth > 64 {
        return Err(PositionError::Depth);
    }
    let batch = 192 / depth;
    let mut draws = count.div_ceil(batch);
    let mut out = Vec::with_capacity(count);
    while draws > 0 {
        let x = t.sample_words();
        let left = count - out.len();
        let take = if left < batch { left } else { batch };
        if !append(&mut out, x, depth, take) {
            return Err(PositionError::Index);
        }
        draws -= 1;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{position, shape};

    #[test]
    fn matches_original_walk_for_every_signer_count() {
        // Keep the original ilog2-based walk as a separate oracle.
        const CALLS: usize = 561;
        for n in 1..=1024 {
            let log = ((CALLS * n - 1).ilog2() as usize + 1).max(10);
            let block = (log - 4).max(10);
            let groups = (CALLS * n).div_ceil(1 << block);
            let high = (3 * groups - 1).ilog2() as usize + 1;
            let mu = block + 6 + high;
            let lanes = 3 * groups * (1 << (6 - high));
            assert_eq!(
                shape(n),
                Some((log, block, groups, high, mu, lanes)),
                "n={n}"
            );
        }
    }

    #[test]
    fn rejects_before_multiplying_out_of_range_counts() {
        for n in [0, 1025, usize::MAX / 561 + 1, usize::MAX] {
            assert_eq!(shape(n), None, "n={n}");
        }
    }

    fn bitwise(x: (u64, u64, u64), depth: usize, j: usize) -> u64 {
        let mut bytes = [0u8; 24];
        bytes[..8].copy_from_slice(&x.0.to_le_bytes());
        bytes[8..16].copy_from_slice(&x.1.to_le_bytes());
        bytes[16..].copy_from_slice(&x.2.to_le_bytes());
        let mut q = 0u64;
        for k in 0..depth {
            let i = j * depth + k;
            q |= u64::from(bytes[i / 8] >> (i % 8) & 1) << k;
        }
        q
    }

    #[test]
    fn position_matches_bitwise_reader_for_every_depth_and_index() {
        let mut state = 0x80ff_0123_4567_89abu64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let fixed = [
            (0, 0, 0),
            (u64::MAX, u64::MAX, u64::MAX),
            (1 << 63, 1, 1 << 63),
        ];
        let walking = (0..192).map(|bit| {
            let mut words = [0u64; 3];
            words[bit / 64] = 1 << (bit % 64);
            (words[0], words[1], words[2])
        });
        let random = (0..256).map(|_| (next(), next(), next()));
        for x in fixed.into_iter().chain(walking).chain(random) {
            for depth in 1..=64 {
                for j in 0..(192 / depth) {
                    assert_eq!(
                        position(x, depth, j),
                        Some(bitwise(x, depth, j)),
                        "words={x:?}, depth={depth}, j={j}"
                    );
                }
                assert_eq!(position(x, depth, 192 / depth), None);
                assert_eq!(position(x, depth, usize::MAX), None);
            }
        }
    }

    #[test]
    fn position_rejects_invalid_depths_and_preserves_duplicates() {
        for depth in [0, 65, 192, usize::MAX] {
            assert_eq!(position((1, 2, 3), depth, 0), None);
            assert_eq!(position((1, 2, 3), depth, usize::MAX), None);
        }
        let x = (0xf0f0_f0f0_f0f0_f0f0, 0x1212_1212_1212_1212, 0x9a);
        let results = (0..17)
            .map(|j| position(x, 8, j).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            results,
            [
                0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0x12, 0x12, 0x12, 0x12, 0x12, 0x12,
                0x12, 0x12, 0x9a
            ]
        );
    }

    struct Transcript(usize);
    impl super::Sampler for Transcript {
        fn sample_words(&mut self) -> (u64, u64, u64) {
            let i = self.0;
            self.0 += 1;
            scripted(i)
        }
    }

    fn scripted(i: usize) -> (u64, u64, u64) {
        if i % 5 < 2 {
            return (0, 0, 0);
        }
        let a = (i as u64).wrapping_mul(0xfedc_ba98_7654_3211);
        (a, !a, a.rotate_left(19))
    }

    #[test]
    fn position_batches_preserve_draws_and_repeats() {
        for depth in 1..=64 {
            let batch = 192 / depth;
            for count in 0..=226 {
                let mut t = Transcript(0);
                let got = super::positions(&mut t, depth, count).unwrap();
                assert_eq!(t.0, count.div_ceil(batch));
                assert_eq!(got.len(), count);
                for (i, q) in got.into_iter().enumerate() {
                    assert_eq!(q, bitwise(scripted(i / batch), depth, i % batch));
                }
            }
        }
    }

    #[test]
    fn invalid_depth_rejects_before_drawing_or_reserving() {
        for d in [0, 65, 192, usize::MAX] {
            for c in [0, 1, 226, usize::MAX] {
                let mut t = Transcript(0);
                assert_eq!(
                    super::positions(&mut t, d, c),
                    Err(super::PositionError::Depth)
                );
                assert_eq!(t.0, 0);
            }
        }
    }
}
