#![allow(dead_code)]
mod ops;
use ops::{gkr, verifier, packing, active_weight, read_sumcheck, batch_slice, claim_eq};
use ops::{Circuit, Digest, E, StackShape, Transcript, Error, RingWeight};
type Result<T> = std::result::Result<T, Error>;

struct Opening<'a, W> {
    transcript: Transcript<'a>,
    shape: StackShape,
    root: Digest,
    target: verifier::E,
    basis: W,
}

struct Basis {
    a: E,
    weight: RingWeight,
    claims: Vec<(Vec<E>,E)>,
}
impl Basis {
    fn at(&self, point: &[E]) -> E {
        batch_slice(self.a, self.weight.at(point), &self.claims, |(p, _)| claim_eq(p, point))
    }
}


fn basis_at(basis: &Basis, query: &[E]) -> E {
    basis.at(query)
}
