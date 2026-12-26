//! BLAKE3 compression rows and their reduction for the Crosslink engine.
#![forbid(unsafe_code)]

mod circuit;
pub mod engine;
mod sumcheck;

use anyhow::{Result, ensure};
use primitives::{field::F192 as F, multilinear::eq_table_serial};
use rayon::prelude::*;

pub use circuit::compress;
pub type Call = [u32; 36];
const IO_BITS: usize = 36 * 32;
const CARRY_BITS: usize = 336 * 32;
const USED_BITS: usize = IO_BITS + CARRY_BITS;
