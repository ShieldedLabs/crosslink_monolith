//! Scalar references, written from the definitions and not from the kernels.

// ---------------------------------------------------------------- BLAKE3

pub const IV: [u32; 8] = [
    0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19,
];
const PERMUTATION: [usize; 16] = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
pub const CHUNK_START: u32 = 1;
pub const CHUNK_END: u32 = 2;
pub const ROOT: u32 = 8;
pub const KEYED_HASH: u32 = 16;

/// The message word order of round `r`: the BLAKE3 permutation applied `r` times.
pub fn schedule(r: usize) -> [usize; 16] {
    let mut s: [usize; 16] = core::array::from_fn(|i| i);
    for _ in 0..r {
        s = core::array::from_fn(|i| s[PERMUTATION[i]]);
    }
    s
}

/// One adder with its carry-out bits: `sum = a ^ b ^ (carry << 1)`.
fn add(a: u32, b: u32) -> (u32, u32) {
    let s = a.wrapping_add(b);
    (s, (a & b) | ((a ^ b) & !s))
}

/// The BLAKE3 compression's first eight output words, and the carry word of each of its
/// 336 adders in the order round, column/diagonal pass, G index, adder within G.
pub fn compress_carries(cv: &[u32; 8], m: &[u32; 16], counter: u64, len: u32, flags: u32) -> ([u32; 8], [u32; 336]) {
    let mut v = [0u32; 16];
    v[..8].copy_from_slice(cv);
    v[8..12].copy_from_slice(&IV[..4]);
    v[12] = counter as u32;
    v[13] = (counter >> 32) as u32;
    v[14] = len;
    v[15] = flags;
    let mut carries = [0u32; 336];
    for r in 0..7 {
        let s = schedule(r);
        for pass in 0..2 {
            for g in 0..4 {
                let (a, b, c, d) = if pass == 0 {
                    (g, 4 + g, 8 + g, 12 + g)
                } else {
                    (g, 4 + (g + 1) % 4, 8 + (g + 2) % 4, 12 + (g + 3) % 4)
                };
                let adder = r * 48 + pass * 24 + g * 6;
                let (m0, m1) = (m[s[8 * pass + 2 * g]], m[s[8 * pass + 2 * g + 1]]);
                let mut k = 0;
                let mut plus = |x: u32, y: u32| {
                    let (sum, carry) = add(x, y);
                    carries[adder + k] = carry;
                    k += 1;
                    sum
                };
                v[a] = plus(v[a], v[b]);
                v[a] = plus(v[a], m0);
                v[d] = (v[d] ^ v[a]).rotate_right(16);
                v[c] = plus(v[c], v[d]);
                v[b] = (v[b] ^ v[c]).rotate_right(12);
                v[a] = plus(v[a], v[b]);
                v[a] = plus(v[a], m1);
                v[d] = (v[d] ^ v[a]).rotate_right(8);
                v[c] = plus(v[c], v[d]);
                v[b] = (v[b] ^ v[c]).rotate_right(7);
            }
        }
    }
    (core::array::from_fn(|i| v[i] ^ v[i + 8]), carries)
}

