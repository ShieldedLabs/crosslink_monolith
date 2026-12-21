module

public import FlatIssuedLifetime

/-!
# M3-08 and M3-09. The same obligations for both verifier implementations

The verifier runs without any issuance information. The experiment tests
its decision and then checks the extraction duty. These theorems require
proofs of total correspondence. Neither implementation is assumed correct
by definition.
-/

@[expose] public section
namespace FlatIssued
open FlatSpec FlatContract
open scoped ENNReal

variable {m : Model} {S : System} {c : Config} {run : Verifier}

/-- `Execution.Missing` includes acceptance and the failure of the
    independent disclosed-batch check on the extractor output. -/
def Missing (run : Verifier) (E : Experiment m S c) (z : E.Auxiliary) (x : Joint) : Prop :=
  Execution.Missing run c x ∧ x.publicOutput.request ∉ E.history z

theorem missing_iff (format : Format S) (implementation : Refines S slice64 run)
    (E : Experiment m S c) (z : E.Auxiliary) (x : Joint) :
    Missing run E z x ↔ ExtractionFailure E .issuedOnly z x := by
  rw [Missing, Execution.missing_iff format implementation E z, failure_iff]

/-- A test classifier fed the actual decision agrees with the revised
    event, conditional on the integrity of its public receipt list. -/
theorem machine_duty (format : Format S) (implementation : Refines S slice64 run)
    (E : Experiment m S c) (z : E.Auxiliary) (x : Joint)
    (rs : List Receipt) (accepted : Bool)
    (same : ∀ q, Receipt.mk c q ∈ rs ↔ q ∈ E.history z)
    (correct : accepted = true ↔ Execution.Accepted run c x.publicOutput.request) :
    Missing run E z x ↔ duty accepted rs c x.publicOutput.request = .extract ∧
      ¬ Execution.Returned x.publicOutput.request.statement x.opening := by
  rw [missing_iff format implementation, Execution.returned_iff]
  exact decision E z x rs accepted same
    (correct.trans (Execution.accepted_iff format implementation ..))

structure MachineGoals (run : Verifier) (p : Profile m S c) : Prop where
  provenance : p.setup.Faithful
  live : Live p.claim.experiment p.claim.budget
  errors : p.claim.soundness < 1 ∧ p.claim.binding < 1 ∧
    p.claim.extraction + p.claim.distribution < 1
  sound : ∀ a z, InScope p.claim.experiment p.claim.budget a z →
    (p.claim.experiment.run a z).toOuterMeasure {x | Execution.FalseVote run c x} ≤ p.claim.soundness
  bound : ∀ a z, InScope p.claim.experiment p.claim.budget a z →
    (p.claim.experiment.run a z).toOuterMeasure {x | Execution.Unbound run c x} ≤ p.claim.binding
  knowledge : ∀ a, (∃ z, InScope p.claim.experiment p.claim.budget a z) →
    ∃ e, ∀ z, InScope p.claim.experiment p.claim.budget a z →
      (p.claim.experiment.jointCost a e z).fits p.claim.budget.extractor ∧
      Close (p.claim.experiment.run a z)
        ((p.claim.experiment.joint a e z).map Joint.publicOutput) p.claim.distribution ∧
      (p.claim.experiment.joint a e z).toOuterMeasure
        {x | Missing run p.claim.experiment z x} ≤ p.claim.extraction

theorem goals_iff (format : Format S) (implementation : Refines S slice64 run)
    (p : Profile m S c) : MachineGoals run p ↔ Secure p := by
  have falseEvent : Execution.FalseVote run c = FalseAcceptance S c :=
    funext fun x => propext (Execution.false_iff format implementation c x)
  have bindingEvent : Execution.Unbound run c = Rebinding S c :=
    funext fun x => propext (Execution.unbound_iff format implementation c x)
  have failureEvent (z : p.claim.experiment.Auxiliary) :
      Missing run p.claim.experiment z = ExtractionFailure p.claim.experiment .issuedOnly z :=
    funext fun x => propext (missing_iff format implementation p.claim.experiment z x)
  constructor
  · intro goal
    refine ⟨goal.provenance, ⟨goal.live, goal.errors.1, ?_⟩, ⟨goal.live, goal.errors.2.1, ?_⟩,
      ⟨goal.live, goal.errors.2.2, ?_⟩⟩
    · rw [← falseEvent]
      exact goal.sound
    · rw [← bindingEvent]
      exact goal.bound
    · simp only [← failureEvent]
      exact goal.knowledge
  · intro security
    refine ⟨security.provenance, security.sound.1,
      ⟨security.sound.2.1, security.bound.2.1, security.knowledge.2.1⟩, ?_, ?_, ?_⟩
    · rw [falseEvent]
      exact security.sound.2.2
    · rw [bindingEvent]
      exact security.bound.2.2
    · simp only [failureEvent]
      exact security.knowledge.2.2

/-- Equivalence preserves zero honest error as well as the model, access,
    budget and distribution guarantees. It supplies no security estimate. -/
theorem same_goals {lean rust : Verifier} {obs : Config → Request → Resources}
    {scratch steps : Nat} (format : Format S)
    (correct : VerifierGoals S lean rust obs scratch steps) (p : Profile m S c) :
    (Execution.CompleteOn lean S c 0 ↔ Execution.CompleteOn rust S c 0) ∧
      (MachineGoals lean p ↔ MachineGoals rust p) :=
  ⟨(Execution.complete_iff format (correct.reference slice64) c 0).trans
     (Execution.complete_iff format correct.portable c 0).symm,
    (goals_iff format (correct.reference slice64) p).trans
     (goals_iff format correct.portable p).symm⟩

end FlatIssued
