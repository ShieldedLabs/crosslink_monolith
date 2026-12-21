module

public import FlatRouting

/-!
# M3-08. The original strict experiment with a causal recorder

A client can adaptively mix service calls with outside proving, imports
and arbitrary submissions. Its ordinary run never consults the recorder.
One fallback is chosen before the auxiliary input. Any remaining
cryptographic and implementation arguments are explicit premises.
-/

@[expose] public section
namespace FlatOrigin
open FlatSpec FlatContract FlatRelay
open scoped ENNReal

variable {m : Model} {S : System} {c : Config} {C : Client m} {R : Fallback m}

/-- Pick one position from the public run. Lifetime bounds below cover all
    positions. Prior issuance can be true at time zero without granting any
    access to a signed batch. Arbitrary additional advice can live in Aux. -/
structure Plan (S : System) (c : Config) (C : Client m) where
  rounds : C.Code → Nat
  pick : (a : C.Code) → List Public → Fin (rounds a)
  prior : C.Aux → List Request
  issued : ∀ z r, r ∈ prior z → Issuable S c r

/-- The archive reserve is checked against every supported run. The other
    charges are model parameters. They must pay for the ordinary execution,
    validation, metadata, workspace, comparisons, output and any fallback
    work, including all queries, preprocessing and physical state. -/
structure Meter (P : Plan S c C) (R : Fallback m) where
  original : C.Code → C.Aux → Cost
  extra : C.Code → R.Code → C.Aux → Cost
  reserve : C.Code → C.Aux → Nat
  holds : ∀ a z log, log ∈ (history S c C a z (P.rounds a)).support →
    retained (log.map observe) ≤ reserve a z

def storage (n : Nat) : Cost := ⟨n, 8*n, 0, 0, 0, 0, 0, 0, 0⟩

variable (P : Plan S c C)

/-- A conservative reserve for workloads without a tighter proof. -/
def worstCase (R : Fallback m) (publicCost : C.Code → C.Aux → Cost)
    (extra : C.Code → R.Code → C.Aux → Cost) : Meter P R where
  original := publicCost
  extra := extra
  reserve a _ := P.rounds a * 6886852
  holds a z log seen := by
    simpa only [(history_real S c C a z _ seen).1] using archive_cap log

variable (M : Meter P R)

def jointBill (a : C.Code) (e : R.Code) (z : C.Aux) : Cost :=
  plus (M.original a z) (plus (M.extra a e z) (storage (M.reserve a z)))

theorem storage_paid {a : C.Code} {e : R.Code} {z : C.Aux} {cap : Cost}
    (paid : (jointBill P M a e z).fits cap) {log : List Event}
    (used : log ∈ (history S c C a z (P.rounds a)).support) :
    retained (log.map observe) ≤ cap.steps ∧ 8 * retained (log.map observe) ≤ cap.storageBits := by
  have r := M.holds _ _ _ used
  have h := fits_right (fits_right paid)
  simp only [Cost.fits, storage] at h
  omega

/-- The initial seed law is fixed by the code. It receives no tape input.
    The same draw is used for all positions in the lifetime analysis. -/
noncomputable def plays (R : Fallback m) (a : C.Code) (e : R.Code) (z : C.Aux) :
    PMF (Play R) :=
  (history S c C a z (P.rounds a)).bind fun xs => (R.draw e).map (Prod.mk xs)

def selected (a : C.Code) (xs : List Public) : Submission :=
  selectAt xs (P.pick a xs).val

def selectedJoint (R : Fallback m) (a : C.Code) (e : R.Code) (p : Play R) : Joint :=
  report R e p (P.pick a (p.1.map publicEvent)).val

noncomputable def game : Experiment m S c where
  Program := C.Code
  Auxiliary := C.Aux
  Extractor := R.Code
  history := P.prior
  issued := P.issued
  run a z := (plain S c C a z (P.rounds a)).map (selected P a)
  runCost := M.original
  joint a e z := (plays P R a e z).map (selectedJoint P R a e)
  jointCost := jointBill P M

theorem no_change (a : C.Code) (e : R.Code) (z : C.Aux) :
    ((game P M).joint a e z).map Joint.publicOutput = (game P M).run a z := by
  change ((plays P R a e z).map _).map Joint.publicOutput =
    (plain S c C a z (P.rounds a)).map _
  rw [← erase_history, PMF.map_comp, PMF.map_comp]
  have constant (xs : List Event) :
      ((R.draw e).map (Prod.mk xs)).map (Joint.publicOutput ∘ selectedJoint P R a e) =
        PMF.pure (selected P a (xs.map publicEvent)) := by
    rw [PMF.map_comp]
    have eq : (Joint.publicOutput ∘ selectedJoint P R a e) ∘ Prod.mk xs =
        Function.const R.Seed (selected P a (xs.map publicEvent)) := by
      funext seed
      exact public_report R e (xs, seed) _
    rw [eq, PMF.map_const]
  simp only [plays, PMF.map_bind, constant]
  rfl

