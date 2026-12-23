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
impl std::ops::MulAssign for F192 {
    fn mul_assign(&mut self, rhs: Self) { *self = *self * rhs; }
}
