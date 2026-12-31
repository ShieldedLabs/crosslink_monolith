#[derive(Debug)]
pub enum SumcheckError {
    Transcript(VerifierError),
    Round(RoundError),
}
impl From<VerifierError> for SumcheckError {
    fn from(e: VerifierError) -> Self { Self::Transcript(e) }
}
impl From<RoundError> for SumcheckError {
    fn from(e: RoundError) -> Self { Self::Round(e) }
}
