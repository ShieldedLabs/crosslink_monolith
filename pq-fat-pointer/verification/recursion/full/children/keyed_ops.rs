pub struct Builder;
pub fn builder(_: u64) -> Builder { Builder }
impl Builder {
    pub fn zero(&self) -> u64 { 0 }
    pub fn num(&self, x: u64) -> u64 { x }
    pub fn compress(&self, _: [u64;14]) -> [u64;8] { unimplemented!() }
}
pub fn constant(_: Builder, _: &[u8;32]) -> [u64;4] { unimplemented!() }
pub fn low(x: [u64;8]) -> [u64;4] { *x.first_chunk().unwrap() }
