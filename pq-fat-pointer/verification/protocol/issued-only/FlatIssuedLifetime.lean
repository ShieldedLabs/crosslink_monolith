module

public import FlatIssuedPolicy

/-!
# M3-08. Repeated observations

One fixed prelude, one caller and arbitrary dependence between positions.
An earlier pair is charged once only under a bound on *any* replay of it.
A per-submission probability cannot be substituted for that premise.
Preparation and all earlier signing uses must be covered by each marginal.
-/

@[expose] public section
namespace FlatIssued
open FlatSpec FlatContract
open scoped ENNReal

variable {m : Model} {S : System} {c : Config} {p : Profile m S c}
  {log : MessageLog p.claim.experiment} {r : p.claim.experiment.Auxiliary → MessageRecord}
  {b : Errors} {lean rust : Verifier} {observed : Config → Request → Resources}
  {scratch steps n : Nat}


/-- An exemption requires a match in the actual sampled prefix *and*
    in the independently fixed credited subset. -/
def Unexplained (p : Profile m S c)
    (t : (List FlatOrigin.Event × p.claim.experiment.Auxiliary) × Joint) : Prop :=
  let q := t.2.publicOutput.request
  Accepts S c q ∧ ¬ Opens q.statement t.2.opening ∧
    ¬ (q ∈ p.claim.experiment.history t.1.2 ∧
      ∃ b, FlatOrigin.Event.call .managed b (some q) ∈ t.1.1 ∧ b.valid = true ∧
        q.statement = b.statement ∧ some q ∈ (FlatOrigin.issue S c b).support)

/-- Compose the setup and the actual joint experiment, keeping one
    extractor fixed before the seed and all samples. The probability is
    unconditional, including honest generation failures. -/
