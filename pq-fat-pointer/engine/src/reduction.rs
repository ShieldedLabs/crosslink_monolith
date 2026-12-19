//! Fold BLAKE3 inside the execution transcript. No inner commitment,
//! proof bytes, replay, Merkle paths or guest verification.
use fiat_shamir_prover::ProverState;
use lean_vm_core::cpu::{BlakeReduction, ProveError, from_scalar, to_scalar};
use native_blake3::engine::{FOLDED, Reduction, Trace};
use primitives::field::{F64, F192 as F};
use primitives::multilinear::eq_table_serial;
use verifier::{BlakeOpening, Transcript, VerifierError};

pub struct Engine {
    pub trace: Trace,
    pub log: usize,
    pub gkr: bool,
}

impl BlakeReduction for Engine {
    fn call_log(&self) -> usize {
        self.log
    }
    fn words(&self) -> &[F64] {
        primitives::cast_slice(self.trace.words())
    }
    fn reduce(&self, ps: &mut ProverState) -> Result<BlakeOpening, ProveError> {
        ps.add_scalar(F::new(u64::from(self.gkr), 0, 0));
        let (r, folded) = self
            .trace
            .reduce(|coeff| {
                ps.add_scalars(coeff);
                ps.sample()
            })
            .map_err(|_| ProveError::Blake3)?;
        if self.gkr {
            return Ok(super::gkr::prove(ps, &r, &folded));
        }
        ps.add_scalars(&folded);
        Ok(bind(r.point, &folded, ps.sample_vec(8), ps.sample_vec(4)))
    }
}

pub fn verify(
    t: &mut Transcript<'_>,
    log: usize,
    gkr: bool,
) -> Result<BlakeOpening, VerifierError> {
    if from_scalar(t.next_scalar()?) != F::new(u64::from(gkr), 0, 0) {
        return Err(VerifierError::Blake3);
    }
    let mut r = Reduction::new(
        from_scalar(t.sample()),
        t.samples(log).into_iter().map(from_scalar).collect(),
    );
    for _ in 0..log {
        let coeff = [t.next_scalar()?, t.next_scalar()?, t.next_scalar()?].map(from_scalar);
        r.round(coeff, from_scalar(t.sample()))
            .map_err(|_| VerifierError::Blake3)?;
    }
    if gkr {
        return super::gkr::verify(t, &r);
    }
    let folded: Vec<_> = t
        .next_scalars(FOLDED)?
        .into_iter()
        .map(from_scalar)
        .collect();
    r.finish(&folded).map_err(|_| VerifierError::Blake3)?;
    let mut sample = |n| t.samples(n).into_iter().map(from_scalar).collect();
    Ok(bind(r.point, &folded, sample(8), sample(4)))
}

// Both random points are sampled AFTER the folded columns. The same
// call coordinates are shared by the ring and all three memory limbs.
fn bind(calls: Vec<F>, folded: &[F], mut point: Vec<F>, mut memory_point: Vec<F>) -> BlakeOpening {
    let mut slices = [F::ZERO; 64];
    for (chunk, w) in folded
        .as_chunks::<64>()
        .0
        .iter()
        .zip(eq_table_serial(&point))
    {
        for (acc, &value) in slices.iter_mut().zip(chunk) {
            *acc += w * value;
        }
    }
    let limbs = limbs(folded, &memory_point);
    point.extend(&calls);
    memory_point.splice(0..0, calls);
    BlakeOpening {
        point: point.iter().map(to_scalar).collect(),
        slices: slices.iter().map(to_scalar).collect(),
        memory_point: memory_point.iter().map(to_scalar).collect(),
        memory_values: limbs.map(|x| to_scalar(&x)),
    }
}

pub fn limbs(folded: &[F], memory_point: &[F]) -> [F; 3] {
    // The first 18 words are the 36 u32 I/O words, low bit first.
    // A VM cell holds two u64s and a zero high limb. Slots 9..16 are zero.
    let mut limbs = [F::ZERO; 3];
    for (pair, w) in folded[..1152]
        .as_chunks::<128>()
        .0
        .iter()
        .zip(eq_table_serial(memory_point))
    {
        for (acc, bits) in limbs.iter_mut().zip(pair.as_chunks::<64>().0) {
            let word = bits
                .iter()
                .rev()
                .fold(F::ZERO, |x, &b| x * F::new(2, 0, 0) + b);
            *acc += w * word;
        }
    }
    limbs
}
