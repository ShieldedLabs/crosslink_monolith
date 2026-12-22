module

public import FlatPaired

/-!
# M3-08. One forwarding client with both new and pre-existing inputs

The same public client either asks the managed service to generate a
proof or receives a public pair from before the experiment. It forwards
the result. The source can even insist on genuine issuance. A history
entry in the M2 experiment conveys no permission to inspect that earlier
call. This file uses the unchanged strict rule throughout.
-/

@[expose] public section
namespace FlatOrigin.Mixed
open FlatSpec FlatContract FlatRelay FlatOrigin.Paired
open scoped ENNReal

variable {S : System} {c : Config} (D : Source S c) {m : Model}

abbrev Start := Sum Input {r // D.allowed r}

noncomputable abbrev client (m : Model) : Client m where
  Code := Unit
  Aux := Start D
  State := Sum (Start D) (Option Request)
  start _ z := .inl z
  act _ x := PMF.pure (match x with
    | .inl (.inl b) => .request .managed b Sum.inr
    | .inl (.inr z) => .receive z.val (.inr (some z.val))
    | .inr y => .publish (forward y) (.inr none))

def initial : Start D → List Request
  | .inl _ => []
  | .inr z => D.history z

noncomputable def plan (m : Model) : Plan S c (client D m) where
  rounds _ := 2
  pick _ _ := 1
  prior := initial D
  issued := by
    rintro (b | z) r h
    · cases h
    · exact D.issued z r h

def priorTape (r : Request) : List Event := [.imported r, .send ⟨r, []⟩]

theorem service_run (m : Model) (b : Input) :
    history S c (client D m) () (.inl b) 2 =
      (issue S c b).map (tape .managed b) := by
  simp only [history, client, paths, PMF.pure_bind, step, PMF.pure_map,
    PMF.bind_map, Function.comp_def]
  rfl

theorem import_run (m : Model) (z : {r // D.allowed r}) :
    history S c (client D m) () (.inr z) 2 = PMF.pure (priorTape z.val) := by
  simp only [history, client, paths, PMF.pure_bind, step, PMF.pure_map]
  rfl

/-- Only the prior pair itself goes to the fallback in the second case.
    The earlier auxiliary input, certificate of provenance and hidden
    proving state are absent. -/
def previous (r : Request) : List Notice := [⟨.received (some r), none⟩]

variable (R : Fallback m)

structure Fees where
  service : Input → Cost
  capture : R.Code → Input → Cost
  prior : R.Code → Request → Cost

variable (F : Fees R)

noncomputable def reader : Readers m where
  Code := R.Code
  run e r := (R.draw e).map fun seed => R.onMiss e seed (previous r) ⟨r, []⟩
  cost := F.prior

noncomputable def meter : Meter (plan D m) R where
  original _ := Sum.elim F.service (fun z => bill z.val)
  extra _ e := Sum.elim (F.capture e) (fun z => F.prior e z.val)
  reserve _ := Sum.elim (byteCount .managed) (fun _ => 0)
  holds a z log seen := by
    cases (show Unit from a)
    change log ∈ (history S c (client D m) () z 2).support at seen
    cases z with
    | inl b =>
      rw [service_run] at seen
      obtain ⟨y, _, rfl⟩ := (PMF.mem_support_map_iff ..).mp seen
      exact (bill_exact .managed b y).le
    | inr z =>
      rw [import_run] at seen
      obtain rfl := (PMF.mem_support_pure_iff ..).mp seen
      exact Nat.le_refl 0

noncomputable abbrev test := game (plan D m) (meter D R F)

theorem prior_run (z : {r // D.allowed r}) :
    (test D R F).run () (.inr z) = PMF.pure ⟨z.val, []⟩ := by
  change (plain S c (client D m) () (.inr z) 2).map _ = _
  rw [← erase_history, import_run, PMF.pure_map, PMF.pure_map]
  rfl

theorem prior_joint (e : R.Code) (z : {r // D.allowed r}) :
    (test D R F).joint () e (.inr z) =
      ((reader R F).run e z.val).map (deliver ⟨z.val, []⟩) := by
  change (((history S c (client D m) () (.inr z) 2).bind fun xs =>
    (R.draw e).map (Prod.mk xs)).map _) =
      ((R.draw e).map _).map _
  rw [import_run, PMF.pure_bind, PMF.map_comp, PMF.map_comp]
  rfl

theorem prior_bill (e : R.Code) (z : {r // D.allowed r}) :
    (test D R F).jointCost () e (.inr z) = plus (bill z.val) (F.prior e z.val) := by
  change plus (bill z.val) (plus (F.prior e z.val) (storage 0)) = _
  simp [storage, plus]

theorem fresh_zero (e : R.Code) (b : Input) :
    ((test D R F).joint () e (.inl b)).toOuterMeasure
      {x | ExtractionFailure (test D R F) .strict (.inl b) x} = 0 := by
  unfold test
  rw [exact_error (plan D m) (meter D R F) () e (.inl b)]
  apply (PMF.toOuterMeasure_apply_eq_zero_iff ..).mpr
  apply Set.disjoint_left.mpr
  intro p seen bad
  obtain ⟨log, run, choice⟩ := (PMF.mem_support_bind_iff ..).mp seen
  change log ∈ (history S c (client D m) () (.inl b) 2).support at run
  rw [service_run] at run
  obtain ⟨y, made, rfl⟩ := (PMF.mem_support_map_iff ..).mp run
  obtain ⟨seed, _, rfl⟩ := (PMF.mem_support_map_iff ..).mp choice
  have accepted : Accepts S c (forward y).request := bad.1
  have missing : ¬ Covered [.call .managed b y] (forward y).request.statement := bad.2.1
  cases y with
  | none => exact blank_rejected S c accepted
  | some r =>
    obtain ⟨good, same, _⟩ := produced made
    exact missing ⟨b, some r, List.mem_singleton_self _, good, same.symm⟩

theorem prior_iff (e : R.Code) (z : {r // D.allowed r}) {ε : ℝ≥0∞} :
    ((test D R F).joint () e (.inr z)).toOuterMeasure
      {x | ExtractionFailure (test D R F) .strict (.inr z) x} ≤ ε ↔
    (Accepts S c z.val → ((reader R F).run e z.val).toOuterMeasure
      {x | ¬ ValidReply z.val.statement x} ≤ ε) := by
  rw [prior_joint D R F e z, PMF.toOuterMeasure_map_apply]
  by_cases ok : Accepts S c z.val
  · simp only [Set.preimage_ofPred_eq, ExtractionFailure, deliver, Prior, ok, true_and,
      not_false_eq_true, FlatRelay.read_iff, true_implies]
  · simp [ExtractionFailure, deliver, ok]

variable {B : Budget m} {ε δ : ℝ≥0∞}

def PaysManaged (B : Budget m) (e : R.Code) : Prop :=
  ∀ b, (F.service b).fits B.adversary →
    (plus (F.service b) (plus (F.capture e b) (storage (byteCount .managed b)))).fits B.extractor

/-- One algorithm for both branches, selected before the input. The
    managed branch needs only the budget. The prior branch still needs a
    public opening for every in-scope accepted pair, even a genuine one. -/
theorem mixed_iff (live : Live (test D R F) B) (small : ε + δ < 1) :
    KnowledgeSoundness (test D R F) B .strict ε δ ↔
      ∃ e : R.Code, PaysManaged R F B e ∧
        ∀ r, D.allowed r → (bill r).fits B.adversary →
          (plus (bill r) (F.prior e r)).fits B.extractor ∧
          (Accepts S c r → ((reader R F).run e r).toOuterMeasure
            {x | ¬ ValidReply r.statement x} ≤ ε) := by
  constructor
  · intro strong
    obtain ⟨a, z, active⟩ := live
    have unit : a = () := Subsingleton.elim (α := Unit) _ _
    subst a
    obtain ⟨e, works⟩ := strong.2.2 () ⟨z, active⟩
    refine ⟨e, ?_, ?_⟩
    · intro b scope
      exact (works (.inl b) scope).1
    · intro r ok pay
      let offered : {r // D.allowed r} := ⟨r, ok⟩
      obtain ⟨paid, _, opening⟩ := works (.inr offered) pay
      rw [prior_bill D R F e offered] at paid
      exact ⟨paid, (prior_iff D R F e offered).mp opening⟩
  · rintro ⟨e, generated, earlier⟩
    refine ⟨live, small, ?_⟩
    intro a _
    have unit : a = () := Subsingleton.elim (α := Unit) _ _
    subst a
    refine ⟨e, ?_⟩
    intro z scope
    have same := no_change (plan D m) (meter D R F) () e z
    have close : Close ((test D R F).run () z)
        (((test D R F).joint () e z).map Joint.publicOutput) δ :=
      same.symm ▸ close_same _ _
    change Start D at z
    cases z with
    | inl b =>
      exact ⟨generated b scope, close, (fresh_zero D R F e b).le.trans zero_le⟩
    | inr w =>
      obtain ⟨paid, opens⟩ := earlier _ w.property scope
      exact ⟨(prior_bill D R F e w).symm ▸ paid, close, (prior_iff D R F e w).mpr opens⟩

theorem prior_necessary (strong : KnowledgeSoundness (test D R F) B .strict ε δ) :
    PublicOpening D (reader R F) B ε := by
  obtain ⟨e, _, opens⟩ := (mixed_iff D R F strong.1 strong.2.1).mp strong
  exact ⟨e, opens⟩

/-- The prior branch can require actual provenance in its input type and
    record that exact prior certificate in the history. Even then, the
    receipt-only recorder fails the strict rule on a single affordable
    accepted pair. It never learns the witness from provenance. -/
theorem history_alone (F : Fees (noOtherAccess m)) {r : Request}
    (issued : Issuable S c r) (fits : (bill r).fits B.adversary) :
    ¬ KnowledgeSoundness (test (priorIssue S c) (noOtherAccess m) F) B .strict ε δ := by
  intro strong
  obtain ⟨e, works⟩ := prior_necessary _ _ _ strong
  obtain ⟨_, valid⟩ := works r issued fits
  obtain ⟨_, _, _, _, _, ok⟩ := issued
  have err := valid ok
  change ((PMF.pure ()).map (fun _ => (none : Reply))).toOuterMeasure _ ≤ ε at err
  rw [PMF.pure_map] at err
  have one : (PMF.pure (none : Reply)).toOuterMeasure
      {x | ¬ ValidReply r.statement x} = 1 := by
    apply (PMF.toOuterMeasure_apply_eq_one_iff ..).mpr
    intro x hx
    have eq : x = none := (PMF.mem_support_pure_iff ..).mp hx
    simp [eq, ValidReply]
  rw [one] at err
  exact (not_lt_of_ge (err.trans le_self_add)) strong.2.1

end FlatOrigin.Mixed
