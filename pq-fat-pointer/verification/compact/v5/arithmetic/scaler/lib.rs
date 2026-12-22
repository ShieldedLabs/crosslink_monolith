pub mod field;
pub mod multilinear;
pub enum VerifierError { MultilinearSize, NotPowerOfTwo }
fn require(b: bool,e: VerifierError)->Result<(),VerifierError>{if b {Ok(())} else {Err(e)}}
