module

public import DisclosedVote
public import FlatEndorsement

/-!
# What the security goals would mean for both verifier implementations

Use the same proposed verifier for the honest distribution, adversarial
submissions, the alternative statement and the public projection of the
extraction experiment. Only the extractor's claimed output passes through
the auxiliary batch encoder. A certifying verifier never sees that batch.

These are conditional equivalences. They require a bounded format and an
actual correspondence theorem covering acceptance, rejection and faults.
No candidate implementation or proof system is supplied in this file.
-/

@[expose] public section
namespace FlatContract

open FlatSpec
open scoped ENNReal

/-- Canonical disclosure of exactly the roster and signatures returned by
    the extractor. This encoding omits the root, so the associated public
    statement must also match. -/
def Opening.batch (x : Opening) : Bytes :=
  (Disclosed.batch x.statement).encode x.witness

theorem Opening.valid_iff (x : Opening) :
    Disclosed.check x.statement.encode x.batch = true ↔
      ValidFatPointer x.statement x.witness := by
  rcases x with ⟨s, w⟩
  rw [Disclosed.check_iff]
  constructor
  · rintro ⟨t, v, same, encoding, ok⟩
    change s.encode = t.encode at same
    have eq := Statement.encode_injective same
    subst t
    have hit : w = v := (Disclosed.batch s).injective encoding
    subst v
    exact ok
  · exact fun ok => ⟨s, w, rfl, rfl, ok⟩

namespace Execution

/-- An observable success on two representable input slices. No behaviour
    is required of the machine on a mathematical list too long to pass in. -/
def Accepted (run : Verifier) (c : Config) (r : Request) : Prop :=
  Fits slice64 r ∧ run c r = .answer true

/-- A direct, deterministic test of the precise opening returned by an
    extractor. In particular, a different valid batch would not suffice. -/
def Returned (statement : Bytes) (output : Option Opening) : Prop :=
  ∃ x, output = some x ∧ statement = x.statement.encode ∧
    Disclosed.check statement x.batch = true

theorem returned_iff (statement : Bytes) (output : Option Opening) :
    Returned statement output ↔ Opens statement output := by
  constructor
  · rintro ⟨x, hit, rfl, verified⟩
    exact ⟨x, hit, rfl, x.valid_iff.mp verified⟩
  · rintro ⟨x, hit, rfl, valid⟩
    exact ⟨x, hit, rfl, x.valid_iff.mpr valid⟩

variable {S : System} {c : Config} {run : Verifier}

theorem accepted_iff (format : Format S) (implementation : Refines S slice64 run)
    (cfg : Config) (r : Request) :
    Accepted run cfg r ↔ Accepts S cfg r := by
  constructor
  · exact fun h => (implementation.accepts S h.1).mp h.2
  · intro h
    have size := Fits.of_acceptance S format h
    exact ⟨size, (implementation.accepts S size).mpr h⟩

def Success (run : Verifier) (c : Config) (s : Statement) : Option Bytes → Prop
  | none => False
  | some proof => Accepted run c ⟨s.encode, proof⟩

/-- The entire honest error probability transfers, including generation
    failure and any mass on oversized or otherwise rejected outputs. -/
theorem failure_mass (format : Format S) (implementation : Refines S slice64 run)
    (cfg : Config) (s : Statement) (w : Witness s) :
    (proveBytes S cfg s w).toOuterMeasure {x | ¬ Success run cfg s x} =
      (proveBytes S cfg s w).toOuterMeasure {x | ¬ Successful S cfg s x} := by
  have same : Success run cfg s = Successful S cfg s := by
    funext x
    apply propext
    cases x with
    | none => rfl
    | some p => exact accepted_iff format implementation cfg ⟨s.encode, p⟩
  rw [same]

def CompleteOn (run : Verifier) (S : System) (cfg : Config) (error : ℝ≥0∞) : Prop :=
  error < 1 ∧ ∀ (s : Statement) (w : Witness s), ValidFatPointer s w →
    (proveBytes S cfg s w).toOuterMeasure {x | ¬ Success run cfg s x} ≤ error

theorem complete_iff (format : Format S) (implementation : Refines S slice64 run)
    (cfg : Config) (error : ℝ≥0∞) :
    CompleteOn run S cfg error ↔ Complete S cfg error := by
  simp only [CompleteOn, Complete, failure_mass format implementation]

/-- A false accepted statement has no valid disclosed file at all. -/
def FalseVote (run : Verifier) (cfg : Config) (x : Submission) : Prop :=
  Accepted run cfg x.request ∧ ¬ ∃ data, Disclosed.check x.request.statement data = true

def Unbound (run : Verifier) (cfg : Config) (x : Submission) : Prop :=
  x.request.statement ≠ x.alternative ∧ Accepted run cfg x.request ∧
    Accepted run cfg ⟨x.alternative, x.request.proof⟩

