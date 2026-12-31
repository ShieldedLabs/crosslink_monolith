//! Adapter for the extracted commitment, challenge and evaluation order.

use verifier::{Digest, Transcript, VerifierError};

struct Reader<'a, 'p>(&'a mut Transcript<'p>);

impl compact::OodReader for Reader<'_, '_> {
    type Error = VerifierError;

    fn root(&mut self) -> Result<[u8; 32], Self::Error> {
        self.0.next_digest().map(|digest| digest.0)
    }

    fn draw(&mut self) {
        self.0.sample();
    }

    fn value(&mut self) -> Result<(), Self::Error> {
        self.0.next_scalar().map(|_| ())
    }
}

pub(super) fn read(t: &mut Transcript<'_>, count: usize) -> Result<Digest, VerifierError> {
    compact::read_ood(&mut Reader(t), count).map(Digest)
}
