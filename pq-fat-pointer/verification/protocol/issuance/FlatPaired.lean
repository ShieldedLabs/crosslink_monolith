module

public import FlatOnline

/-!
# M3-08. Same prover, same submission, different permission

One client makes one call and forwards its answer. Compare the same
algorithm inside and outside the managed boundary. The result about
failure on the outside is deliberately limited to the receipt-only
recorder. It is not a claim about all possible knowledge extractors.
-/

@[expose] public section
namespace FlatOrigin.Paired
open FlatSpec FlatContract FlatRelay FlatProtocol
open scoped ENNReal

def forward : Option Request → Submission
  | some r => ⟨r, []⟩
  | none => blank

def tape (mode : Route) (b : Input) (y : Option Request) : List FlatOrigin.Event :=
  [.call mode b y, .send (forward y)]

noncomputable abbrev client (m : Model) (mode : Route) : Client m where
  Code := Unit
  Aux := Input
  State := Sum Input (Option Request)
  start _ b := .inl b
  act _ x := PMF.pure (match x with
    | .inl b => .request mode b Sum.inr
    | .inr y => .publish (forward y) (.inr none))

variable (S : System) (c : Config) (m : Model) (mode : Route)

noncomputable def plan : Plan S c (client m mode) where
  rounds _ := 2
  pick _ _ := 1
  prior _ := []
  issued := by simp

theorem runs (b : Input) :
    history S c (client m mode) () b 2 = (issue S c b).map (tape mode b) := by
  simp only [history, client, paths, PMF.pure_bind, step, PMF.pure_map,
    PMF.bind_map, Function.comp_def]
  rfl

/-- Equality of the *whole measured history*, before selecting a result. -/
theorem same_history (other : Route) (b : Input) :
    plain S c (client m mode) () b 2 = plain S c (client m other) () b 2 := by
  rw [← erase_history, ← erase_history S c (client m other), runs, runs,
    PMF.map_comp, PMF.map_comp]
  rfl

def byteCount (b : Input) := ((capture mode b).map Input.bytes).getD 0

theorem bill_exact (b : Input) (y : Option Request) :
    retained ((tape mode b y).map observe) = byteCount mode b := by
  simp only [retained, entries, tape, List.map_cons, List.map_nil, List.filterMap_cons,
    List.filterMap_nil, observe, byteCount]
  cases capture mode b <;> rfl

structure Charges where
  original : Input → Cost
  other : Route → Input → Cost

variable (fees : Charges)

/-- The exact payload reserve is independent of the generator's result.
    Other charges still need an implementation-specific justification. -/
noncomputable def meter : Meter (plan S c m mode) (noOtherAccess m) where
  original _ b := fees.original b
  extra _ _ b := fees.other mode b
  reserve _ b := byteCount mode b
  holds a b log seen := by
    cases (show Unit from a)
    change log ∈ (history S c (client m mode) () b 2).support at seen
    rw [runs] at seen
    obtain ⟨y, _, rfl⟩ := (PMF.mem_support_map_iff ..).mp seen
    exact (bill_exact mode b y).le

noncomputable abbrev test := game (plan S c m mode) (meter S c m mode fees)

theorem public_law (b : Input) :
    (test S c m mode fees).run () b = (issue S c b).map forward := by
  change (plain S c (client m mode) () b 2).map _ = _
  rw [← erase_history, runs, PMF.map_comp, PMF.map_comp]
  rfl

theorem routed (b : Input) :
    plays (plan S c m mode) (noOtherAccess m) () () b =
      (issue S c b).map fun y => (tape mode b y, ()) := by
  change ((history S c (client m mode) () b 2).bind fun xs =>
    (PMF.pure ()).map (Prod.mk xs)) = _
  rw [runs, PMF.bind_map]
  simp only [Function.comp_def, PMF.pure_map]
  rfl

def Failure (b : Input) : Set Joint :=
  {x | ExtractionFailure (test S c m mode fees) .strict b x}

theorem failure_law (b : Input) :
    ((test S c m mode fees).joint () () b).toOuterMeasure (Failure S c m mode fees b) =
      (issue S c b).toOuterMeasure {y | Accepts S c (forward y).request ∧
        ¬ Covered [.call mode b y] (forward y).request.statement} := by
  unfold Failure test
  rw [exact_error (plan S c m mode) (meter S c m mode fees) () () b,
    routed, PMF.toOuterMeasure_map_apply]
  congr 1
  ext y
  change (Accepts S c (forward y).request ∧
    ¬ Covered [.call mode b y] (forward y).request.statement ∧
    ¬ ValidReply (forward y).request.statement none) ↔ _
  simp [ValidReply]

