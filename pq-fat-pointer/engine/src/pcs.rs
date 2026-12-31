//! Stacked WHIR commitment and opening for the packed BLAKE3 witness.
use fiat_shamir_prover::ProverState;
use primitives::field::{F64, F192};

pub use ::pcs::Words;
use ::pcs::ood::ood_sample;
use ::pcs::stack_open::open_stacked_with_lanes;
pub use ::pcs::stack_open::{LaneEvaluations, RingSwitchClaim, RingSwitchOpen, StackClaim};
/// Keep less of the level-0 codeword than the machine's default, from level 1: fewer bytes
/// stay in memory and the opening rebuilds the rows it needs from the stack.
pub use ::pcs::whir::set_low_memory_level as set_low_memory_commit;
use ::pcs::whir::{ProverData, commit as whir_commit};

/// Row-batch lanes `2^LOG_BATCH`: the Merkle leaf width (`2^LOG_BATCH` F64
/// = 512 bytes/leaf) IS WHIR's INITIAL folding factor: the L0 commit is
/// reused, so the two are one knob ([`verifier::INITIAL_FOLDING_FACTOR`]).
/// Larger ⇒ far fewer Merkle nodes to hash at the cost of fatter query openings.
pub(crate) const LOG_BATCH: usize = verifier::INITIAL_FOLDING_FACTOR;
use verifier::MIN_STACKED_LOG;

/// A committed `K`-valued witness plus the data needed to open it. The witness
/// itself is not retained (the caller still owns it and passes it back to
/// [`open_with_lanes`]), so committing costs no extra full-trace copy.
pub struct Committed {
    /// Codeword and Merkle tree retained for opening.
    pub prover_data: ProverData,
    /// `log2` of the witness length in F64 words.
    pub mu: usize,
    /// L0 inverse-rate logarithm bound into the transcript before this commitment.
    pub log_inv_rate: usize,
    /// The OOD sample's claim ([`::pcs::ood`]), which the opening discharges after the caller's.
    pub ood: StackClaim,
}

/// Commit a `K`-valued witness of `2^μ` words (`μ ≥ MIN_STACKED_LOG`, from
/// the verifier profile), bind its root into the transcript
/// before any challenge is sampled, and take its OOD sample ([`::pcs::ood`]).
///
/// `witness` is the stack truncated to the lane blocks that carry data
/// ([`StackShape::committed_len`]); the zero tail past them is
/// neither encoded nor hashed, and the resulting commitment is the same one the
/// full `2^μ` witness would have produced.
pub fn commit(
    ps: &mut ProverState,
    witness: &[F64],
    shape: StackShape,
    log_inv_rate: usize,
) -> Committed {
    commit_inner(ps, witness, shape, log_inv_rate, None)
}

/// Keep the OOD evaluation of each committed lane for the first WHIR rounds.
pub fn commit_with_lanes(
    ps: &mut ProverState,
    witness: &[F64],
    shape: StackShape,
    log_inv_rate: usize,
) -> (Committed, Vec<F192>) {
    let mut lanes = Vec::new();
    let committed = commit_inner(ps, witness, shape, log_inv_rate, Some(&mut lanes));
    (committed, lanes)
}

fn commit_inner(
    ps: &mut ProverState,
    witness: &[F64],
    shape: StackShape,
    log_inv_rate: usize,
    save: Option<&mut Vec<F192>>,
) -> Committed {
    let mu = shape.mu;
    assert!(
        mu >= MIN_STACKED_LOG,
        "witness must be ≥ 2^{MIN_STACKED_LOG} elements (padded by the stack layout)"
    );
    assert_eq!(
        witness.len(),
        shape.committed_len(),
        "witness must be the committed lanes"
    );
    let (commitment, prover_data) = whir_commit(witness, mu, log_inv_rate);
    ps.add_root(&commitment.root);
    let ood = if let Some(lanes) = save {
        use primitives::multilinear::{eq_table_serial, mle_eval};
        let low_point = ps.sample_vec(mu);
        let (low, high) = low_point.split_at(mu - LOG_BATCH);
        let width = 1 << low.len();
        *lanes = tracing::info_span!("OOD").in_scope(|| {
            parallel::map_collect(shape.n_lanes, |i| {
                mle_eval(&witness[i * width..][..width], low)
            })
        });
        let value = lanes
            .iter()
            .zip(eq_table_serial(high))
            .map(|(&v, w)| v * w)
            .sum();
        ps.add_scalar(value);
        StackClaim::Point {
            offset: 0,
            low_point,
            value,
        }
    } else {
        ood_sample(ps, witness, mu)
    };
    Committed {
        prover_data,
        mu,
        log_inv_rate,
        ood,
    }
}

/// Open the claims and the out-of-domain evaluation in one WHIR proof.
pub fn open_with_lanes(
    ps: &mut ProverState,
    c: Committed,
    q: Words,
    points: &[StackClaim],
    ring: &RingSwitchOpen,
    lanes: Option<LaneEvaluations>,
) {
    let lane_block = 1usize << (c.mu - LOG_BATCH);
    assert_eq!(
        q.len() % lane_block,
        0,
        "witness must be whole committed lanes"
    );
    assert!(
        q.len() <= 1usize << c.mu,
        "witness must fit the announced size"
    );
    let cfg = verifier::derive_config(c.mu, c.log_inv_rate).unwrap_or_else(|e| {
        panic!(
            "whir config for mu={}, log_inv_rate={}: {e}",
            c.mu, c.log_inv_rate
        )
    });
    let points = [points, &[c.ood]].concat();
    open_stacked_with_lanes(ps, c.mu, q, c.prover_data, &cfg, &points, ring, lanes)
}

#[derive(Clone, Copy, Debug)]
pub struct StackShape {
    pub mu: usize,
    pub n_lanes: usize,
}

impl StackShape {
    /// Number of words in the committed lanes.
    pub fn committed_len(&self) -> usize {
        assert!(self.mu >= LOG_BATCH, "a stack is at least one lane block");
        self.n_lanes << (self.mu - LOG_BATCH)
    }
}

/// A field element in the `verifier` crate's type, and back: the same limbs, no arithmetic.
pub fn to_scalar(value: &F192) -> verifier::E {
    verifier::E::new(value.c0, value.c1, value.c2)
}

pub fn from_scalar(value: verifier::E) -> F192 {
    F192::new(value.c0, value.c1, value.c2)
}
