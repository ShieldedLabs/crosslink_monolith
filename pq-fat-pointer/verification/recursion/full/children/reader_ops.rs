// Declarations used as opaque interfaces by Charon. The extraction
// script inserts the current native transcript domain above the Lean check.
pub struct Builder;
impl Builder {
    pub fn zero(&self) -> u64 { unimplemented!() }
}

pub mod proof_hash {
    // STEP_DOMAIN
}
pub mod hash {
    pub fn keyed(_key: &[u8;32], _blocks: &[[u64;8]]) -> [u64;8] { unimplemented!() }
    pub fn low(block: [u64;8]) -> [u64;4] { *block.first_chunk().unwrap() }
}
