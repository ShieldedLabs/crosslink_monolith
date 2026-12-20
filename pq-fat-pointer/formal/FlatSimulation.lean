module

public import FlatGoals

/-!
# Coverage of a concrete experiment by a proved experiment

Both experiments have the same adversary model, configuration, statement
language and verifier. A proof for a simplified experiment applies to
another only after showing that it covers the programs and resources of
interest. The public and extractor simulations are distinct obligations.
The bounds here concern measured, classical outputs, even for quantum
programs. This does not construct an oracle or give a computational
indistinguishability argument, an extractor, or a numerical security level.
-/

@[expose] public section
namespace FlatContract
open scoped ENNReal

variable {m : Model} {S : System} {c : Config}

/-- The costs and the distributions in the experiment being covered must
    be justified externally. The program and advice translations are fixed
    before an extractor is selected. Translating an extractor can depend
    on the program, never on the individual auxiliary input. -/
structure OutputSimulation (actual proved : Claim m S c) (output : ℝ≥0∞) where
  live : Live actual.experiment actual.budget
  program : actual.experiment.Program → proved.experiment.Program
  input : actual.experiment.Program → actual.experiment.Auxiliary → proved.experiment.Auxiliary
  covers : ∀ a z, InScope actual.experiment actual.budget a z →
    InScope proved.experiment proved.budget (program a) (input a z)
  publicLaw : ∀ a z, InScope actual.experiment actual.budget a z →
    Close (actual.experiment.run a z)
      (proved.experiment.run (program a) (input a z)) output

/-- Additionally simulate the extractor, keeping the same program and
    auxiliary input translations. -/
structure Simulation (actual proved : Claim m S c) (output joint : ℝ≥0∞)
    extends OutputSimulation actual proved output where
  back : actual.experiment.Program → proved.experiment.Extractor → actual.experiment.Extractor
  extractor : ∀ a z, InScope actual.experiment actual.budget a z →
    ∀ e, (proved.experiment.jointCost (program a) e (input a z)).fits proved.budget.extractor →
      (actual.experiment.jointCost a (back a e) z).fits actual.budget.extractor ∧
      ∀ event : Set Joint,
        let p := (actual.experiment.joint a (back a e) z).toOuterMeasure event
        let q := (proved.experiment.joint (program a) e (input a z)).toOuterMeasure event
        p ≤ q + joint ∧ q ≤ p + joint

/-- All four allowances must fit the proposed claim. A loss on the joint
    law can affect the extraction failure event and the marginal law. -/
structure Simulation.Allocation (actual proved : Claim m S c)
    (output joint : ℝ≥0∞) : Prop where
  sound : proved.soundness + output ≤ actual.soundness
  binding : proved.binding + output ≤ actual.binding
  extraction : proved.extraction + joint ≤ actual.extraction
  distribution : output + proved.distribution + joint ≤ actual.distribution
  nontrivial : actual.soundness < 1 ∧ actual.binding < 1 ∧
    actual.extraction + actual.distribution < 1

namespace Simulation
variable {actual proved : Claim m S c} {output joint : ℝ≥0∞}

private theorem triangle {p q r : PMF Submission} {u v : ℝ≥0∞}
    (a : Close p q u) (b : Close q r v) : Close p r (u + v) := by
  intro event
  constructor
  · apply (a event).1.trans
    apply (add_le_add (b event).1 le_rfl).trans
    rw [add_assoc, add_comm v u]
  · apply (b event).2.trans
    apply (add_le_add (a event).2 le_rfl).trans
    rw [add_assoc]

/-- The output laws alone suffice for computational soundness. -/
theorem sound (h : OutputSimulation actual proved output)
    (slack : proved.soundness + output ≤ actual.soundness) (limit : actual.soundness < 1)
    (certified : ComputationalSoundness proved.experiment proved.budget proved.soundness) :
    ComputationalSoundness actual.experiment actual.budget actual.soundness := by
  refine ⟨h.live, limit, ?_⟩
  intro a z hz
  exact (h.publicLaw a z hz {x | FalseAcceptance S c x}).1.trans
    ((add_le_add (certified.2.2 _ _ (h.covers a z hz)) le_rfl).trans slack)

/-- Statement binding also needs only the public submission law. This
    law includes the alternative statement chosen by the adversary. -/
theorem binding (h : OutputSimulation actual proved output)
    (slack : proved.binding + output ≤ actual.binding) (limit : actual.binding < 1)
    (certified : StatementBinding proved.experiment proved.budget proved.binding) :
    StatementBinding actual.experiment actual.budget actual.binding := by
  refine ⟨h.live, limit, ?_⟩
  intro a z hz
  exact (h.publicLaw a z hz {x | Rebinding S c x}).1.trans
    ((add_le_add (certified.2.2 _ _ (h.covers a z hz)) le_rfl).trans slack)

variable (h : Simulation actual proved output joint)
  (fit : Allocation actual proved output joint)
include h fit

/-- For strict extraction the failure event depends on the joint output
    alone. The public law by itself supplies no bound for that event. -/
theorem knowledge (certified : KnowledgeSoundness proved.experiment proved.budget .strict
    proved.extraction proved.distribution) :
    KnowledgeSoundness actual.experiment actual.budget .strict
      actual.extraction actual.distribution := by
  refine ⟨h.live, fit.nontrivial.2.2, ?_⟩
  intro a active
  obtain ⟨z₀, valid⟩ := active
  obtain ⟨e, works⟩ := certified.2.2 (h.program a) ⟨h.input a z₀, h.covers a z₀ valid⟩
  refine ⟨h.back a e, ?_⟩
  intro z scope
  obtain ⟨cost, close, bound⟩ := works (h.input a z) (h.covers a z scope)
  obtain ⟨budget, near⟩ := h.extractor a z scope e cost
  refine ⟨budget, ?_, ?_⟩
  · have projected : Close
        ((proved.experiment.joint (h.program a) e (h.input a z)).map Joint.publicOutput)
        ((actual.experiment.joint a (h.back a e) z).map Joint.publicOutput) joint := by
      intro event
      rw [PMF.toOuterMeasure_map_apply, PMF.toOuterMeasure_map_apply]
      exact (near (Joint.publicOutput ⁻¹' event)).symm
    intro event
    have both := triangle (triangle (h.publicLaw a z scope) close) projected event
    exact ⟨both.1.trans (add_le_add le_rfl fit.distribution),
      both.2.trans (add_le_add le_rfl fit.distribution)⟩
  · refine (near {x | ExtractionFailure actual.experiment .strict z x}).1.trans ?_
    exact (add_le_add bound le_rfl).trans fit.extraction

/-- The model parameter is shared. In particular no classical proof is
    promoted to a quantum result by this theorem. The proof also leaves
    the signing-history and authorisation goals separate. -/
theorem transfer (certified : Secure proved) : Secure actual :=
  ⟨sound h.toOutputSimulation fit.sound fit.nontrivial.1 certified.sound,
    binding h.toOutputSimulation fit.binding fit.nontrivial.2.1 certified.bound,
    h.knowledge fit certified.knowledge⟩

end Simulation
end FlatContract
