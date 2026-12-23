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
impl F192 {
    pub const fn new(c0: u64, c1: u64, c2: u64) -> Self {
        Self { c0, c1, c2 }
    }
}

#[derive(Clone, Copy)]
pub struct E {
    pub c0: u64,
    pub c1: u64,
    pub c2: u64,
}

#[derive(Clone, Copy)]
pub struct VerifierError(pub u8);

pub struct Transcript<'a> { pub input: &'a [u8] }
impl Transcript<'_> {
    pub fn next_scalar(&mut self) -> Result<E, VerifierError> { unreachable!() }
    pub fn sample(&mut self) -> E { unreachable!() }
}
#[allow(non_upper_case_globals)]
impl VerifierError { pub const Blake3: Self = Self(1); }
impl Transcript<'_> {
    pub fn samples(&mut self, _: usize) -> Vec<E> { unreachable!() }
    pub fn next_scalars(&mut self, _: usize) -> Result<Vec<E>, VerifierError> { unreachable!() }
}
pub struct Reduction;
impl Reduction { pub fn claim(&self) -> F192 { unreachable!() } }
pub struct BlakeOpening;
pub fn read_layer(_: &mut Transcript<'_>, _: usize, _: F192)
    -> Result<(Vec<F192>, F192), VerifierError> { unreachable!() }
pub fn wiring(_: &Reduction, _: &[F192], _: &[F192], _: F192, _: bool)
    -> (Vec<F192>, F192) { unreachable!() }
pub fn check_linear(_: &[F192], _: &[F192], _: &[F192]) -> F192 { unreachable!() }
pub fn opening(_: &Reduction, _: Vec<F192>, _: Vec<F192>, _: Vec<F192>, _: [F192; 2])
    -> BlakeOpening { unreachable!() }
pub fn converted(_: Vec<E>) -> Vec<F192> { unreachable!() }
