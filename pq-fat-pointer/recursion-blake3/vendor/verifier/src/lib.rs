//! One 64-way ring switch and a full-width stacked WHIR opening.
//! See README.md for the origin of the supporting modules.

#![forbid(unsafe_code)]

mod field;
mod hash;
mod merkle;
#[allow(dead_code)] // Only the PCS subset of the upstream module is used.
mod multilinear;
mod ring_switch;
#[allow(dead_code)] // The stand-alone verifier needs no bytecode replay.
mod transcript;
mod whir;

pub use field::E;
pub use hash::Digest;
use multilinear::{eq_eval, multilinear_eval};
pub use transcript::Transcript;
pub use transcript::{Read, SECURITY_BITS};

mod layout {
    pub const K_BITS: usize = 64;
    pub const MIN_STACKED_LOG: usize = 16;
    pub const MAX_STACKED_LOG: usize = 30;
}

pub const LOG_INV_RATE: usize = 1;
pub const LABEL: &[u8] = b"Crosslink BLINCS packed WHIR v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerifierError {
    MultilinearSize,
    NotPowerOfTwo,
    ProofExhausted,
    GrindingNonce,
    MerkleRootMismatch,
    ProofNotConsumed,
    WhirShape,
    QueryCountLadder,
    WhirFinalQuery,
    WhirTerminal,
    WhirNoTerminalLevel,
    Commitment,
    Claim,
}

impl std::fmt::Display for VerifierError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "packed WHIR verification failed ({self:?})")
    }
}
impl std::error::Error for VerifierError {}

fn require(condition: bool, error: VerifierError) -> Result<(), VerifierError> {
    if condition { Ok(()) } else { Err(error) }
}

/// The code shape enters Fiat-Shamir before any challenge.
pub fn shape(log_n: usize) -> Digest {
    let mut bytes = [0; 32];
    bytes[..8].copy_from_slice(&(log_n as u64).to_le_bytes());
    bytes[8..16].copy_from_slice(&(LOG_INV_RATE as u64).to_le_bytes());
    Digest(bytes)
}

/// The OOD answer must be fixed before the outer reduction samples its point.
pub fn commitment(log_n: usize, root: [u8; 32], ood: E) -> [u8; 32] {
    let mut data = LABEL.to_vec();
    data.extend(shape(log_n).0);
    data.extend(root);
    data.extend(ood.to_bytes());
    hash::keccak_hash(&data).0
}

/// The first six coordinates select the bit of each word, least significant
/// first. All other coordinates select a word in the committed polynomial.
pub fn verify(
    expected: [u8; 32],
    seed: [u8; 32],
    point: &[E],
    value: E,
    proof: &[u8],
) -> Result<(), VerifierError> {
    let log_n = point.len().checked_sub(6).ok_or(VerifierError::WhirShape)?;
    require(
        (layout::MIN_STACKED_LOG..=layout::MAX_STACKED_LOG).contains(&log_n),
        VerifierError::WhirShape,
    )?;
    let mut t = Transcript::new(proof, hash::keccak_hash(LABEL), shape(log_n), true);
    let root = t.next_digest()?;
    let z = t.samples(log_n);
    let ood = t.next_scalar()?;
    require(
        commitment(log_n, root.0, ood) == expected,
        VerifierError::Commitment,
    )?;
    require(t.next_digest()?.0 == seed, VerifierError::Claim)?;
    require(t.next_scalars(point.len())? == point, VerifierError::Claim)?;
    require(t.next_scalar()? == value, VerifierError::Claim)?;

    verify_tail(t, root, &z, ood, point, value, None).map(drop)
}

/// Finish an already bound opening, returning the scalars and Merkle paths
/// seen during verified replay in guest consumption order. `extra` is a second claim, on the words
/// themselves, over all of them.
pub fn verify_tail(
    mut t: Transcript<'_>,
    root: Digest,
    z: &[E],
    ood: E,
    point: &[E],
    value: E,
    extra: Option<(&[E], E)>,
) -> Result<Read, VerifierError> {
    let log_n = z.len();
    require(
        t.checked()
            && point.len() == 6 + log_n
            && (layout::MIN_STACKED_LOG..=layout::MAX_STACKED_LOG).contains(&log_n),
        VerifierError::WhirShape,
    )?;
    // As in leanVM's verify_keccak_batch, bind all slices before drawing the
    // map challenges. The same batching scalar weights target and basis.
    let slices = t.next_scalars(layout::K_BITS)?;
    require(
        multilinear_eval(&slices, &point[..6])? == value,
        VerifierError::Claim,
    )?;
    let (target, weight) = ring_switch::ring_switch(point[6..].to_vec(), &slices, &mut t);
    let lambda = t.sample();
    let (extra_point, extra_value) = extra.unwrap_or((z, E::ZERO));
    let extra_lambda = if extra.is_some() {
        lambda * lambda
    } else {
        E::ZERO
    };
    whir::verify_whir(
        &mut t,
        log_n,
        1 << whir::INITIAL_FOLDING_FACTOR,
        LOG_INV_RATE,
        target + lambda * ood + extra_lambda * extra_value,
        root,
        &|x| {
            weight(x) + lambda * eq_eval(z, x) + extra_lambda * eq_eval(extra_point, x)
        },
    )?;
    t.finish()
}