/-- Only a missed opening for an accepted submission with no preceding
    record of the statement can fail this experiment. -/
def Missed (R : Fallback m) (a : C.Code) (e : R.Code) : Set (Play R) :=
  {p | Unresolved R S c e p (P.pick a (p.1.map publicEvent)).val}

theorem exact_error (a : C.Code) (e : R.Code) (z : C.Aux) :
    ((game P M).joint a e z).toOuterMeasure
      {x | ExtractionFailure (game P M) .strict z x} =
    (plays P R a e z).toOuterMeasure (Missed P R a e) := by
  change ((plays P R a e z).map (selectedJoint P R a e)).toOuterMeasure _ = _
  rw [PMF.toOuterMeasure_map_apply]
  congr 1
  ext p
  exact failure_iff R (game P M) z e p _

variable {B : Budget m} {ε δ : ℝ≥0∞}

/-- All remaining algorithmic work is on missed inputs. The *same*
    program must satisfy both the resource and failure bounds on every
    allowed auxiliary input. Public loss adds nothing for this recorder. -/
theorem strict_iff (live : Live (game P M) B) (small : ε + δ < 1) :
    KnowledgeSoundness (game P M) B .strict ε δ ↔
      ∀ a, (∃ z, InScope (game P M) B a z) → ∃ e, ∀ z, InScope (game P M) B a z →
        (jointBill P M a e z).fits B.extractor ∧
        (plays P R a e z).toOuterMeasure (Missed P R a e) ≤ ε := by
  constructor
  · intro strong a active
    obtain ⟨e, works⟩ := strong.2.2 a active
    refine ⟨e, ?_⟩
    intro z scope
    obtain ⟨pay, _, err⟩ := works z scope
    exact ⟨pay, (exact_error P M a e z) ▸ err⟩
  · intro works
    refine ⟨live, small, ?_⟩
    intro a active
    obtain ⟨e, correct⟩ := works a active
    refine ⟨e, ?_⟩
    intro z scope
    obtain ⟨pay, err⟩ := correct z scope
    refine ⟨pay, ?_, ?_⟩
    · rw [no_change P M a e z]
      exact close_same _ _
    · rw [exact_error P M a e z]
      exact err

def Lifetime (R : Fallback m) (a : C.Code) (e : R.Code) : Set (Play R) :=
  {p | ∃ i : Fin (P.rounds a), Unresolved R S c e p i.val}

theorem lifetime_bound (R : Fallback m) (a : C.Code) (e : R.Code) (z : C.Aux)
    {risk : Fin (P.rounds a) → ℝ≥0∞}
    (each : ∀ i, (plays P R a e z).toOuterMeasure
      {p | Unresolved R S c e p i.val} ≤ risk i) :
    (plays P R a e z).toOuterMeasure (Lifetime P R a e) ≤ ∑ i, risk i := by
  have eq : Lifetime P R a e = ⋃ i : Fin (P.rounds a), {p | Unresolved R S c e p i.val} := by
    ext p
    simp only [Lifetime, Set.mem_ofPred_eq, Set.mem_iUnion]
  rw [eq]
  exact (MeasureTheory.measure_iUnion_fintype_le _ _).trans (Finset.sum_le_sum fun i _ => each i)

/-- The positions may be correlated, and the selected position may
    depend on the whole public transcript. A single bound on any failure
    controls every such choice. -/
theorem of_lifetime (live : Live (game P M) B) (small : ε + δ < 1)
    (works : ∀ a, (∃ z, InScope (game P M) B a z) → ∃ e, ∀ z, InScope (game P M) B a z →
      (jointBill P M a e z).fits B.extractor ∧
      (plays P R a e z).toOuterMeasure (Lifetime P R a e) ≤ ε) :
    KnowledgeSoundness (game P M) B .strict ε δ := by
  apply (strict_iff P M live small).mpr
  intro a active
  obtain ⟨e, correct⟩ := works a active
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨pay, err⟩ := correct z scope
  exact ⟨pay, le_trans ((plays P R a e z).toOuterMeasure.mono
    fun p bad => (show p ∈ Lifetime P R a e from ⟨_, bad⟩)) err⟩

end FlatOrigin
