use core::ops::{Add, Mul};

#[derive(Clone, Copy)]
pub struct W;
pub struct Builder;
pub struct Context;
pub struct Statement {
    pub context: Context,
}

impl Context {
    pub fn selected(&self, _i: u16) -> bool { unimplemented!() }
}
impl Builder {
    pub fn zero(&self) -> W { unimplemented!() }
    pub fn one(&self) -> W { unimplemented!() }
}
impl W {
    pub fn bits<const N: usize>(self) -> [Self; N] { unimplemented!() }
    pub fn is_zero(self) { unimplemented!() }
    pub fn equal(self, _other: Self) { unimplemented!() }
    pub fn nonzero(self) { unimplemented!() }
}
impl Add for W {
    type Output = Self;
    fn add(self, _rhs: Self) -> Self { unimplemented!() }
}
impl Mul for W {
    type Output = Self;
    fn mul(self, _rhs: Self) -> Self { unimplemented!() }
}
