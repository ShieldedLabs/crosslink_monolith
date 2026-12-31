#![allow(dead_code)]
mod ops;
use ops as verifier;
use ops::{HashLayout, Transcript, VerifierError, F192 as F, coefficients, samples, read_layer,
    eq_table_checked, to_scalar, from_scalar, packed_dot};
type Result<T> = std::result::Result<T, VerifierError>;
macro_rules! ensure {
    ($condition:expr, $message:literal) => { if !$condition { return Err(VerifierError(1)); } };
}
