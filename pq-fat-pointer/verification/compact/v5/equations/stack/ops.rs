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

#[derive(Clone, Copy)]
pub struct E {
    pub c0: u64,
    pub c1: u64,
    pub c2: u64,
}
impl F192 {
    pub const fn new(c0: u64, c1: u64, c2: u64) -> Self { Self { c0, c1, c2 } }
}
#[derive(Clone, Copy)]
#[derive(Debug)]
pub struct VerifierError(pub u8);
pub struct Transcript<'a> { _input: &'a [u8] }
impl Transcript<'_> {
    pub fn next_scalar(&mut self) -> Result<E, VerifierError> { unreachable!() }
    pub fn sample(&mut self) -> E { unreachable!() }
}
#[derive(Debug)]
pub struct RoundError;
pub struct Reduction {
    point: Vec<F192>,
    weights: Vec<F192>,
    selector: Vec<F192>,
    claim: F192,
}
impl Reduction {
    pub fn new(_: F192, _: Vec<F192>) -> Self { unreachable!() }
    pub fn round(&mut self, _: [F192; 3], _: F192) -> Result<(), RoundError> { unreachable!() }
}
