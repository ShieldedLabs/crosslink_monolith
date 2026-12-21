//! One unreduced binary polynomial product for the host verifier.
//! Keep target intrinsics outside the verifier's safe Rust code.
#![no_std]

/// Multiply the low 64 bits of each operand, retaining all 128 result bits.
#[cfg(all(target_arch = "x86_64", target_feature = "pclmulqdq"))]
#[inline]
pub fn product(a: u64, b: u64) -> u128 {
    use core::arch::x86_64::*;
    // SAFETY: the target guarantees PCLMULQDQ and SSE2. Both integer
    // registers hold exactly 128 bits with every bit pattern valid.
    unsafe {
        let x = _mm_cvtsi64_si128(a as i64);
        let y = _mm_cvtsi64_si128(b as i64);
        core::mem::transmute::<__m128i, u128>(_mm_clmulepi64_si128::<0>(x, y))
    }
}

/// Multiply two 64-bit binary polynomials with PMULL.
#[cfg(all(target_arch = "aarch64", target_feature = "aes"))]
#[inline]
pub fn product(a: u64, b: u64) -> u128 {
    // SAFETY: on AArch64 the aes target feature enables PMULL.
    unsafe { core::arch::aarch64::vmull_p64(a, b) }
}
