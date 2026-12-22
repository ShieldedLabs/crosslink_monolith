extern crate self as verifier;
pub mod verifier_field;
pub use verifier_field::{clmul,E};
pub unsafe trait Plain: Copy {}
pub mod field {
    #[cfg(target_arch="aarch64")]
    pub mod neon;
    pub mod gf2_64;
    pub mod gf2_64x3;
}
pub use field::gf2_64x3::F192;
pub fn add(a: F192, b: F192) -> F192 { a + b }
pub fn mul(a: F192, b: F192) -> F192 { a * b }
unsafe impl Plain for u64 {}
unsafe impl<T: Plain, const N:usize> Plain for [T; N] {}
#[cfg(target_arch="x86_64")]
unsafe impl Plain for core::arch::x86_64::__m128i {}
#[cfg(target_arch="x86_64")]
unsafe impl Plain for core::arch::x86_64::__m256i {}
unsafe impl Plain for field::gf2_64::F64 {}
use field::gf2_64::{F64};
use field::gf2_64x3::{F192Unreduced as U};
pub fn mixed(a: F192, k: F64) -> U { a.mul_base_unreduced(k) }
pub fn xor(a: U, b: U) -> U { a ^ b }
pub fn wide(a: F192, b: F192) -> U { a.mul_unreduced(b) }
pub fn reduce(a: U) -> F192 { a.reduce() }
