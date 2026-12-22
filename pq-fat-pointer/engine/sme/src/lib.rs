//! Bit-matrix products for the BLAKE3 call sumcheck on the Arm Scalable Matrix
//! Extension (SME2).
//!
//! The first four rounds of the sumcheck need, for each plane of 64 calls,
//! the sum of the gate weights over the gates whose key bit is set, for 260
//! key bits: the four 64-bit key words of each gate and four tail bits. Over
//! GF(2) that is the product of the 260 x gates key matrix with the
//! gates x 192 matrix of weight bits. `BMOPA` accumulates the popcount of the
//! XNOR of 32-bit lanes into a 16 x 16 tile of 32-bit counts, which turns a
//! bit-matrix product with a 32-deep reduction into one instruction per tile.
//! The parity of each count, corrected for the XNOR's complement, is the bit
//! of the sum.
//!
//! The lanes hold the 32 gates of one adder, so the keys arrive word-sliced:
//! for each adder and key bit, one `u32` whose bit `i` is the key bit of the
//! adder's gate `i`. The weights are prepared once per transcript in the
//! same shape. The kernel runs entirely in streaming mode, so the compiler
//! never sees a streaming instruction; the counts come back as raw tile rows
//! and the caller takes the parities.
//!
//! Apple M4 is the first widely available core with SME2. Its one unit per
//! cluster sustains about 8 billion `BMOPA` per second across the chip, which
//! makes the 68,544 instructions of a plane about 8.4 us machine-wide, against
//! some 18 us of CPU time for the byte histograms they replace per core.

#[cfg(target_arch = "aarch64")]
pub mod lanes;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub mod stream;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub mod neon;

use std::sync::OnceLock;

/// Gates per group: the lanes of one `BMOPA` reduction.
pub const GROUP_GATES: usize = 32;
/// Key words per gate, each 64 bits.
pub const KEY_WORDS: usize = 4;
/// 32-bit key slices per key word, each a pair of 16-bit tile slices.
pub const KEY_SLICES: usize = 2;
/// Bits of a weight.
pub const WEIGHT_BITS: usize = 192;
/// 32-bit weight slices, each a pair of 16-bit tile slices.
pub const WEIGHT_SLICES: usize = WEIGHT_BITS / 32;
/// `u32` words of one output block: 64 tile rows of 16 counts.
pub const BLOCK_WORDS: usize = 64 * 16;
/// `u32` words of one tail block: tile rows 0..4 of tiles 0 and 1, interleaved.
pub const TAIL_BLOCK_WORDS: usize = 8 * 16;
/// Tail key bits.
pub const TAIL_BITS: usize = 4;

/// The streaming vector length the kernel is written for: 16 lanes of 32 bits.
pub const SVL_BYTES: usize = 64;

/// The feature probe and CROSSLINK_NO_SME setting are process-wide.
/// Streaming vector length can be thread-specific. Check it on every
/// dispatch, including inside plane_counts on each worker.
pub fn available() -> bool {
    static FEATURES: OnceLock<bool> = OnceLock::new();
    available_with(
        &FEATURES,
        || std::env::var_os("CROSSLINK_NO_SME").is_none() && detect(),
        svl_bytes,
    )
}

#[inline]
fn available_with(
    features: &OnceLock<bool>,
    probe: impl FnOnce() -> bool,
    read_svl: impl FnOnce() -> usize,
) -> bool {
    *features.get_or_init(probe) && read_svl() == SVL_BYTES
}

/// The streaming vector length in bytes, read outside streaming mode. Only
/// valid once [`detect`] found SME.
#[cfg(target_arch = "aarch64")]
fn svl_bytes() -> usize {
    let bytes: u64;
    // SAFETY: `rdsvl` reads a register and is legal outside streaming mode on
    // every SME implementation; `detect` found one.
    unsafe {
        core::arch::asm!(".arch_extension sme", "rdsvl {0}, #1", out(reg) bytes, options(nomem, nostack));
    }
    bytes as usize
}

