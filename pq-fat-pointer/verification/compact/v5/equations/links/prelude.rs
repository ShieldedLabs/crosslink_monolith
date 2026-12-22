#![allow(dead_code)]
mod ops;
use ops::{Transcript, VerifierError, F192 as F, eq_table_checked, from_scalar, packed_dot,samples};
type Result<T> = std::result::Result<T, VerifierError>;
const IO: usize = 18;
type Row = [F; IO];
macro_rules! ensure {
    ($condition:expr, $message:literal) => { if !$condition { return Err(VerifierError(1)); } };
}