theorem managed_zero (b : Input) :
    ((test S c m .managed fees).joint () () b).toOuterMeasure
      (Failure S c m .managed fees b) = 0 := by
  rw [failure_law]
  apply (PMF.toOuterMeasure_apply_eq_zero_iff ..).mpr
  apply Set.disjoint_left.mpr
  rintro (_ | r) seen ⟨ok, missing⟩
  · exact blank_rejected S c ok
  obtain ⟨valid, st, _⟩ := produced seen
  exact missing ⟨b, some r, List.mem_singleton_self _, valid, st.symm⟩

theorem outside_error (b : Input) :
    ((test S c m .outside fees).joint () () b).toOuterMeasure
      (Failure S c m .outside fees b) =
    (issue S c b).toOuterMeasure {y | Accepts S c (forward y).request} := by
  rw [failure_law]
  simp [Covered]

/-- Conditional only on liveness and costs, receipt-only extraction on
    the managed forwarding program satisfies the original strict goal.
    Failures to produce an accepted proof still count for completeness. -/
theorem managed_strict {B : Budget m}
    (live : Live (test S c m .managed fees) B)
    (paid : ∀ b : Input, (fees.original b).fits B.adversary →
      (plus (fees.original b) (plus (fees.other .managed b)
        (storage (byteCount .managed b)))).fits B.extractor) :
    KnowledgeSoundness (test S c m .managed fees) B .strict 0 0 := by
  refine ⟨live, by simp, ?_⟩
  intro a _
  refine ⟨(), ?_⟩
  intro b scope
  refine ⟨paid b scope, ?_, (managed_zero S c m fees b).le⟩
  have eq := no_change (plan S c m .managed) (meter S c m .managed fees) () () b
  exact eq.symm ▸ close_same _ _

/-- A non-vacuity test at any issuable v4 pair. The outside failure is
    exactly one for this particular no-fallback recorder, with the same
    public statement and certificate on both sides. No assumption of
    perfect completeness or unique witnesses is used. -/
theorem contrast {r : Request} (issued : Issuable candidate cfg r) :
    ∃ b : Input, b.valid = true ∧ b.statement = r.statement ∧
      (∀ route, (test candidate cfg m route fees).run () b = PMF.pure ⟨r, []⟩) ∧
      ((test candidate cfg m .managed fees).joint () () b).toOuterMeasure
        (Failure candidate cfg m .managed fees b) = 0 ∧
      ((test candidate cfg m .outside fees).joint () () b).toOuterMeasure
        (Failure candidate cfg m .outside fees b) = 1 := by
  obtain ⟨ok, b, sent⟩ := (service_iff ..).mp issued
  obtain ⟨valid, eq, _⟩ := produced sent
  refine ⟨b, valid, eq.symm, ?_, managed_zero .., ?_⟩
  · intro route
    rw [public_law, candidate_run sent, PMF.pure_map]
    rfl
  · rw [outside_error, candidate_run sent]
    apply (PMF.toOuterMeasure_apply_eq_one_iff ..).mpr
    intro y mem
    have h : y = some r := (PMF.mem_support_pure_iff ..).mp mem
    subst y
    exact ok

/-- A single affordable issuable instance suffices for this diagnostic.
    The premise below covers *all* valid service inputs only to ensure
    the witness of `contrast` falls within the adversary budget. -/
theorem strict_separation {B : Budget m} {r : Request} (issued : Issuable candidate cfg r)
    (clients : ∀ b : Input, b.valid = true → (fees.original b).fits B.adversary)
    (paid : ∀ b : Input, (fees.original b).fits B.adversary →
      (plus (fees.original b) (plus (fees.other .managed b)
        (storage (byteCount .managed b)))).fits B.extractor) :
    KnowledgeSoundness (test candidate cfg m .managed fees) B .strict 0 0 ∧
      ∀ ε δ, ¬ KnowledgeSoundness (test candidate cfg m .outside fees) B .strict ε δ := by
  obtain ⟨b, valid, _, _, _, fails⟩ := contrast m fees issued
  have scope := clients b valid
  refine ⟨managed_strict candidate cfg m fees ⟨(), b, scope⟩ paid, ?_⟩
  intro ε δ claim
  obtain ⟨e, works⟩ := claim.2.2 () ⟨b, scope⟩
  have bad := (works b scope).2.2
  have eq : e = () := Subsingleton.elim (α := Unit) _ _
  rw [eq] at bad
  have impossible : 1 ≤ ε := fails ▸ bad
  exact (not_lt_of_ge (impossible.trans le_self_add)) claim.2.1

end FlatOrigin.Paired
