#[derive(Clone, Copy)]
pub struct F192 {
    c0: u64,
    c1: u64,
    c2: u64,
}
impl F192 {
    pub const ONE: Self = Self { c0: 1, c1: 0, c2: 0 };
    pub const ZERO: Self = Self { c0: 0, c1: 0, c2: 0 };
}
impl PartialEq for F192 {
    fn eq(&self, _: &Self) -> bool { unreachable!() }
}
impl std::ops::Add for F192 {
    type Output = Self;
    fn add(self, _: Self) -> Self { unreachable!() }
}
impl std::ops::Mul for F192 {
    type Output = Self;
    fn mul(self, _: Self) -> Self { unreachable!() }
}
impl std::ops::AddAssign for F192 {
    fn add_assign(&mut self, _: Self) { unreachable!() }
}

#[derive(Clone, Copy)]
pub struct E(pub u64, pub u64, pub u64);
pub struct BlakeOpening {
    pub point: Vec<E>,
    pub slices: Vec<E>,
}
#[derive(Clone,Copy)]
pub struct VerifierError(pub u8);
pub struct Transcript<'a> { pub input: &'a [u8] }
impl Transcript<'_> {
    pub fn next_scalars(&mut self, _: usize) -> Result<Vec<E>, VerifierError> { unreachable!() }
}
pub trait HashLayout {
    fn high_log(&self) -> usize;
    fn block_log(&self) -> usize;
    fn groups(&self) -> usize;
}
pub fn samples(_: &mut Transcript<'_>, _: usize) -> Vec<F192> { unreachable!() }
pub fn read_layer(_: &mut Transcript<'_>, _: usize, _: F192) -> Result<(Vec<F192>, F192), VerifierError> {
    unreachable!()
}
pub fn eq_table_serial(_: &[F192]) -> Vec<F192> { unreachable!() }
pub fn to_scalar(_: &F192) -> E { unreachable!() }
pub fn from_scalar(_: E) -> F192 { unreachable!() }
pub fn packed_dot<T>(_: &[F192], _: &[T], _: impl Fn(&T) -> F192) -> F192 { unreachable!() }
pub fn coefficients(_: &impl HashLayout, _: &BlakeOpening) -> (Vec<F192>, Vec<F192>) { unreachable!() }
impl Transcript<'_> {
    pub fn next_scalar(&mut self) -> Result<E, VerifierError> { unreachable!() }
    pub fn sample(&mut self) -> E { unreachable!() }
}
pub fn eq_table_checked(_: &[F192]) -> Vec<F192> { unreachable!() }