def Missing (run : Verifier) (cfg : Config) (x : Joint) : Prop :=
  Accepted run cfg x.publicOutput.request ∧ ¬ Returned x.publicOutput.request.statement x.opening

variable {m : Model}

theorem false_iff (format : Format S) (implementation : Refines S slice64 run)
    (cfg : Config) (x : Submission) :
    FalseVote run cfg x ↔ FalseAcceptance S cfg x := by
  rw [FalseVote, accepted_iff format implementation, Disclosed.exists_iff]
  rfl

theorem unbound_iff (format : Format S) (implementation : Refines S slice64 run)
    (cfg : Config) (x : Submission) :
    Unbound run cfg x ↔ Rebinding S cfg x := by
  simp only [Unbound, Rebinding, accepted_iff format implementation]

theorem missing_iff (format : Format S) (implementation : Refines S slice64 run)
    (E : Experiment m S c) (z : E.Auxiliary) (x : Joint) :
    Missing run c x ↔ ExtractionFailure E .strict z x := by
  simp [Missing, ExtractionFailure, Prior, accepted_iff format implementation, returned_iff]

/-- A single verifier and one public experiment for all three claims. The
    opening must be extracted for copied submissions as well. Work and
    distribution bounds are preserved, without reducing the adversary class
    to cases where a machine happens to terminate. -/
structure Goals (run : Verifier) (claim : Claim m S c) : Prop where
  live : Live claim.experiment claim.budget
  errors : claim.soundness < 1 ∧ claim.binding < 1 ∧ claim.extraction + claim.distribution < 1
  sound : ∀ a z, InScope claim.experiment claim.budget a z →
    (claim.experiment.run a z).toOuterMeasure {x | FalseVote run c x} ≤ claim.soundness
  bound : ∀ a z, InScope claim.experiment claim.budget a z →
    (claim.experiment.run a z).toOuterMeasure {x | Unbound run c x} ≤ claim.binding
  knowledge : ∀ a, (∃ z, InScope claim.experiment claim.budget a z) →
    ∃ e, ∀ z, InScope claim.experiment claim.budget a z →
      (claim.experiment.jointCost a e z).fits claim.budget.extractor ∧
      Close (claim.experiment.run a z)
        ((claim.experiment.joint a e z).map Joint.publicOutput) claim.distribution ∧
      (claim.experiment.joint a e z).toOuterMeasure {x | Missing run c x} ≤ claim.extraction

theorem goals_iff (format : Format S) (implementation : Refines S slice64 run)
    (claim : Claim m S c) : Goals run claim ↔ Secure claim := by
  have falseEvent : FalseVote run c = FalseAcceptance S c :=
    funext fun x => propext (false_iff format implementation c x)
  have bindingEvent : Unbound run c = Rebinding S c :=
    funext fun x => propext (unbound_iff format implementation c x)
  have failureEvent (z : claim.experiment.Auxiliary) :
      Missing run c = ExtractionFailure claim.experiment .strict z :=
    funext fun x => propext (missing_iff format implementation claim.experiment z x)
  constructor
  · intro goal
    refine ⟨⟨goal.live, goal.errors.1, ?_⟩, ⟨goal.live, goal.errors.2.1, ?_⟩,
      ⟨goal.live, goal.errors.2.2, ?_⟩⟩
    · rw [← falseEvent]
      exact goal.sound
    · rw [← bindingEvent]
      exact goal.bound
    · simp only [← failureEvent]
      exact goal.knowledge
  · intro security
    refine ⟨security.sound.1, ⟨security.sound.2.1, security.bound.2.1, security.knowledge.2.1⟩,
      ?_, ?_, ?_⟩
    · rw [falseEvent]
      exact security.sound.2.2
    · rw [bindingEvent]
      exact security.bound.2.2
    · have works := security.knowledge.2.2
      simp only [← failureEvent] at works
      exact works

/-- Both implementations would have the identical completeness,
    computational, binding and strict extraction obligations. Equivalence
    leaves the protocol security and correspondence proofs open. -/
theorem same_goals {lean rust : Verifier} {obs : Config → Request → Resources}
    {scratch steps : Nat} (format : Format S) (correct : VerifierGoals S lean rust obs scratch steps)
    (claim : Claim m S c) (error : ℝ≥0∞) :
    (CompleteOn lean S c error ↔ CompleteOn rust S c error) ∧
      (Goals lean claim ↔ Goals rust claim) := by
  exact ⟨(complete_iff format (correct.reference slice64) c error).trans
           (complete_iff format correct.portable c error).symm,
         (goals_iff format (correct.reference slice64) claim).trans
           (goals_iff format correct.portable claim).symm⟩

end Execution
end FlatContract