/// What the `chain` kernel is specified to compute: `blocks` whole blocks continuing
/// from `cv`, keyed, counter zero, the first with CHUNK_START when `start`, the last
/// with CHUNK_END and ROOT.
pub fn chain(cv: &[u32; 8], data: &[u8], start: bool) -> [u8; 32] {
    assert!(data.len() % 64 == 0 && !data.is_empty());
    let blocks = data.len() / 64;
    let mut cv = *cv;
    for (b, block) in data.chunks_exact(64).enumerate() {
        let m: [u32; 16] = core::array::from_fn(|i| u32::from_le_bytes(block[4 * i..4 * i + 4].try_into().unwrap()));
        let flags = KEYED_HASH
            | if b == 0 && start { CHUNK_START } else { 0 }
            | if b + 1 == blocks { CHUNK_END | ROOT } else { 0 };
        cv = compress_carries(&cv, &m, 0, 64, flags).0;
    }
    let mut out = [0u8; 32];
    for (i, w) in cv.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

/// The chaining value after `prefix` (whole blocks, first of the chunk) under `key`.
pub fn prefix_cv(key: &[u32; 8], prefix: &[u8]) -> [u32; 8] {
    let mut cv = *key;
    for (b, block) in prefix.chunks_exact(64).enumerate() {
        let m: [u32; 16] = core::array::from_fn(|i| u32::from_le_bytes(block[4 * i..4 * i + 4].try_into().unwrap()));
        cv = compress_carries(&cv, &m, 0, 64, KEYED_HASH | if b == 0 { CHUNK_START } else { 0 }).0;
    }
    cv
}

pub fn words_to_bytes(w: &[u32; 8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, w) in w.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

// ---------------------------------------------------------------- the committed trace row

pub const IO_WORDS: usize = 36;
pub const ADDS: usize = 336;
pub const USED_BITS: usize = (IO_WORDS + ADDS) * 32;
pub const CARRY_BITS: usize = ADDS * 32;
pub const ROW_WORDS: usize = USED_BITS / 64; // 186

/// A valid trace row for one compression call: the 36 public words (chaining value,
/// message, counter, length, flags, output) and the 336 carry words, as 186 u64.
pub fn witness_row(cv: &[u32; 8], m: &[u32; 16], counter: u64, len: u32, flags: u32) -> [u64; ROW_WORDS] {
    let (out, carries) = compress_carries(cv, m, counter, len, flags);
    let mut w = [0u32; IO_WORDS + ADDS];
    w[..8].copy_from_slice(cv);
    w[8..24].copy_from_slice(m);
    w[24] = counter as u32;
    w[25] = (counter >> 32) as u32;
    w[26] = len;
    w[27] = flags;
    w[28..36].copy_from_slice(&out);
    w[36..].copy_from_slice(&carries);
    core::array::from_fn(|j| u64::from(w[2 * j]) | (u64::from(w[2 * j + 1]) << 32))
}

/// Word `w` of call `call` in the three-strip layout.
#[inline]
pub fn trace_word(strips: &[u64], stride: usize, call: usize, w: usize) -> u64 {
    strips[((w / 64) * stride + call) * 64 + (w % 64)]
}

/// The two linear inputs of every adder of one call, from the row's words as they are
/// (the carries are read, never recomputed): x = a ^ cin, y = b ^ cin, cin = carry << 1,
/// and the adder's value downstream is x ^ b. `active` selects the IV for words 8..12.
pub fn adder_inputs(row: &[u32; IO_WORDS + ADDS], active: bool) -> ([u32; ADDS], [u32; ADDS]) {
    let mut v = [0u32; 16];
    v[..8].copy_from_slice(&row[..8]);
    if active {
        v[8..12].copy_from_slice(&IV[..4]);
    }
    v[12..16].copy_from_slice(&row[24..28]);
    let m = &row[8..24];
    let (mut xs, mut ys) = ([0u32; ADDS], [0u32; ADDS]);
    for r in 0..7 {
        let s = schedule(r);
        for pass in 0..2 {
            for g in 0..4 {
                let (a, b, c, d) = if pass == 0 {
                    (g, 4 + g, 8 + g, 12 + g)
                } else {
                    (g, 4 + (g + 1) % 4, 8 + (g + 2) % 4, 12 + (g + 3) % 4)
                };
                let adder = r * 48 + pass * 24 + g * 6;
                let (m0, m1) = (m[s[8 * pass + 2 * g]], m[s[8 * pass + 2 * g + 1]]);
                let mut k = 0;
                let mut plus = |p: u32, q: u32| {
                    let cin = row[IO_WORDS + adder + k] << 1;
                    xs[adder + k] = p ^ cin;
                    ys[adder + k] = q ^ cin;
                    k += 1;
                    p ^ q ^ cin
                };
                v[a] = plus(v[a], v[b]);
                v[a] = plus(v[a], m0);
                v[d] = (v[d] ^ v[a]).rotate_right(16);
                v[c] = plus(v[c], v[d]);
                v[b] = (v[b] ^ v[c]).rotate_right(12);
                v[a] = plus(v[a], v[b]);
                v[a] = plus(v[a], m1);
                v[d] = (v[d] ^ v[a]).rotate_right(8);
                v[c] = plus(v[c], v[d]);
                v[b] = (v[b] ^ v[c]).rotate_right(7);
            }
        }
    }
    (xs, ys)
}

/// The gate pairs of one plane of 64 calls: gate `adder * 32 + bit` holds, per call in
/// bit `call`, bit `bit` of that call's x and y.
pub fn plane_pairs(strips: &[u64], stride: usize, plane: usize, active: usize) -> Vec<[u64; 2]> {
    let mut pairs = vec![[0u64; 2]; CARRY_BITS];
    for l in 0..64 {
        let call = plane * 64 + l;
        let mut row = [0u32; IO_WORDS + ADDS];
        for j in 0..ROW_WORDS {
            let w = trace_word(strips, stride, call, j);
            row[2 * j] = w as u32;
            row[2 * j + 1] = (w >> 32) as u32;
        }
        let (xs, ys) = adder_inputs(&row, call < active);
        for adder in 0..ADDS {
            for bit in 0..32 {
                pairs[adder * 32 + bit][0] |= u64::from((xs[adder] >> bit) & 1) << l;
                pairs[adder * 32 + bit][1] |= u64::from((ys[adder] >> bit) & 1) << l;
            }
        }
    }
    pairs
}

// The key words of a gate. TRANSCRIBED from native-blake3/src/sumcheck/columns.rs
// (`inputs`, `quartet_products`, `combine`, `masks`): this part of the reference shares
// its definition with the implementation.
fn quartet_products(x: u64, y: u64) -> (u64, u64) {
    let adjacent = (x ^ (x >> 1)) & (y ^ (y >> 1));
    let x2 = x ^ (x >> 2);
    let y2 = y ^ (y >> 2);
    let diagonal = x2 & y2;
    let mix = (x2 ^ (x2 >> 1)) & (y2 ^ (y2 >> 1));
    let packed = (adjacent & 0x5555_5555_5555_5555)
        | ((diagonal & 0x1111_1111_1111_1111) << 1)
        | ((diagonal & 0x2222_2222_2222_2222) << 2);
    (packed, mix)
}
fn inputs(x: u64) -> (u64, u64) {
    let a = x ^ (x >> 4);
    let b = x ^ (x >> 8);
    let packed = (b & 0x00ff_00ff_00ff_00ff) | ((a & 0x000f_000f_000f_000f) << 8) | ((a & 0x0f00_0f00_0f00_0f00) << 4);
    (packed, a ^ (a >> 8))
}
fn combine(m: u64, n: u64, singles: u64, pairs: u64) -> u64 {
    (m & 0x1111_1111_1111_1111)
        | ((n & 0x1111_1111_1111_1111) << 1)
        | ((singles & 0x0003_0003_0003_0003) << 2)
        | ((singles & 0x000c_000c_000c_000c) << 4)
        | ((pairs & 0x0003_0003_0003_0003) << 10)
        | ((pairs & 0x000c_000c_000c_000c) << 12)
}
pub fn masks(x: u64, y: u64) -> ([u64; 4], u64) {
    let (u, a) = inputs(x);
    let (v, b) = inputs(y);
    let (first, m) = quartet_products(x, y);
    let (pairs, n) = quartet_products(u, v);
    let (last, o) = quartet_products(a, b);
    ([first, pairs, u & v, combine(m, n, a & b, last)], o)
}

pub const SUMS: usize = 260;

/// The 260 sums of one plane: for key bit b, the XOR of the weights of the gates whose
/// key has bit b; bits 256..260 are the tail bits, bit 16g of the last mixed word.
pub fn plane_sums(pairs: &[[u64; 2]], weights: &[[u64; 3]]) -> Vec<[u64; 3]> {
    let mut sums = vec![[0u64; 3]; SUMS];
    for (g, &[x, y]) in pairs.iter().enumerate() {
        let (words, o) = masks(x, y);
        let w = weights[g];
        for (k, mut word) in words.into_iter().enumerate() {
            while word != 0 {
                let b = 64 * k + word.trailing_zeros() as usize;
                word &= word - 1;
                sums[b][0] ^= w[0];
                sums[b][1] ^= w[1];
                sums[b][2] ^= w[2];
            }
        }
        for t in 0..4 {
            if (o >> (16 * t)) & 1 == 1 {
                sums[256 + t][0] ^= w[0];
                sums[256 + t][1] ^= w[1];
                sums[256 + t][2] ^= w[2];
            }
        }
    }
    sums
}

/// The bit columns of a dense row: for coordinate c, the 128 calls' bit c as (low 64
/// calls, high 64 calls).
pub fn row_columns(strips: &[u64], stride: usize, row: usize) -> Vec<[u64; 2]> {
    let mut cols = vec![[0u64; 2]; USED_BITS];
    for l in 0..128 {
        let call = row * 128 + l;
        for j in 0..ROW_WORDS {
            let mut w = trace_word(strips, stride, call, j);
            while w != 0 {
                let b = w.trailing_zeros() as usize;
                w &= w - 1;
                cols[64 * j + b][l / 64] |= 1u64 << (l % 64);
            }
        }
    }
    cols
}

// ---------------------------------------------------------------- GF(2^64)

/// Carry-less product, bit by bit.
pub fn clmul_slow(a: u64, b: u64) -> u128 {
    let mut r = 0u128;
    for i in 0..64 {
        if (b >> i) & 1 == 1 {
            r ^= u128::from(a) << i;
        }
    }
    r
}

#[cfg(target_arch = "aarch64")]
#[inline]
fn clmul(a: u64, b: u64) -> u128 {
    #[target_feature(enable = "neon,aes")]
    unsafe fn go(a: u64, b: u64) -> u128 {
        core::arch::aarch64::vmull_p64(a, b)
    }
    // SAFETY: every Apple silicon CPU has PMULL; main checks the feature at start.
    unsafe { go(a, b) }
}
#[cfg(not(target_arch = "aarch64"))]
#[inline]
fn clmul(a: u64, b: u64) -> u128 {
    clmul_slow(a, b)
}

/// Reduce modulo x^64 + x^4 + x^3 + x + 1.
#[inline]
pub fn reduce(p: u128) -> u64 {
    let fold = |h: u64| -> u128 { let h = u128::from(h); h ^ (h << 1) ^ (h << 3) ^ (h << 4) };
    let t = fold((p >> 64) as u64);
    let t2 = fold((t >> 64) as u64);
    (p as u64) ^ (t as u64) ^ (t2 as u64)
}
#[inline]
pub fn mul(a: u64, b: u64) -> u64 {
    reduce(clmul(a, b))
}
pub fn mul_slow(a: u64, b: u64) -> u64 {
    reduce(clmul_slow(a, b))
}
pub fn inv(a: u64) -> u64 {
    // a^(2^64 - 2)
    let (mut r, mut base, mut e) = (1u64, a, u64::MAX - 1);
    while e != 0 {
        if e & 1 == 1 {
            r = mul(r, base);
        }
        base = mul(base, base);
        e >>= 1;
    }
    r
}

/// s_i(x): the product of x + u over the span of 1, x, ..., x^(i-1), the integers below 2^i.
pub fn subspace(i: usize, x: u64) -> u64 {
    let mut r = 1u64;
    for u in 0..1u64 << i {
        r = mul(r, x ^ u);
    }
    r
}

/// The twiddle table by definition: row i holds s_i(2^j) / s_i(2^i) for j = i..l.
pub fn evals(l: usize) -> Vec<u64> {
    let mut out = Vec::with_capacity(l * (l + 1) / 2);
    for i in 0..l {
        let norm = inv(subspace(i, 1u64 << i));
        for j in i..l {
            out.push(mul(subspace(i, 1u64 << j), norm));
        }
    }
    out
}
pub fn row_start(l: usize, i: usize) -> usize {
    (0..i).map(|k| l - k).sum()
}

/// The transform by definition, for small sizes: output row k is the polynomial with
/// novel-basis coefficients `msg` (row j the coefficient of X_j = product over the set
/// bits i of j of the normalized s_i) evaluated at the point k. Rows beyond the message
/// are zero coefficients.
pub fn transform_direct(msg: &[u64], lanes: usize, log_d: usize) -> Vec<u64> {
    let n = 1usize << log_d;
    let norms: Vec<u64> = (0..log_d).map(|i| inv(subspace(i, 1u64 << i))).collect();
    let mut out = vec![0u64; n * lanes];
    let msg_rows = msg.len() / lanes;
    for k in 0..n {
        let s: Vec<u64> = (0..log_d).map(|i| mul(subspace(i, k as u64), norms[i])).collect();
        for j in 0..msg_rows {
            let mut basis = 1u64;
            for (i, &si) in s.iter().enumerate() {
                if (j >> i) & 1 == 1 {
                    basis = mul(basis, si);
                }
            }
            for lane in 0..lanes {
                out[k * lanes + lane] ^= mul(msg[j * lanes + lane], basis);
            }
        }
    }
    out
}

/// The transform by layers, for large sizes: replicate the message into the 2^start
/// blocks, then for layer = start..log_d and block b, with i = log_d - layer - 1 and
/// t = normalized s_i at the point b << (i + 1) (by F_2-linearity, the XOR of row i's
/// entries over the bits of b): top ^= bottom * t, bottom ^= top.
pub fn transform_layers(data: &mut [u64], lanes: usize, log_d: usize, start: usize, evals: &[u64]) {
    let block = lanes << (log_d - start);
    for b in 1..1usize << start {
        data.copy_within(..block, b * block);
    }
    for layer in start..log_d {
        let i = log_d - layer - 1;
        let row = &evals[row_start(log_d, i)..][..log_d - i];
        let half = lanes << i;
        for (b, chunk) in data.chunks_exact_mut(2 * half).enumerate() {
            let mut t = 0u64;
            for m in 0..layer {
                if (b >> m) & 1 == 1 {
                    t ^= row[1 + m];
                }
            }
            let (top, bot) = chunk.split_at_mut(half);
            for (u, v) in top.iter_mut().zip(bot) {
                *u ^= mul(*v, t);
                *v ^= *u;
            }
        }
    }
}
