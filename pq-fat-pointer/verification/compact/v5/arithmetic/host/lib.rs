#![allow(unused_attributes)]
extern crate self as host_clmul;
#[path = "host_clmul.rs"]
mod acceleration;
pub use acceleration::product;
pub mod field;
pub fn mul(a: field::E, b: field::E) -> field::E { a * b }
