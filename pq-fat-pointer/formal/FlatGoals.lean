module

public import FlatGames
public import FlatRefinement

/-!
# Open goals at the flat application design checkpoint

The definitions below state the proposed obligations. There is no instance
of a candidate system, no assigned error, and no theorem asserting that the
production protocol or either implementation meets them. A review must also
audit the adequacy of the chosen system and experiment semantics.
-/

@[expose] public section
namespace FlatContract
open FlatSpec
open scoped ENNReal

/-- Each profile and each adversary model need explicit, separately
    justified resource bounds and failure probabilities. -/
structure Claim (m : Model) (S : System) (c : Config) where
  experiment : Experiment m S c
  budget : Budget m
  soundness : ℝ≥0∞
  binding : ℝ≥0∞
  extraction : ℝ≥0∞
  distribution : ℝ≥0∞

variable {m : Model} {S : System} {c : Config}

/-- The strict goal covers all accepted submissions. No provenance
    exception has been approved for either model. -/
structure Secure (claim : Claim m S c) : Prop where
  sound : ComputationalSoundness claim.experiment claim.budget claim.soundness
  bound : StatementBinding claim.experiment claim.budget claim.binding
  knowledge : KnowledgeSoundness claim.experiment claim.budget .strict
    claim.extraction claim.distribution

def ClassicalGoal (claim : Claim .classical S c) : Prop := Secure claim
def QuantumGoal (claim : Claim .quantum S c) : Prop := Secure claim

/-- Require the same application, format and verifier in both models.
    A disabled profile has no certification claim. It must be rejected. -/
structure ProtocolGoals (S : System) (generation : Config → ℝ≥0∞)
    (classic : ∀ cfg, Claim .classical S cfg)
    (quantum : ∀ cfg, Claim .quantum S cfg) : Prop where
  format : Format S
  complete : ∀ cfg, S.enabled cfg → Complete S cfg (generation cfg)
  classical : ∀ cfg, S.enabled cfg → ClassicalGoal (classic cfg)
  postQuantum : ∀ cfg, S.enabled cfg → QuantumGoal (quantum cfg)

/-- Declaration-level targets for the two implementations. In addition
    to these logical statements, the Rust proof needs a faithful semantics
    of target execution, input buffer ownership and resource observations. -/
structure VerifierGoals (S : System) (lean rust : Verifier)
    (observed : Config → Request → Resources) (scratch steps : Nat) : Prop where
  reference : ∀ n, Refines S n lean
  portable : Refines S slice64 rust
  resource : RejectsEarly S slice64 scratch steps observed

theorem VerifierGoals.agreement {lean rust : Verifier} {obs : Config → Request → Resources}
    {scratch steps : Nat} (h : VerifierGoals S lean rust obs scratch steps)
    (cfg : Config) (r : Request) (size : Fits slice64 r) : lean cfg r = rust cfg r :=
  Refines.agree S (h.reference slice64) h.portable size

/-- False acceptance by a terminating implementation on representable
    buffers. Restricting this event to actual slices cannot increase the
    probability of the corresponding mathematical event. -/
def MachineFalse (run : Verifier) (cfg : Config) (n : Nat) (x : Submission) : Prop :=
  Fits n x.request ∧ run cfg x.request = .answer true ∧ ¬ TrueBytes x.request.statement

/-- A correspondence proof transfers a supplied soundness theorem.
    Correspondence alone supplies no bound. -/
theorem ComputationalSoundness.transfer {E : Experiment m S c} {B : Budget m}
    {err : ℝ≥0∞} (h : ComputationalSoundness E B err) {n : Nat} {run : Verifier}
    (correct : Refines S n run) (a : E.Program) (z : E.Auxiliary) (scope : InScope E B a z) :
    (E.run a z).toOuterMeasure {x | MachineFalse run c n x} ≤ err := by
  apply le_trans _ (h.2.2 a z scope)
  apply (E.run a z).toOuterMeasure.mono
  intro x failed
  change MachineFalse run c n x at failed
  exact ⟨(correct.accepts S failed.1).mp failed.2.1, failed.2.2⟩

/-- An extracted opening witnesses the *submitted* bytes. Its roster
    satisfies the quorum, and all of its selected signatures authenticate
    that one vote under distinct verification keys. -/
theorem Opens.accountable {st : Bytes} {o : Option Opening} (h : Opens st o) :
    ∃ x, o = some x ∧ st = x.statement.encode ∧
      x.statement.rosterRoot = rosterDigest x.witness.roster ∧
      2 * totalStake x.witness.roster < 3 * signedStake x.witness.roster ∧
      Function.Injective (fun i => (x.witness.roster i).key) ∧
      x.statement.signers.Nonempty ∧
      ∀ i ∈ x.statement.signers,
        ∃ σ, x.witness.signatureAt i = some σ ∧
          Signed x.statement.vote (x.witness.roster i).key σ := by
  obtain ⟨x, returned, bytes, valid⟩ := h
  exact ⟨x, returned, bytes, valid.commitment.symm, valid.admission.quorum,
    valid.admission.distinct, valid.admission.signers_nonempty, valid.signed⟩

end FlatContract
