//! BLAKE3 for one block of whole words, which is every hash that BLINCS makes for a vote.

pub(super) const IV: [u32; 8] = [
    0x6A09_E667,
    0xBB67_AE85,
    0x3C6E_F372,
    0xA54F_F53A,
    0x510E_527F,
    0x9B05_688C,
    0x1F83_D9AB,
    0x5BE0_CD19,
];
/// CHUNK_START, CHUNK_END and ROOT.
pub(super) const PLAIN: u32 = 0x0b;
/// The same with KEYED_HASH.
pub(super) const KEYED: u32 = 0x1b;

#[inline(always)]
fn g(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize, x: u32, y: u32) {
    s[a] = s[a].wrapping_add(s[b]).wrapping_add(x);
    s[d] = (s[d] ^ s[a]).rotate_right(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_right(12);
    s[a] = s[a].wrapping_add(s[b]).wrapping_add(y);
    s[d] = (s[d] ^ s[a]).rotate_right(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_right(7);
}

#[inline(always)]
fn round(s: &mut [u32; 16], m: &[u32; 16]) {
    g(s, 0, 4, 8, 12, m[0], m[1]);
    g(s, 1, 5, 9, 13, m[2], m[3]);
    g(s, 2, 6, 10, 14, m[4], m[5]);
    g(s, 3, 7, 11, 15, m[6], m[7]);
    g(s, 0, 5, 10, 15, m[8], m[9]);
    g(s, 1, 6, 11, 12, m[10], m[11]);
    g(s, 2, 7, 8, 13, m[12], m[13]);
    g(s, 3, 4, 9, 14, m[14], m[15]);
}

#[inline(always)]
fn permute(m: &[u32; 16]) -> [u32; 16] {
    [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8].map(|i| m[i])
}

// Generate one routine per block length. Keep zero message words constant and
// avoid a dynamic permutation in each round on the native verifier.
#[inline(never)]
pub(super) fn compress<const N: usize>(
    key: &[u32; 8],
    block: &[u32; N],
    counter: u64,
    flags: u32,
) -> [u32; 8] {
    let mut s = [0; 16];
    s[..8].copy_from_slice(key);
    s[8..12].copy_from_slice(&IV[..4]);
    s[12] = counter as u32;
    s[13] = (counter >> 32) as u32;
    s[14] = (4 * N) as u32;
    s[15] = flags;
    let mut m = [0; 16];
    m[..N].copy_from_slice(block);
    round(&mut s, &m);
    m = permute(&m);
    round(&mut s, &m);
    m = permute(&m);
    round(&mut s, &m);
    m = permute(&m);
    round(&mut s, &m);
    m = permute(&m);
    round(&mut s, &m);
    m = permute(&m);
    round(&mut s, &m);
    m = permute(&m);
    round(&mut s, &m);
    core::array::from_fn(|i| s[i] ^ s[i + 8])
}
