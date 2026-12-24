pub struct Builder;
impl Builder {
    pub fn zero(&self) -> u64 { 0 }
    pub fn num(&self, x: u64) -> u64 { x }
    pub fn word(&self, x: u64) -> u64 { x }
    pub fn pack(&self, _: &[u64]) -> u64 { unimplemented!() }
}
pub fn xor(a: u64, b: u64) -> u64 { a ^ b }
pub fn bits64(_: u64) -> [u64;64] { unimplemented!() }
pub fn is_zero(w: u64) { assert_eq!(w,0) }
pub mod verifier { pub const QUERY_GRINDING_BITS: u32 = 17; }
