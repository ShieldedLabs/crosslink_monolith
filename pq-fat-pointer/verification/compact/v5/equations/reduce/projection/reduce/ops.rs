#[derive(Clone,Copy)]
pub struct E { pub c0: u64, pub c1: u64, pub c2: u64 }
pub type Digest = [u8; 32];
#[derive(Clone,Copy)]
pub struct F { pub c0: u64, pub c1: u64, pub c2: u64 }
#[derive(Clone,Copy)]
pub struct StackShape { pub mu: usize, pub n_lanes: usize }
pub struct Error(pub u8);
pub struct Transcript<'a> { pub input: &'a [u8] }
pub struct Reduction { pub point: Vec<F>, pub weights: Vec<F>, pub selector: Vec<F>, pub claim: F }
pub struct BlakeOpening { pub point: Vec<E>, pub slices: Vec<E> }
impl Transcript<'_> {
    pub fn new(_: &[u8], _: Digest, _: Digest, _: bool) -> Transcript<'_> { unreachable!() }
    pub fn next_digest(&mut self) -> Result<Digest,Error> { unreachable!() }
    pub fn samples(&mut self, _: usize) -> Vec<E> { unreachable!() }
    pub fn next_scalar(&mut self) -> Result<E,Error> { unreachable!() }
    pub fn sample(&mut self) -> E { unreachable!() }
}
pub trait Circuit {
    fn shape(&self) -> StackShape;
    fn log(&self) -> usize;
    fn active(&self) -> usize;
    fn block_log(&self) -> usize;
    fn groups(&self) -> usize;
    fn high_log(&self) -> usize;
    fn verify_links(&self, t: &mut Transcript<'_>) -> Result<(Vec<F>, F),Error>;
}
pub fn active_weight(_: &[F], _: usize) -> F { unreachable!() }
pub fn read_sumcheck(_: &mut Transcript<'_>, _: usize) -> Result<Reduction,Error> { unreachable!() }
pub fn batch_slice<T>(_: E, _: E, _: &[T], _: impl Fn(&T) -> E) -> E { unreachable!() }
pub fn claim_eq(_: &[E], _: &[E]) -> E { unreachable!() }
pub mod gkr {
    use super::*;
    pub fn verify_scaled(_: &mut Transcript<'_>, _: &Reduction, _: F) -> Result<BlakeOpening,Error> { unreachable!() }
}
pub struct RingWeight;
impl RingWeight {
    pub fn at(&self, _: &[E]) -> E { unreachable!() }
}
pub mod verifier {
    use super::{RingWeight, Transcript};
    pub use super::E;
    pub fn ring_switch(_: Vec<E>, _: &[E], _: &mut Transcript<'_>) -> (E, RingWeight) { unreachable!() }
}
pub mod packing {
    use super::*;
    pub fn verify(_: &mut Transcript<'_>, _: &impl Circuit, _: &BlakeOpening) -> Result<(Vec<E>, Vec<E>),Error> { unreachable!() }
    pub fn verify_points(_: &mut Transcript<'_>, _: &impl Circuit, _: &[F], _: F) -> Result<Vec<(Vec<E>,E)>,Error> { unreachable!() }
}