#[cfg(not(target_arch = "aarch64"))]
fn svl_bytes() -> usize {
    0
}

#[cfg(all(target_arch = "aarch64", target_os = "macos"))]
fn detect() -> bool {
    unsafe extern "C" {
        fn sysctlbyname(
            name: *const std::ffi::c_char,
            oldp: *mut std::ffi::c_void,
            oldlenp: *mut usize,
            newp: *const std::ffi::c_void,
            newlen: usize,
        ) -> std::ffi::c_int;
    }
    let flag = |name: &std::ffi::CStr| {
        let mut value: u32 = 0;
        let mut len = size_of::<u32>();
        // SAFETY: the buffer and its length describe one u32; the name is NUL-terminated.
        let rc = unsafe {
            sysctlbyname(
                name.as_ptr(),
                (&raw mut value).cast(),
                &raw mut len,
                std::ptr::null(),
                0,
            )
        };
        rc == 0 && value == 1
    };
    flag(c"hw.optional.arm.FEAT_SME2") && flag(c"hw.optional.arm.SME_BI32I32")
}

#[cfg(all(target_arch = "aarch64", target_os = "linux"))]
fn detect() -> bool {
    // The kernel lists the binary outer products as "smebi32i32" with SME2.
    std::fs::read_to_string("/proc/cpuinfo").is_ok_and(|info| {
        info.lines()
            .find(|l| l.starts_with("Features"))
            .is_some_and(|l| l.split_whitespace().any(|f| f == "sme2"))
    })
}

#[cfg(not(all(target_arch = "aarch64", any(target_os = "macos", target_os = "linux"))))]
fn detect() -> bool {
    false
}

/// Lengths of the kernel's buffers for `groups` groups of 32 gates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub groups: usize,
}

impl Shape {
    /// Key words: `[KEY_WORDS][KEY_SLICES][groups][32]`, bit `i` of the `u32` at
    /// `(word, slice, group, b)` is key word `word` bit `32 * slice + b` of the
    /// group's gate `i`.
    pub const fn keys_len(self) -> usize {
        KEY_WORDS * KEY_SLICES * self.groups * 32
    }
    /// Tail keys: `[groups][16]`, lanes `0..TAIL_BITS` used, the rest zero.
    pub const fn tail_len(self) -> usize {
        self.groups * 16
    }
    /// Weights: `[WEIGHT_SLICES][groups][32]`, bit `i` of the `u32` at
    /// `(slice, group, b)` is bit `32 * slice + b` of the weight of gate `i`.
    pub const fn weights_len(self) -> usize {
        WEIGHT_SLICES * self.groups * 32
    }
    /// Counts: one block per (key word, key slice, weight slice), then one tail
    /// block per weight slice.
    pub const fn counts_len(self) -> usize {
        KEY_WORDS * KEY_SLICES * WEIGHT_SLICES * BLOCK_WORDS + WEIGHT_SLICES * TAIL_BLOCK_WORDS
    }
}

/// Where a count sits in the output of [`plane_counts`]: the XNOR popcount for
/// key word `word`, key bit `bit`, weight bit `t`, summed over all gates.
pub const fn count_index(groups: usize, word: usize, bit: usize, t: usize) -> usize {
    let _ = groups;
    let (slice, b) = (bit / 32, bit % 32);
    let (wslice, tt) = (t / 32, t % 32);
    let block = (word * KEY_SLICES + slice) * WEIGHT_SLICES + wslice;
    // Tile 2 * (b / 16) + tt / 16, row b % 16: ZA array row 4 * (b % 16) + tile.
    let row = 4 * (b % 16) + 2 * (b / 16) + tt / 16;
    block * BLOCK_WORDS + row * 16 + tt % 16
}

/// Where a tail count sits: tail bit `i` (< 4), weight bit `t`.
pub const fn tail_count_index(i: usize, t: usize) -> usize {
    let (wslice, tt) = (t / 32, t % 32);
    KEY_WORDS * KEY_SLICES * WEIGHT_SLICES * BLOCK_WORDS
        + wslice * TAIL_BLOCK_WORDS
        + (2 * i + tt / 16) * 16
        + tt % 16
}

