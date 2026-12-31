#[derive(Clone,Copy)]
pub struct F192 { pub c0:u64, pub c1:u64,pub c2:u64 }
#[derive(Clone,Copy)]
pub struct F192Unreduced { pub c:[[u64;2];3] }
pub struct F64(pub u64);
impl F192 {
 pub fn mul_unreduced(self,_:Self)->F192Unreduced{unreachable!()}
 pub fn mul_base_unreduced(self,_:F64)->F192Unreduced{unreachable!()}
}
impl std::ops::AddAssign for F192 {fn add_assign(&mut self,_:Self){unreachable!()}}
impl std::ops::BitXorAssign for F192Unreduced {fn bitxor_assign(&mut self,_:Self){unreachable!()}}
