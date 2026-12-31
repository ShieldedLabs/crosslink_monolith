//! BLAKE3 transcript, Merkle authentication and WHIR verification.
#![forbid(unsafe_code)]

mod field;
mod hash;
mod merkle;
mod multilinear;
mod ring_switch;
mod transcript;
mod whir;

pub use field::{E, K, clmul};
pub use hash::Digest;
pub use merkle::MerklePath;
pub use multilinear::eq_eval;
pub use ring_switch::ring_switch;
pub use transcript::{RATE_SCALARS, Read, SECURITY_BITS, Transcript};
pub use whir::{
    INITIAL_FOLDING_FACTOR, MAX_LOG_INV_RATE, MIN_LOG_INV_RATE, QUERY_GRINDING_BITS,
    RESIDUAL_MAX_LOG, RS_DOMAIN_INITIAL_REDUCTION_FACTOR, RS_DOMAIN_SUBSEQUENT_REDUCTION_FACTOR,
    RowChecks, SUBSEQUENT_FOLDING_FACTOR, Subspace, WhirConfig, WhirRequest, derive_config,
    reduce_whir_for_merge, subspace_roots, verify_whir, whir_queries,
};

pub const MIN_STACKED_LOG: usize = 16;
pub const MAX_STACKED_LOG: usize = 30;
pub const MAX_STACKED_CLAIMS: usize = 512;

/// Why a proof was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerifierError {
    MultilinearSize,
    NotPowerOfTwo,
    ProofExhausted,
    GrindingNonce,
    MerkleRootMismatch,
    ProofNotConsumed,
    WhirShape,
    Blake3,
    QueryCountLadder,
    WhirFinalQuery,
    WhirTerminal,
    WhirNoTerminalLevel,
}

impl std::fmt::Display for VerifierError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = match self {
            Self::MultilinearSize => "multilinear table has the wrong size",
            Self::NotPowerOfTwo => "expected a power of two",
            Self::ProofExhausted => "proof too short",
            Self::GrindingNonce => "invalid grinding nonce",
            Self::MerkleRootMismatch => "Merkle root mismatch",
            Self::ProofNotConsumed => "proof longer than the protocol reads",
            Self::WhirShape => "invalid WHIR shape",
            Self::Blake3 => "invalid BLAKE3 reduction",
            Self::QueryCountLadder => "tabulated query count does not match the ladder",
            Self::WhirFinalQuery => "WHIR final query does not match the final polynomial",
            Self::WhirTerminal => "WHIR terminal check failed",
            Self::WhirNoTerminalLevel => "WHIR verification ended without a terminal level",
        };
        f.write_str(message)
    }
}

impl std::error::Error for VerifierError {}

fn require(condition: bool, error: VerifierError) -> Result<(), VerifierError> {
    if condition { Ok(()) } else { Err(error) }
}

/// The two claims left by the BLAKE3 reduction, before attaching the placement selectors.
pub struct BlakeOpening {
    /// The packed column's word coordinates, low bit first.
    pub point: Vec<E>,
    /// The 64 bit slices, already bound to the transcript and checked by the hook.
    pub slices: Vec<E>,
    /// Four cell coordinates followed by the call coordinates, with no window selector.
    pub memory_point: Vec<E>,
    /// The evaluations of the three memory limbs at the same point.
    pub memory_values: [E; 3],
}