theorem composed (h : Secure p)
    (a : p.claim.experiment.Program)
    (active : ∃ z, InScope p.claim.experiment p.claim.budget a z) :
    ∃ e, (∀ z, InScope p.claim.experiment p.claim.budget a z →
      (p.claim.experiment.jointCost a e z).fits p.claim.budget.extractor ∧
      Close (p.claim.experiment.run a z)
        ((p.claim.experiment.joint a e z).map Joint.publicOutput) p.claim.distribution) ∧
    ∀ i, (∀ t ∈ (p.setup.draw i).support, InScope p.claim.experiment p.claim.budget a t.2) →
      (p.setup.thenRun i (p.claim.experiment.joint a e)).toOuterMeasure
        {t | Unexplained p t} ≤ p.claim.extraction := by
  obtain ⟨e, works⟩ := h.knowledge.2.2 a active
  refine ⟨e, fun z scope => ⟨(works z scope).1, (works z scope).2.1⟩, ?_⟩
  intro i scope
  rw [Setup.thenRun, PMF.toOuterMeasure_bind_apply]
  have avg : (∑' t, p.setup.draw i t * p.claim.extraction) = p.claim.extraction := by
    rw [ENNReal.tsum_mul_right, PMF.tsum_coe, one_mul]
  apply le_trans _ avg.le
  apply ENNReal.tsum_le_tsum
  rintro ⟨es, z⟩
  by_cases seen : (es, z) ∈ (p.setup.draw i).support
  · apply mul_le_mul_right
    rw [PMF.toOuterMeasure_map_apply]
    apply le_trans _ (works z (scope _ seen)).2.2
    apply PMF.toOuterMeasure_mono
    rintro x ⟨⟨ok, missing, none⟩, _⟩
    refine ⟨ok, ?_, missing⟩
    intro old
    obtain ⟨_, b, s, w, called, st, raw, valid, same, made⟩ :=
      p.setup.origin h.provenance i seen old
    have answer := (FlatOrigin.issued_iff S c b x.publicOutput.request).mpr
      ⟨s, w, st, raw, valid, same, made⟩
    exact none ⟨old, b, called, (FlatOrigin.produced answer).1, same, answer⟩
  · rw [(PMF.apply_eq_zero_iff ..).mpr seen, zero_mul, zero_mul]

/-- The actual marginal at each position must include the full prefix
    and costs. The set of earlier pairs must cover every credited entry.
    The caller may select a position using the entire public sequence. -/
theorem lifetime (h : Authorisation p log r b) (format : Format S)
    (correct : VerifierGoals S lean rust observed scratch steps)
    (z : p.claim.experiment.Auxiliary) (a : Fin n → p.claim.experiment.Program)
    (scope : ∀ i, InScope p.claim.experiment p.claim.budget (a i) z)
    (cap : (r z).record.BoundedCompromise)
    (reserve : (r z).record.Reserved p.claim.budget.adversary.signingQueries)
    (law : PMF (Fin n → MessageOutput))
    (marginal : ∀ i, law.map (fun xs => xs i) = log.run (a i) z)
    (pairs : Finset Request) (covered : ∀ q ∈ p.claim.experiment.history z, q ∈ pairs)
    (risk : Request → ℝ≥0∞)
    (earlier : ∀ q ∈ pairs, law.toOuterMeasure
      {xs | (∃ i, (xs i).submission.request = q) ∧
        (p.setup.EarlierRoster z (r z) q ∨ p.setup.EarlierSignature z (r z) q)} ≤ risk q) :
    law.toOuterMeasure {xs | ∃ i, (xs i).Unattested (r z) lean rust c} ≤
      (∑ q ∈ pairs, risk q) + ∑ _ : Fin n, b.fresh p := by
  let old := fun q => {xs : Fin n → MessageOutput | (∃ i, (xs i).submission.request = q) ∧
    (p.setup.EarlierRoster z (r z) q ∨ p.setup.EarlierSignature z (r z) q)}
  let new := fun i : Fin n => {xs : Fin n → MessageOutput |
    (xs i).Unattested (r z) lean rust c ∧ (xs i).Safe (r z) ∧
    (xs i).submission.request ∉ p.claim.experiment.history z}
  have before : law.toOuterMeasure (⋃ q ∈ pairs, old q) ≤ ∑ q ∈ pairs, risk q :=
    (MeasureTheory.measure_biUnion_finset_le pairs old).trans (Finset.sum_le_sum earlier)
  have after : law.toOuterMeasure (⋃ i, new i) ≤ ∑ _ : Fin n, b.fresh p := by
    apply (MeasureTheory.measure_iUnion_fintype_le _ _).trans
    apply Finset.sum_le_sum
    intro i _
    have bound := h.fresh format correct (a i) z (scope i) cap
    rw [← marginal i, PMF.toOuterMeasure_map_apply] at bound
    exact bound
  apply le_trans _ ((MeasureTheory.measure_union_le (μ := law.toOuterMeasure)
    (⋃ q ∈ pairs, old q) (⋃ i, new i)).trans (add_le_add before after))
  apply PMF.toOuterMeasure_mono
  rintro xs ⟨⟨i, bad⟩, ran⟩
  have seen : xs i ∈ (log.run (a i) z).support := by
    rw [← marginal]
    exact (PMF.mem_support_map_iff ..).mpr ⟨xs, ran, rfl⟩
  have safe : (xs i).Safe (r z) := by
    apply (r z).record.within_of_reserved reserve
    simpa only [MessageOutput.erase, List.length_map] using
      (log.publicCost (a i) z _ seen).trans (scope i).2.2.2.2.1
  by_cases prior : Prior p.claim.experiment .issuedOnly z (xs i).submission.request
  · have ok := p.setup.account h.provenance format correct prior cap bad.1 safe
    exact Or.inl (Set.mem_iUnion.mpr ⟨_, Set.mem_iUnion.mpr
      ⟨covered _ prior, ⟨i, rfl⟩, ok.2.2.resolve_left bad.2⟩⟩)
  · exact Or.inr (Set.mem_iUnion.mpr ⟨i, bad, safe, prior⟩)

end FlatIssued
