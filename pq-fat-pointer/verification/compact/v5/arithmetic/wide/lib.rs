extern crate self as verifier;
pub mod verifier_field;
pub use verifier_field::{clmul,E};
pub unsafe trait Plain: Copy {}
pub mod field {
    pub mod gf2_64;
    pub mod gf2_64x3;
}
pub use field::gf2_64x3::F192;
pub fn add(a: F192, b: F192) -> F192 { a + b }
pub fn mul(a: F192, b: F192) -> F192 { a * b }
