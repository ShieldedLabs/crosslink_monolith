#[derive(Clone, Copy, Debug)]
pub struct F192 {
    c0: u64,
    c1: u64,
    c2: u64,
}
#[derive(Clone, Copy)]
pub struct VerifierError(pub u8);
pub struct Transcript<'a> { pub input: &'a [u8] }
pub struct Path;
pub fn log(_: &crate::Instance) -> usize { unreachable!() }
pub fn samples(_: &mut Transcript<'_>, _: usize) -> Vec<F192> { unreachable!() }
pub fn eq_table_checked(_: &[F192]) -> Vec<F192> { unreachable!() }
pub fn evaluate_with(_: &[Path], _: &[F192], _: &[F192], _: &[F192;18], _: [u64;4],
    _: impl Fn(&[F192]) -> Vec<F192>,
) -> Result<(F192,[F192;18]),VerifierError> { unreachable!() }
pub fn verify_dot(_: &mut Transcript<'_>, _: usize,
    _: impl FnOnce(&[F192]) -> Result<(F192,[F192;18]),VerifierError>,
) -> Result<(Vec<F192>,F192),VerifierError> { unreachable!() }