/// The parity of the AND-popcount from an XNOR count. With `a_total` set key
/// bits and `b_total` set weight bits over `groups * 32` gates,
/// `2 * S = count - 32 * groups + a_total + b_total`.
#[inline(always)]
pub fn parity(count: u32, a_total: u32, b_total_minus_lanes: u32) -> u32 {
    (count.wrapping_add(a_total).wrapping_add(b_total_minus_lanes) >> 1) & 1
}

// A worker can have a different streaming vector length from the
// caller who selected the SME path. Preserve the layout and every count
// on that worker without executing an instruction at the wrong width.
#[cold]
fn portable_counts(shape: Shape, keys: &[u32], tail: &[u32], weights: &[u32], counts: &mut [u32]) {
    for t in 0..WEIGHT_BITS {
        let first = t / 32 * shape.groups * 32 + t % 32;
        let accumulate = |column: &[u32], stride: usize| -> u32 {
            (0..shape.groups).map(|g| {
                (!(column[g * stride] ^ weights[first + g * 32])).count_ones()
            }).sum()
        };
        for w in 0..KEY_WORDS {
            for bit in 0..64 {
                let i = ((w * KEY_SLICES + bit / 32) * shape.groups) * 32 + bit % 32;
                counts[count_index(shape.groups, w, bit, t)] = accumulate(&keys[i..], 32);
            }
        }
        for i in 0..TAIL_BITS {
            counts[tail_count_index(i, t)] = accumulate(&tail[i..], 16);
        }
    }
}

/// Accumulate the XNOR popcounts of every key slice against every weight slice
/// over all groups and store the raw tiles into `counts`. Use the portable
/// computation on workers without a compatible vector length. See [`Shape`]
/// for the layouts.
///
/// # Panics
///
/// Panics for mismatched lengths, zero groups or a count that could exceed u32.
pub fn plane_counts(shape: Shape, keys: &[u32], tail: &[u32], weights: &[u32], counts: &mut [u32]) {
    // A count can reach 32 * groups. This also bounds the sizes and
    // byte strides below on the only supported architecture (aarch64).
    assert!((1..=u32::MAX as usize / GROUP_GATES).contains(&shape.groups), "invalid SME group count");
    assert_eq!(keys.len(), shape.keys_len());
    assert_eq!(tail.len(), shape.tail_len());
    assert_eq!(weights.len(), shape.weights_len());
    assert_eq!(counts.len(), shape.counts_len());
    if !available() {
        return portable_counts(shape, keys, tail, weights, counts);
    }
    // SAFETY: this worker supports the 64-byte streaming mode. The
    // lengths were checked against the layouts the kernel walks,
    // the kernel enters and leaves streaming mode itself and declares every
    // register it touches.
    unsafe {
        kernel(
            shape.groups,
            shape.groups * 128,
            keys.as_ptr(),
            tail.as_ptr(),
            weights.as_ptr(),
            counts.as_mut_ptr(),
        )
    }
}

