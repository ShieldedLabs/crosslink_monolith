//! Standard BLAKE3 on little-endian base words. All lengths, counters and
//! flags are fixed by the public statement and verifier schedule.
use super::*;

pub(super) type H<'a> = [W<'a>; 4];
pub(super) type Block<'a> = [W<'a>; 8];

const START: u64 = 1;
const END: u64 = 2;
const PARENT: u64 = 4;
const ROOT: u64 = 8;
const KEYED: u64 = 16;
const CONTEXT: u64 = 32;
const MATERIAL: u64 = 64;

pub(super) fn constant<'a>(b: &'a Builder, bytes: &[u8; 32]) -> H<'a> {
    words(bytes).map(|x| b.num(x))
}

pub(super) fn pair<'a>(left: H<'a>, right: H<'a>) -> Block<'a> {
    let [a, b, c, d] = left;
    let [e, f, g, h] = right;
    [a, b, c, d, e, f, g, h]
}

pub(super) fn low(x: Block<'_>) -> H<'_> {
    *x.first_chunk().unwrap()
}

fn call<'a>(cv: H<'a>, m: Block<'a>, counter: u64, count: usize, flags: u64) -> Block<'a> {
    let b = cv[0].builder();
    let mut io = [b.zero(); 14];
    io[..4].copy_from_slice(&cv);
    io[4..12].copy_from_slice(&m);
    io[12] = b.num(counter);
    io[13] = b.num(count as u64 | (flags << 32));
    b.compress(io)
}

/// Both roster derivation contexts are public and fit a single block.
/// The material is 88 bytes for a leaf or 64 for an internal node.
pub(super) fn roster<'a>(bytes: &[W<'a>]) -> H<'a> {
    let b = bytes[0].builder();
    let ctx: &[u8] = match bytes.len() {
        11 => b"crosslink_zkp_epoch 2026-12-18 roster leaf v1",
        8 => b"crosslink_zkp_epoch 2026-12-18 roster node v1",
        _ => unreachable!(),
    };
    let mut buf = [0; 64];
    buf[..ctx.len()].copy_from_slice(ctx);
    let mut public = [0; 28];
    public[..8].copy_from_slice(&[
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ]);
    for (w, a) in public[8..24].iter_mut().zip(buf.as_chunks::<4>().0) {
        *w = u32::from_le_bytes(*a);
    }
    public[26] = ctx.len() as u32;
    public[27] = (CONTEXT | START | END | ROOT) as u32;
    let key = native_blake3::compress(&public).map(u32::to_le_bytes);
    let mut cv = constant(b, key.as_flattened().first_chunk().unwrap());
    let last = bytes.len().div_ceil(8) - 1;
    for (j, chunk) in bytes.chunks(8).enumerate() {
        let mut m = [b.zero(); 8];
        m[..chunk.len()].copy_from_slice(chunk);
        let flags = MATERIAL
            | if j == 0 { START } else { 0 }
            | if j == last { END | ROOT } else { 0 };
        cv = low(call(cv, m, 0, chunk.len() * 8, flags));
    }
    cv
}

/// One nonempty chunk with complete blocks. Needed for transcript frames,
/// WHIR leaf images and ordered pairs of Merkle children.
pub(super) fn keyed<'a>(key: &[u8; 32], input: &[Block<'a>]) -> Block<'a> {
    assert!((1..=16).contains(&input.len()));
    let mut cv = constant(input[0][0].builder(), key);
    for (j, &m) in input.iter().enumerate() {
        let flags = proof_hash::flags(j == 0, j + 1 == input.len());
        let x = call(cv, m, 0, 64, u64::from(flags));
        if j + 1 == input.len() {
            return x;
        }
        cv = low(x);
    }
    unreachable!()
}

fn subtree<'a>(key: H<'a>, data: &[W<'a>], len: usize, counter: u64, root: bool) -> H<'a> {
    debug_assert_eq!(data.len(), len.div_ceil(8));
    let root_flag = if root { ROOT } else { 0 };
    if len > 1024 {
        let left = len.next_power_of_two() / 2;
        let l = subtree(key, &data[..left / 8], left, counter, false);
        let r = subtree(
            key,
            &data[left / 8..],
            len - left,
            counter + (left / 1024) as u64,
            false,
        );
        return low(call(key, pair(l, r), 0, 64, KEYED | PARENT | root_flag));
    }
    let mut cv = key;
    for (j, chunk) in data.chunks(8).enumerate() {
        let mut m = [key[0].builder().zero(); 8];
        m[..chunk.len()].copy_from_slice(chunk);
        let used = (len - j * 64).min(64);
        let flags = KEYED
            | if j == 0 { START } else { 0 }
            | if j * 64 + used == len {
                END | root_flag
            } else {
                0
            };
        cv = low(call(cv, m, counter, used, flags));
    }
    cv
}

/// The v5 statement is 238 bytes. Its last word ends after byte six.
/// A constrained split moves the next two bytes into the same word. The
/// final high 16 bits are zero, including at BLAKE3 block boundaries.
pub(super) fn seed<'a>(
    b: &'a Builder,
    public: &[u8; 238],
    suffix: &[W<'a>],
    s: &mut Session<'_, '_>,
) -> Result<H<'a>> {
    let mut data = Vec::with_capacity(30 + suffix.len());
    let (chunks, rest) = public.as_chunks::<8>();
    data.extend(chunks.iter().map(|x| b.num(u64::from_le_bytes(*x))));
    let mut last = [0; 8];
    last[..6].copy_from_slice(rest);
    let mut carry = b.num(u64::from_le_bytes(last));
    let low: Vec<_> = suffix.iter().map(|w| b.word(w.base() & 0xffff)).collect();
    align::check(s, suffix, &low)?;
    let inv = F::new(F64(1 << 16).inv().0, 0, 0);
    for (&w, &v) in suffix.iter().zip(&low) {
        data.push(carry + v.scale(F::new(1 << 48, 0, 0)));
        carry = (w + v).scale(inv);
    }
    data.push(carry);
    Ok(subtree(
        constant(b, &proof_hash::STATEMENT),
        &data,
        238 + suffix.len() * 8,
        0,
        true,
    ))
}
