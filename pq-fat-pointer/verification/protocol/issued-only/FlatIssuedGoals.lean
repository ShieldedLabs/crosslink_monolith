module

public import FlatPrior
public import FlatSimulation
public import FlatCopies

/-!
# M3-08. Current flat protocol obligations

Use these declarations for the new decision. The frozen M2 declarations
use the stronger strict rule. The prover, signing relation, certificate
encoding, verification predicate and zero generation error are unchanged.
-/

@[expose] public section
namespace FlatIssued
open FlatSpec FlatContract
open scoped ENNReal

variable {m : Model} {S : System} {c : Config} {E : Experiment m S c}

/-- Name the setup to be audited up front. A certificate cannot supply
    its own setup. Realisation, access and resource accounting are separate
    obligations in each model. -/
structure Profile (m : Model) (S : System) (c : Config) where
  claim : Claim m S c
  setup : Setup claim.experiment

/-- No exception to either the truth or the two-statement test. -/
structure Secure (p : Profile m S c) : Prop where
  provenance : p.setup.Faithful
  sound : ComputationalSoundness p.claim.experiment p.claim.budget p.claim.soundness
  bound : StatementBinding p.claim.experiment p.claim.budget p.claim.binding
  knowledge : KnowledgeSoundness p.claim.experiment p.claim.budget .issuedOnly
    p.claim.extraction p.claim.distribution

/-- Perfect completeness, one mathematical decision and two distinct
    experiments. Setup and history are absent from `Accepts` and `Complete`. -/
structure ProtocolGoals (S : System) (classic : ∀ cfg, Profile .classical S cfg)
    (quantum : ∀ cfg, Profile .quantum S cfg) : Prop where
  format : Format S
  complete : ∀ cfg, S.enabled cfg → Complete S cfg 0
  classical : ∀ cfg, S.enabled cfg → Secure (classic cfg)
  postQuantum : ∀ cfg, S.enabled cfg → Secure (quantum cfg)

/-- Specialisation to the single proposed profile. This is a target. -/
def CandidateGoals (classic : Profile .classical FlatProtocol.candidate FlatProtocol.cfg)
    (quantum : Profile .quantum FlatProtocol.candidate FlatProtocol.cfg) : Prop :=
  Format FlatProtocol.candidate ∧ Complete FlatProtocol.candidate FlatProtocol.cfg 0 ∧
    Secure classic ∧ Secure quantum

theorem candidate_iff (classic : ∀ cfg, Profile .classical FlatProtocol.candidate cfg)
    (quantum : ∀ cfg, Profile .quantum FlatProtocol.candidate cfg) :
    ProtocolGoals FlatProtocol.candidate classic quantum ↔
      CandidateGoals (classic FlatProtocol.cfg) (quantum FlatProtocol.cfg) := by
  constructor
  · intro h
    exact ⟨h.format, h.complete _ rfl, h.classical _ rfl, h.postQuantum _ rfl⟩
  · rintro ⟨fmt, complete, cl, qu⟩
    refine ⟨fmt, ?_, ?_, ?_⟩ <;> intro cfg on <;>
      change cfg = FlatProtocol.cfg at on <;> subst cfg
    · exact complete
    · exact cl
    · exact qu

theorem of_strict {p : Profile m S c} (history : p.setup.Faithful)
    (old : FlatContract.Secure p.claim) : Secure p :=
  ⟨history, old.sound, old.bound, old.knowledge.allows_issued⟩

/-- The exception changes exactly one conjunct of the joint failure test. -/
theorem failure_iff (z : E.Auxiliary) (x : Joint) :
    ExtractionFailure E .issuedOnly z x ↔
      ExtractionFailure E .strict z x ∧ x.publicOutput.request ∉ E.history z :=
  ⟨fun f => ⟨⟨f.1, id, f.2.2⟩, f.2.1⟩, fun ⟨f, miss⟩ => ⟨f.1, miss, f.2.2⟩⟩

/-- In particular, no opening is requested on an exact credited copy.
    For an accepted pair, the absence of a complete opening is excused
    only in this case. This is a pointwise rule, before error allowances. -/
theorem without_opening (z : E.Auxiliary) (x : Joint)
    (ok : Accepts S c x.publicOutput.request)
    (missing : ¬ Opens x.publicOutput.request.statement x.opening) :
    ¬ ExtractionFailure E .issuedOnly z x ↔ x.publicOutput.request ∈ E.history z := by
  rw [failure_iff, and_iff_right (show ExtractionFailure E .strict z x from ⟨ok, id, missing⟩)]
  exact not_not

theorem exact_bytes (z : E.Auxiliary) (q : Request) :
    Prior E .issuedOnly z q ↔
      ∃ r ∈ E.history z, r.statement = q.statement ∧ r.proof = q.proof := by
  constructor
  · exact fun h => ⟨q, h, rfl, rfl⟩
  · rintro ⟨r, mem, st, pr⟩
    have same : r = q := by cases r; cases q; simp_all
    exact same ▸ mem