#[cfg(target_arch = "aarch64")]
#[inline(never)]
unsafe fn kernel(groups: usize, pair_stride: usize, kt: *const u32, tail: *const u32, wt: *const u32, out: *mut u32) {
    unsafe {
        core::arch::asm!(
            ".arch_extension sme2",
            "smstart",
            "ptrue p0.s",
            "mov x9, {kt}",
            "mov x15, {out}",
            "mov x4, #8",
            // Key slice pairs: four words of two.
            "3:",
            "mov x10, {wt}",
            "mov x5, #6",
            // Weight slice pairs.
            "4:",
            "zero {{za}}",
            "mov x12, x9",
            "mov x13, x10",
            "mov x6, {groups}",
            // Groups: two key slices against two weight slices, four tiles.
            "5:",
            "ld1w {{z0.s}}, p0/z, [x12]",
            "ld1w {{z1.s}}, p0/z, [x12, #1, mul vl]",
            "ld1w {{z4.s}}, p0/z, [x13]",
            "ld1w {{z5.s}}, p0/z, [x13, #1, mul vl]",
            "bmopa za0.s, p0/m, p0/m, z0.s, z4.s",
            "bmopa za1.s, p0/m, p0/m, z0.s, z5.s",
            "bmopa za2.s, p0/m, p0/m, z1.s, z4.s",
            "bmopa za3.s, p0/m, p0/m, z1.s, z5.s",
            "add x12, x12, #128",
            "add x13, x13, #128",
            "subs x6, x6, #1",
            "b.ne 5b",
            // The 64 rows of the ZA array, tiles interleaved.
            "mov w12, #0",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #4",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #8",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #12",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #16",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #20",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #24",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #28",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #32",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #36",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #40",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #44",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #48",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #52",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #56",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "mov w12, #60",
            "str za[w12, 0], [x15, #0, mul vl]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "str za[w12, 2], [x15, #2, mul vl]",
            "str za[w12, 3], [x15, #3, mul vl]",
            "add x15, x15, #256",
            "add x10, x10, {stride}",
            "subs x5, x5, #1",
            "b.ne 4b",
            "add x9, x9, {stride}",
            "subs x4, x4, #1",
            "b.ne 3b",
            // The tail's four key bits against every weight slice pair.
            "mov x10, {wt}",
            "mov x5, #6",
            "8:",
            "zero {{za}}",
            "mov x12, {tail}",
            "mov x13, x10",
            "mov x6, {groups}",
            "9:",
            "ld1w {{z0.s}}, p0/z, [x12]",
            "ld1w {{z4.s}}, p0/z, [x13]",
            "ld1w {{z5.s}}, p0/z, [x13, #1, mul vl]",
            "bmopa za0.s, p0/m, p0/m, z0.s, z4.s",
            "bmopa za1.s, p0/m, p0/m, z0.s, z5.s",
            "add x12, x12, #64",
            "add x13, x13, #128",
            "subs x6, x6, #1",
            "b.ne 9b",
            // Rows 0..4 of tiles 0 and 1: ZA array rows 4 * i and 4 * i + 1.
            "mov w12, #0",
            "str za[w12, 0], [x15]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "add x15, x15, #128",
            "mov w12, #4",
            "str za[w12, 0], [x15]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "add x15, x15, #128",
            "mov w12, #8",
            "str za[w12, 0], [x15]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "add x15, x15, #128",
            "mov w12, #12",
            "str za[w12, 0], [x15]",
            "str za[w12, 1], [x15, #1, mul vl]",
            "add x15, x15, #128",
            "add x10, x10, {stride}",
            "subs x5, x5, #1",
            "b.ne 8b",
            "smstop",
            kt = in(reg) kt,
            tail = in(reg) tail,
            wt = in(reg) wt,
            out = in(reg) out,
            groups = in(reg) groups,
            stride = in(reg) pair_stride,
            out("x4") _, out("x5") _, out("x6") _, out("x9") _, out("x10") _,
            out("x12") _, out("x13") _, out("x15") _,
            // Switching streaming mode clears all predicate and vector registers.
            out("p0") _, out("p1") _, out("p2") _, out("p3") _,
            out("p4") _, out("p5") _, out("p6") _, out("p7") _,
            out("p8") _, out("p9") _, out("p10") _, out("p11") _,
            out("p12") _, out("p13") _, out("p14") _, out("p15") _,
            out("ffr") _,
            out("v0") _, out("v1") _, out("v2") _, out("v3") _,
            out("v4") _, out("v5") _, out("v6") _, out("v7") _,
            out("v8") _, out("v9") _, out("v10") _, out("v11") _,
            out("v12") _, out("v13") _, out("v14") _, out("v15") _,
            out("v16") _, out("v17") _, out("v18") _, out("v19") _,
            out("v20") _, out("v21") _, out("v22") _, out("v23") _,
            out("v24") _, out("v25") _, out("v26") _, out("v27") _,
            out("v28") _, out("v29") _, out("v30") _, out("v31") _,
            options(nostack)
        );
    }
}

#[cfg(not(target_arch = "aarch64"))]
unsafe fn kernel(_: usize, _: usize, _: *const u32, _: *const u32, _: *const u32, _: *mut u32) {
    unreachable!("SME is only detected on aarch64")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feature_cache_never_caches_streaming_length() {
        let off = OnceLock::new();
        assert!(!available_with(&off, || false, || panic!("no RDSVL without SME")));

        // Model different worker lengths in one process, on any host.
        let on = OnceLock::new();
        assert!(available_with(&on, || true, || 64));
        for bytes in [0, 16, 32, 64, 128, 256, 64] {
            let supported = available_with(&on, || panic!("repeated feature probe"), || bytes);
            assert_eq!(supported, bytes == 64);
        }
    }

    #[test]
    fn streaming_vector_length_is_the_kernels_when_available() {
        if available() {
            assert_eq!(svl_bytes(), SVL_BYTES);
        }
    }

    #[test]
    fn counts_match_a_direct_bit_matrix_product() {
        let shape = Shape { groups: 21 };
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as u32
        };
        let keys: Vec<u32> = (0..shape.keys_len()).map(|_| rnd()).collect();
        let tail: Vec<u32> = (0..shape.tail_len())
            .enumerate()
            .map(|(i, _)| if i % 16 < TAIL_BITS { rnd() } else { 0 })
            .collect();
        let weights: Vec<u32> = (0..shape.weights_len()).map(|_| rnd()).collect();
        let mut counts = vec![0u32; shape.counts_len()];
        let mut portable = vec![u32::MAX; shape.counts_len()];
        portable_counts(shape, &keys, &tail, &weights, &mut portable);
        plane_counts(shape, &keys, &tail, &weights, &mut counts);
        assert_eq!(counts, portable);
        eprintln!("matrix worker used {}", if available() { "SME2" } else { "portable" });

        let key = |word: usize, bit: usize, g: usize| keys[((word * KEY_SLICES + bit / 32) * shape.groups + g) * 32 + bit % 32];
        let weight = |t: usize, g: usize| weights[((t / 32) * shape.groups + g) * 32 + t % 32];
        for word in 0..KEY_WORDS {
            for bit in 0..64 {
                let a_total: u32 = (0..shape.groups).map(|g| key(word, bit, g).count_ones()).sum();
                for t in 0..WEIGHT_BITS {
                    let b_total: u32 = (0..shape.groups).map(|g| weight(t, g).count_ones()).sum();
                    let xnor: u32 = (0..shape.groups).map(|g| (!(key(word, bit, g) ^ weight(t, g))).count_ones()).sum();
                    let and: u32 = (0..shape.groups).map(|g| (key(word, bit, g) & weight(t, g)).count_ones()).sum();
                    let c = counts[count_index(shape.groups, word, bit, t)];
                    assert_eq!(c, xnor, "word {word} bit {bit} t {t}");
                    let corr = b_total.wrapping_sub(32 * shape.groups as u32);
                    assert_eq!(parity(c, a_total, corr), and & 1);
                }
            }
        }
        for i in 0..TAIL_BITS {
            let a_total: u32 = (0..shape.groups).map(|g| tail[g * 16 + i].count_ones()).sum();
            for t in 0..WEIGHT_BITS {
                let b_total: u32 = (0..shape.groups).map(|g| weight(t, g).count_ones()).sum();
                let and: u32 = (0..shape.groups).map(|g| (tail[g * 16 + i] & weight(t, g)).count_ones()).sum();
                let c = counts[tail_count_index(i, t)];
                assert_eq!(parity(c, a_total, b_total.wrapping_sub(32 * shape.groups as u32)), and & 1, "tail {i} t {t}");
            }
        }
    }
}
