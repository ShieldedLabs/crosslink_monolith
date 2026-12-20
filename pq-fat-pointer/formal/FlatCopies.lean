module

public import FlatGames

/-!
# What strict knowledge requires on forwarded certificates

This is an implication of the proposed experiment, in either model.
It does not assume every copy program is in scope. Which advice,
copies, proof queries and extraction capabilities are available is a
separate obligation of a concrete model. No method of extraction or
bound is supplied here.
-/

@[expose] public section
namespace FlatContract
open FlatSpec
open scoped ENNReal

variable {m : Model} {S : System} {c : Config} {E : Experiment m S c}
  {B : Budget m} {error loss : ℝ≥0∞}

/-- The joint execution reproduces an output of interest and supplies
    an opening for exactly that output's statement. -/
def OpenedIn (event : Set Submission) (x : Joint) : Prop :=
  x.publicOutput ∈ event ∧ Opens x.publicOutput.request.statement x.opening

/-- One extractor must work for all choices of event and auxiliary
    input. A set of requests can range over many different signatures
    and rosters. It is not necessary to fix one copied certificate. -/
theorem KnowledgeSoundness.events (h : KnowledgeSoundness E B .strict error loss)
    (a : E.Program) (active : ∃ z, InScope E B a z) :
    ∃ e, ∀ z, InScope E B a z →
      (E.jointCost a e z).fits B.extractor ∧
      Close (E.run a z) ((E.joint a e z).map Joint.publicOutput) loss ∧
      ∀ event : Set Submission, (∀ x ∈ event, Accepts S c x.request) →
        (E.run a z).toOuterMeasure event ≤
          (E.joint a e z).toOuterMeasure {x | OpenedIn event x} + error + loss := by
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
  let failed := {x : Joint | ExtractionFailure E .strict z x}
  let μ := (E.joint a e z).toOuterMeasure
  apply le_trans (μ.mono (s₂ := opened ∪ failed) ?_)
  · exact (MeasureTheory.measure_union_le (μ := μ) opened failed).trans
      (add_le_add le_rfl extract)
  · intro x hit
    by_cases ok : Opens x.publicOutput.request.statement x.opening
    · exact Or.inl ⟨hit, ok⟩
    · exact Or.inr ⟨accepted _ hit, id, ok⟩

/-- If an accepted pair occurs with probability greater than the two
    losses combined, the same extractor must sometimes reproduce that
    exact pair *and* return a valid opening, even for an issued copy. -/
theorem KnowledgeSoundness.frequent (h : KnowledgeSoundness E B .strict error loss)
    (a : E.Program) (active : ∃ z, InScope E B a z) :
    ∃ e, ∀ z, InScope E B a z →
      (E.jointCost a e z).fits B.extractor ∧
      ∀ r, Accepts S c r →
        error + loss < (E.run a z).toOuterMeasure {x | x.request = r} →
        ∃ x ∈ (E.joint a e z).support, x.publicOutput.request = r ∧ Opens r.statement x.opening := by
  obtain ⟨e, works⟩ := h.events a active
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨cost, _, bound⟩ := works z scope
  refine ⟨cost, ?_⟩
  intro r ok often
  let event := {x : Submission | x.request = r}
  have le := bound event (fun x (hit : x.request = r) => hit.symm ▸ ok)
  by_contra absent
  have zero : (E.joint a e z).toOuterMeasure {x | OpenedIn event x} = 0 := by
    apply (PMF.toOuterMeasure_apply_eq_zero_iff ..).mpr
    apply Set.disjoint_left.mpr
    rintro x support ⟨hit, opened⟩
    change x.publicOutput.request = r at hit
    exact absent ⟨x, support, hit, hit ▸ opened⟩
  rw [zero, zero_add] at le
  exact (not_lt.mpr le) often

/-- In particular an in-scope program that just returns an issued
    request does not get a replay exemption. A copied pair includes
    both the statement bytes and the proof bytes. -/
theorem KnowledgeSoundness.copied (h : KnowledgeSoundness E B .strict error loss)
    (a : E.Program) (active : ∃ z, InScope E B a z) :
    ∃ e, ∀ z, InScope E B a z →
      (E.jointCost a e z).fits B.extractor ∧
      ∀ r ∈ E.history z, (∀ x ∈ (E.run a z).support, x.request = r) →
        ∃ x ∈ (E.joint a e z).support, x.publicOutput.request = r ∧ Opens r.statement x.opening := by
  obtain ⟨e, works⟩ := h.frequent a active
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨cost, returned⟩ := works z scope
  refine ⟨cost, ?_⟩
  intro r issued copies
  obtain ⟨_, _, _, _, _, ok⟩ := E.issued z r issued
  apply returned r ok
  have mass : (E.run a z).toOuterMeasure {x | x.request = r} = 1 :=
    (PMF.toOuterMeasure_apply_eq_one_iff ..).mpr copies
  rw [mass]
  exact h.2.1

end FlatContract
