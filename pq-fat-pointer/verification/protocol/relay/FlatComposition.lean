module

public import FlatAdvice

/-!
# M3-08. Sufficiency and necessity with unrestricted public prior pairs

A uniform reader on *every* size-admissible pair, if one exists, suffices
for any public submission law by running the reader after submission.
Neither a reader for honestly issued proofs alone nor a separately chosen
witness for each statement gives this premise. The quantum use of this rule
concerns only the measured classical output, with fresh local randomness.
-/

@[expose] public section
namespace FlatRelay
open FlatSpec FlatContract
open scoped ENNReal

variable {m : Model} {S : System} {c : Config} {R : Readers m}
  {B : Budget m} {E : Experiment m S c} {ε δ : ℝ≥0∞}

/-- Do not require a reader on inputs outside the acceptance size bounds. -/
noncomputable def guarded (R : Readers m) (e : R.Code) (r : Request) : PMF Reply :=
  if r.statement.length = 238 ∧ r.proof.length ≤ 1048576 then R.run e r
  else PMF.pure none

noncomputable def after (R : Readers m) (e : R.Code) (p : PMF Submission) : PMF Joint :=
  p.bind fun x => (guarded R e x.request).map (deliver x)

theorem after_public (e : R.Code) (p : PMF Submission) :
    (after R e p).map Joint.publicOutput = p := by
  simp only [after, PMF.map_bind, marginal, PMF.bind_pure]

/-- An average over submissions, with no conditioning on acceptance.
    The same pointwise reader error bound suffices for any public law. -/
theorem after_bound (fmt : Format S) (E : Experiment m S c) (z : E.Auxiliary)
    (e : R.Code) (p : PMF Submission)
    (opens : ∀ r, Accepts S c r →
      (R.run e r).toOuterMeasure {x | ¬ ValidReply r.statement x} ≤ ε) :
    (after R e p).toOuterMeasure {x | ExtractionFailure E .strict z x} ≤ ε := by
  rw [after, PMF.toOuterMeasure_bind_apply]
  have avg : (∑' x, p x * ε) = ε := by
    rw [ENNReal.tsum_mul_right, PMF.tsum_coe, one_mul]
  apply le_trans _ avg.le
  apply ENNReal.tsum_le_tsum
  intro x
  apply mul_le_mul_right
  rw [PMF.toOuterMeasure_map_apply]
  by_cases ok : Accepts S c x.request
  · have size := prior_size fmt ok
    unfold FitsPrior at size
    rw [guarded, ite_eq_left size]
    apply le_trans _ (opens x.request ok)
    apply (R.run e x.request).toOuterMeasure.mono
    intro y bad
    exact fun valid => bad.2.2 ((read_iff ..).mpr valid)
  · have empty : deliver x ⁻¹' {y | ExtractionFailure E .strict z y} = ∅ := by
      apply Set.eq_empty_of_forall_notMem
      intro y bad
      exact ok bad.1
    rw [empty, MeasureTheory.measure_empty]
    exact zero_le

/-- A closure and cost premise, separate from the cryptographic premise.
    The whole joint execution must fit. The reader budget for a copy alone
    cannot pay for an arbitrary original program. -/
def CanPostprocess (E : Experiment m S c) (B : Budget m) (R : Readers m) : Prop :=
  ∀ e : R.Code, (∀ r, FitsPrior r → (plus (bill r) (R.cost e r)).fits B.extractor) →
    ∀ a, (∃ z, InScope E B a z) → ∃ t, ∀ z, InScope E B a z →
      (E.jointCost a t z).fits B.extractor ∧ E.joint a t z = after R e (E.run a z)

theorem from_reader (fmt : Format S) (live : Live E B)
    (copies : (copyCost 1048814).fits B.adversary)
    (post : CanPostprocess E B R) (lt : ε < 1)
    (reader : PublicOpening (arbitraryPrior S c) R B ε) :
    KnowledgeSoundness E B .strict ε 0 := by
  obtain ⟨e, works⟩ := reader
  have all := fun (r : Request) (ok : FitsPrior r) =>
    works r ok (fits_trans (fits_max ok) copies)
  refine ⟨live, by simpa, ?_⟩
  intro a active
  obtain ⟨t, joint⟩ := post e (fun r ok => (all r ok).1) a active
  refine ⟨t, ?_⟩
  intro z scope
  obtain ⟨cost, law⟩ := joint z scope
  rw [law, after_public]
  exact ⟨cost, close_same _ _, after_bound fmt E z e (E.run a z)
    fun r ok => (all r (prior_size fmt ok)).2 ok⟩

/-- In a model meeting both closure conditions with the same budget,
    pointwise public advice turns strict extraction into a uniform public
    opening task. A loss δ can move into the failure budget. -/
theorem reader_equivalence (fmt : Format S) (live : Live E B)
    (copies : (copyCost 1048814).fits B.adversary)
    (slice : PublicSlice (arbitraryPrior S c) R E B)
    (post : CanPostprocess E B R) (lt : ε < 1) :
    KnowledgeSoundness E B .strict ε 0 ↔ PublicOpening (arbitraryPrior S c) R B ε := by
  refine ⟨fun strict => ?_, from_reader fmt live copies post lt⟩
  let r : Request := ⟨List.replicate 238 0, []⟩
  have ok : FitsPrior r := ⟨List.length_replicate .., Nat.zero_le _⟩
  simpa using slice.necessary ⟨r, ok, fits_trans (fits_max ok) copies⟩ strict

end FlatRelay
