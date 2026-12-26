use super::{Call, hash_block};

const BINOMIAL: [[u64; 24]; 64] = {
    let mut c = [[0; 24]; 64];
    c[0][0] = 1;
    let mut n = 1;
    while n < 64 {
        c[n][0] = 1;
        let mut k = 1;
        while k < 24 {
            c[n][k] = c[n - 1][k - 1] + c[n - 1][k];
            k += 1;
        }
        n += 1;
    }
    c
};

fn place(out: &mut [u8; 64], mut available: usize, digit: u8, mut k: usize, mut rank: u64) {
    let mut j = 64;
    while k > 0 && j > 0 {
        j -= 1;
        if out[j] == 4 {
            available -= 1;
            let term = BINOMIAL[available][k];
            if term <= rank {
                rank -= term;
                out[j] = digit;
                k -= 1;
            }
        }
    }
    debug_assert_eq!((rank, k), (0, 0));
}

pub fn digits(digest: u128) -> [u8; 64] {
    let mut out = [4; 64];
    place(&mut out, 64, 0, 23, (digest & ((1 << 57) - 1)) as u64);
    place(
        &mut out,
        41,
        1,
        14,
        ((digest >> 57) & ((1 << 35) - 1)) as u64,
    );
    place(
        &mut out,
        27,
        2,
        12,
        ((digest >> 92) & ((1 << 24) - 1)) as u64,
    );
    place(&mut out, 15, 3, 9, (digest >> 116) as u64);
    out
}

pub fn wots(
    h: &mut Vec<Call>,
    key: [u32; 8],
    node: [u32; 4],
    base: u64,
    pk_base: u64,
    sig: &[u8],
) -> [u32; 4] {
    let digest = node
        .into_iter()
        .rev()
        .fold(0u128, |n, w| (n << 32) | u128::from(w));
    let ds = digits(digest);
    let mut nodes = [[0u32; 4]; 64];
    for (c, d) in ds.into_iter().enumerate() {
        let mut x: [u32; 4] = core::array::from_fn(|j| {
            u32::from_le_bytes(sig[16 * c + 4 * j..][..4].try_into().unwrap())
        });
        for step in 4 - u64::from(d)..4 {
            let mut block = [0; 16];
            block[..4].copy_from_slice(&x);
            let counter = base | ((c as u64) << 2) | step;
            x.copy_from_slice(&hash_block(h, key, block, counter, 16)[..4]);
        }
        nodes[c] = x;
    }

    for (level, groups) in [16, 4, 1].into_iter().enumerate() {
        for group in 0..groups {
            let block = core::array::from_fn(|i| nodes[4 * group + i / 4][i % 4]);
            let counter = pk_base | ((level as u64) << 4) | group as u64;
            nodes[group].copy_from_slice(&hash_block(h, key, block, counter, 64)[..4]);
        }
    }
    nodes[0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unranking_round_trips_at_slice_boundaries() {
        for bit in 0..128 {
            for mut digest in [1u128 << bit, (1u128 << bit) - 1, !(1u128 << bit), u128::MAX] {
                let ds = digits(digest);
                for (digit, (count, bits)) in [(23, 57), (14, 35), (12, 24), (9, 12)]
                    .into_iter()
                    .enumerate()
                {
                    // Sum ordinary exponents in the same order as the guest.
                    let mut rank = 0u128;
                    let mut picked = 0;
                    for (pos, &d) in ds.iter().filter(|&&d| d as usize >= digit).enumerate() {
                        if d as usize == digit {
                            picked += 1;
                            rank += u128::from(BINOMIAL[pos][picked]);
                        }
                    }
                    assert_eq!(picked, count);
                    assert_eq!(rank, digest & ((1 << bits) - 1));
                    digest >>= bits;
                }
                assert_eq!(ds.iter().map(|d| u16::from(*d)).sum::<u16>(), 89);
            }
        }
    }
}
