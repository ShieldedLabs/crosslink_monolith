module

public import FlatIssuedAuthority

/-!
# M3-08. Composing the revised goals

Comparing two experiments needs a new history condition. The public
outcome laws alone cannot justify an exemption in the simpler model.
Transfer stays within one adversary model. The authorisation theorem
below concerns two separate flat observations, never a recursive proof.
-/

@[expose] public section
namespace FlatIssued
open FlatSpec FlatContract
open scoped ENNReal

variable {m : Model} {S : System} {c : Config}
  {actual proved : Profile m S c} {out joint : ℝ≥0∞}

/-- The proved experiment may require more extraction. Every exception
    it grants must already be justified in the actual experiment. -/
def Preserves (h : Simulation actual.claim proved.claim out joint) : Prop :=
  ∀ a z, InScope actual.claim.experiment actual.claim.budget a z →
    ∀ q ∈ proved.claim.experiment.history (h.input a z), q ∈ actual.claim.experiment.history z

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

/-- The translated extractor must fit on every covered input. Charge
    joint-law error to extraction and to the distribution guarantee. -/
theorem transfer (h : Simulation actual.claim proved.claim out joint)
    (fit : Simulation.Allocation actual.claim proved.claim out joint)
    (hist : Preserves (actual := actual) (proved := proved) h)
    (origin : actual.setup.Faithful) (certified : Secure proved) : Secure actual := by
  refine ⟨origin,
    Simulation.sound h.toOutputSimulation fit.sound fit.nontrivial.1 certified.sound,
    Simulation.binding h.toOutputSimulation fit.binding fit.nontrivial.2.1 certified.bound,
    h.live, fit.nontrivial.2.2, ?_⟩
  rintro a ⟨z₀, valid⟩
  obtain ⟨e, works⟩ :=
    certified.knowledge.2.2 (h.program a) ⟨h.input a z₀, h.covers a z₀ valid⟩
  refine ⟨h.back a e, ?_⟩
  intro z scope
  obtain ⟨cost, close, bound⟩ := works (h.input a z) (h.covers a z scope)
  obtain ⟨budget, near⟩ := h.extractor a z scope e cost
  refine ⟨budget, ?_, ?_⟩
  · have projected : Close
        ((proved.claim.experiment.joint (h.program a) e (h.input a z)).map Joint.publicOutput)
        ((actual.claim.experiment.joint a (h.back a e) z).map Joint.publicOutput) joint := by
      intro event
      rw [PMF.toOuterMeasure_map_apply, PMF.toOuterMeasure_map_apply]
      exact (near (Joint.publicOutput ⁻¹' event)).symm
    intro event
    have both := triangle (triangle (h.publicLaw a z scope) close) projected event
    exact ⟨both.1.trans (add_le_add le_rfl fit.distribution),
      both.2.trans (add_le_add le_rfl fit.distribution)⟩
  · refine (near {x | ExtractionFailure actual.claim.experiment .issuedOnly z x}).1.trans ?_
    refine le_trans (add_le_add (le_trans ?_ bound) le_rfl) fit.extraction
    apply PMF.toOuterMeasure_mono
    rintro x ⟨bad, _⟩
    exact ⟨bad.1, fun old => bad.2.1 (hist a z scope _ old), bad.2.2⟩

/-- Per-observation errors include both original issuance and new proof
    risks. The joint law can correlate the public submissions arbitrarily.
    No assertion about why two votes were cast or what consensus should do. -/
theorem pair {p t : Profile m S c} {L : MessageLog p.claim.experiment}
    {M : MessageLog t.claim.experiment}
    {r : p.claim.experiment.Auxiliary → MessageRecord}
    {s : t.claim.experiment.Auxiliary → MessageRecord}
    {left right : Errors} {lean rust : Verifier}
    {observed : Config → Request → Resources} {scratch steps : Nat}
    (format : Format S) (correct : VerifierGoals S lean rust observed scratch steps)
    (hp : Authorisation p L r left) (ht : Authorisation t M s right)
    {a : p.claim.experiment.Program} {z : p.claim.experiment.Auxiliary}
    {b : t.claim.experiment.Program} {w : t.claim.experiment.Auxiliary}
    (live : InScope p.claim.experiment p.claim.budget a z)
    (ready : InScope t.claim.experiment t.claim.budget b w)
    (same : (r z).Comparable (s w))
    (cp : (r z).record.BoundedCompromise) (ct : (s w).record.BoundedCompromise)
    (rp : (r z).record.Reserved p.claim.budget.adversary.signingQueries)
    (rt : (s w).record.Reserved t.claim.budget.adversary.signingQueries)
    (law : PMF (MessageOutput × MessageOutput))
    (first : law.map Prod.fst = L.run a z) (second : law.map Prod.snd = M.run b w) :
    law.toOuterMeasure {xy | xy.1.AtCaller (r z) lean rust c ∧
      xy.2.AtCaller (s w) lean rust c ∧ ¬ MessageOutput.Common (r z) (s w) xy.1 xy.2} ≤
      left.earlier + left.fresh p + (right.earlier + right.fresh t) := by
  apply MessageOutput.pair_bound same lean rust c c law
  · rw [first]
    exact hp.unattested format correct a z live cp rp
  · rw [second]
    exact ht.unattested format correct b w ready ct rt

end FlatIssued
