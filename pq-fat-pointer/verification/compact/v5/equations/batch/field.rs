#[derive(Clone, Copy)]
pub struct E(pub u64, pub u64, pub u64);
impl E {
    pub const ZERO: Self = Self(0, 0, 0);
    pub const ONE: Self = Self(1, 0, 0);
    pub const GEN: Self = Self(2, 0, 0);
    pub fn square(self) -> Self { unreachable!() }
}
impl std::ops::Mul for E {
    type Output = Self;
    fn mul(self, _: Self) -> Self { unreachable!() }
}
impl std::ops::Add for E {
    type Output = Self;
    fn add(self, _: Self) -> Self { unreachable!() }
}
impl std::ops::MulAssign for E {
    fn mul_assign(&mut self, _: Self) { unreachable!() }
}
impl std::ops::AddAssign for E {
    fn add_assign(&mut self, _: Self) { unreachable!() }
}
