#![allow(dead_code)]
mod ops;
use ops::{Transcript,VerifierError,F192 as F,samples,verify_dot,Path};
type Result<T> = std::result::Result<T, VerifierError>;
type Digest = [u8;32];
const IO: usize = 18;
type Row = [F;IO];
mod wiring { pub use crate::ops::evaluate_with; }
mod checked_eq { pub use crate::ops::eq_table_checked; }