theorem empty_history {B : Budget m} {ε δ : ℝ≥0∞}
    (none : ∀ z, E.history z = []) :
    KnowledgeSoundness E B .issuedOnly ε δ ↔ KnowledgeSoundness E B .strict ε δ := by
  constructor
  · intro h
    refine ⟨h.1, h.2.1, ?_⟩
    intro a possible
    obtain ⟨e, works⟩ := h.2.2 a possible
    refine ⟨e, ?_⟩
    intro z scope
    obtain ⟨cost, close, bound⟩ := works z scope
    refine ⟨cost, close, ?_⟩
    simpa only [failure_iff, none, List.not_mem_nil, not_false_eq_true, and_true] using bound
  · exact KnowledgeSoundness.allows_issued E B

/-- On any event consisting of uncredited accepted pairs, the same
    extractor has the original full-witness obligation. -/
theorem events {B : Budget m} {ε δ : ℝ≥0∞}
    (h : KnowledgeSoundness E B .issuedOnly ε δ)
    (a : E.Program) (active : ∃ z, InScope E B a z) :
    ∃ e, ∀ z, InScope E B a z →
      (E.jointCost a e z).fits B.extractor ∧
      Close (E.run a z) ((E.joint a e z).map Joint.publicOutput) δ ∧
      ∀ event : Set Submission,
        (∀ x ∈ event, Accepts S c x.request ∧ x.request ∉ E.history z) →
        (E.run a z).toOuterMeasure event ≤
          (E.joint a e z).toOuterMeasure {x | OpenedIn event x} + ε + δ := by
  obtain ⟨e, works⟩ := h.2.2 a active
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨cost, close, extract⟩ := works z scope
  refine ⟨cost, close, ?_⟩
  intro event accepted
  apply (close event).1.trans
  rw [PMF.toOuterMeasure_map_apply]
  apply add_le_add_left
  let opened := {x : Joint | OpenedIn event x}
  let failed := {x : Joint | ExtractionFailure E .issuedOnly z x}
  let μ := (E.joint a e z).toOuterMeasure
  apply le_trans (μ.mono (s₂ := opened ∪ failed) ?_)
  · exact (MeasureTheory.measure_union_le (μ := μ) opened failed).trans
      (add_le_add le_rfl extract)
  · intro x hit
    by_cases yes : Opens x.publicOutput.request.statement x.opening
    · exact Or.inl ⟨hit, yes⟩
    · obtain ⟨ok, absent⟩ := accepted _ hit
      exact Or.inr ⟨ok, absent, yes⟩

/-- A frequent uncredited output has to occur with an actual full opening
    in the joint support. A new proof of the same statement is included. -/
theorem frequent {B : Budget m} {ε δ : ℝ≥0∞}
    (h : KnowledgeSoundness E B .issuedOnly ε δ)
    (a : E.Program) (active : ∃ z, InScope E B a z) :
    ∃ e, ∀ z, InScope E B a z →
      (E.jointCost a e z).fits B.extractor ∧
      ∀ q, Accepts S c q → q ∉ E.history z →
        ε + δ < (E.run a z).toOuterMeasure {x | x.request = q} →
        ∃ x ∈ (E.joint a e z).support, x.publicOutput.request = q ∧ Opens q.statement x.opening := by
  obtain ⟨e, works⟩ := events h a active
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨cost, _, bound⟩ := works z scope
  refine ⟨cost, ?_⟩
  intro q ok miss often
  let event := {x : Submission | x.request = q}
  have le := bound event (fun x (hit : x.request = q) => hit.symm ▸ And.intro ok miss)
  by_contra absent
  have zero : (E.joint a e z).toOuterMeasure {x | OpenedIn event x} = 0 := by
    apply (PMF.toOuterMeasure_apply_eq_zero_iff ..).mpr
    apply Set.disjoint_left.mpr
    rintro x support ⟨hit, opened⟩
    change x.publicOutput.request = q at hit
    exact absent ⟨x, support, hit, hit ▸ opened⟩
  rw [zero, zero_add] at le
  exact (not_lt.mpr le) often

/-- With fixed hashes and universal copy coverage, even the revised goal
    implies truth for every accepted pair, including credited copies. -/
theorem v4_truth {p : Profile m FlatProtocol.candidate FlatProtocol.cfg}
    (h : Secure p) (covered : FlatRelay.CoversPairs p.claim.experiment p.claim.budget) :
    ∀ q, Accepts FlatProtocol.candidate FlatProtocol.cfg q →
      ∃ raw, Disclosed.check q.statement raw = true := by
  intro q ok
  exact (Disclosed.exists_iff _).mpr
    (FlatRelay.knowledge_true FlatProtocol.candidate_format covered h.knowledge q ok)

end FlatIssued
