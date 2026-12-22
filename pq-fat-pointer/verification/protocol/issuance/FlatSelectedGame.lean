module

public import FlatExternal
public import FlatSelection

/-!
# M3-08. Which adaptive signer sets are covered?

This fallback can use earlier managed inputs and the current public
certificate only. It reads the target roster from the public frame,
collects matching signature bytes, then validates the final witness.
It is an extractor component in the proof experiment, not a verifier.
-/

@[expose] public section
namespace FlatOrigin.Selection
open FlatSpec FlatContract FlatRelay FlatProtocol
open scoped ENNReal

def finish (s : Statement) (rows : Roster s) (xs : List Notice) : Reply :=
  let w := build s rows (pool s rows xs)
  if checkWitness s w then some ((Disclosed.batch s).encode w) else none

/-- A successfully returned batch always opens the exact target, even
    when the target proof itself does not verify. -/
theorem safe (s : Statement) (rows : Roster s) (xs : List Notice) {raw : Bytes}
    (h : finish s rows xs = some raw) : ValidReply s.encode (some raw) := by
  simp only [finish] at h
  split at h
  · rename_i checked
    cases Option.some.inj h
    exact ⟨_, rfl, (Disclosed.check_iff ..).mpr
      ⟨s, _, rfl, rfl, (checkWitness_iff ..).mp checked⟩⟩
  · contradiction

theorem finish_iff (s : Statement) (rows : Roster s) (past : List FlatOrigin.Event)
    (admit : Admissible s rows) (root : rosterDigest rows = s.rosterRoot) :
    ValidReply s.encode (finish s rows (past.map observe)) ↔ Available s rows past := by
  rw [← build_iff s rows past admit root, ← checkWitness_iff]
  cases h : finish s rows (past.map observe) with
  | none =>
    simp [finish, ite_eq_right_iff] at h
    simp [ValidReply, h]
  | some raw =>
    have ok := safe s rows _ h
    simp only [finish] at h
    split at h
    · exact iff_of_true ok (by assumption)
    · contradiction

def recover (xs : List Notice) (x : Submission) : Reply := do
  let ⟨s, view⟩ ← FlatAccess.inspect x.request
  finish s view.rows xs

def ByKey (past : List FlatOrigin.Event) (r : Request) : Prop :=
  ∃ o, FlatAccess.inspect r = some o ∧ Available o.1 o.2.rows past

theorem recover_iff (past : List FlatOrigin.Event) (x : Submission)
    (ok : Accepts candidate cfg x.request) :
    ValidReply x.request.statement (recover (past.map observe) x) ↔ ByKey past x.request := by
  obtain ⟨⟨s, view⟩, seen, _, admit, root, _⟩ := (FlatAccess.accepted_iff ..).mp ok
  have same : x.request.statement = s.encode := ((FlatAccess.inspect_iff ..).mp seen).2.1
  simp only [recover, ByKey, seen, Option.some.injEq,
    exists_eq_left', same]
  exact finish_iff s view.rows past admit root

noncomputable abbrev byKey (m : Model) : Fallback m where
  Code := Unit
  Seed := Unit
  draw _ := PMF.pure ()
  onMiss _ _ := recover

/-- No implication between equal statement bytes and equal rosters under
    a digest is required. The exact-statement route uses its own validated
    witness. The per-key route requires the literal public roster. -/
def Ready (past : List FlatOrigin.Event) (r : Request) :=
  Covered past r.statement ∨ ByKey past r

theorem ready_iff (m : Model) (past : List FlatOrigin.Event) (x : Submission)
    (ok : Accepts candidate cfg x.request) :
    ValidReply x.request.statement (route (byKey m) () () (past.map observe) x) ↔
      Ready past x.request := by
  apply not_iff_not.mp
  rw [bad_iff]
  change (¬ Covered past x.request.statement ∧
    ¬ ValidReply x.request.statement (recover (past.map observe) x)) ↔ _
  rw [recover_iff past x ok, Ready, not_or]

theorem succeeds_iff (m : Model) (log : List FlatOrigin.Event) (i : Nat)
    (ok : Accepts candidate cfg (submission log i).request) :
    Opens (submission log i).request.statement
      (report (byKey m) () (log, ()) i).opening ↔
        Ready (log.take i) (submission log i).request := by
  rw [← ready_iff m _ _ ok, ← FlatRelay.read_iff]
  simp only [report, answer, submission, deliver, List.map_map, List.map_take]
  rfl

variable {m : Model} {C : Client m} (P : Plan candidate cfg C)
    (M : Meter P (byKey m)) {B : Budget m}

/-- Even pooling cannot help this passive procedure on a cold start.
    Admission guarantees there really is a selected key to account for. -/
theorem cold {past : List FlatOrigin.Event} {r : Request}
    (ok : Accepts candidate cfg r) (nothing : ∀ st, ¬ Covered past st) :
    ¬ Ready past r := by
  rintro (h | ⟨o, observed, avail⟩)
  · exact nothing _ h
  obtain ⟨v, actual, _, admissible, _⟩ := (FlatAccess.accepted_iff ..).mp ok
  obtain rfl := Option.some.inj (actual.symm.trans observed)
  obtain ⟨i, hi⟩ := admissible.signers_nonempty
  obtain ⟨p, call, _⟩ := avail i (Finset.mem_filter.mp hi).2
  obtain ⟨b, y, t, w, mem, opened, _⟩ := call
  exact nothing b.statement ⟨b, y, mem, (valid_iff b).mpr ⟨_, opened⟩, rfl⟩

/-- The event below depends only on which earlier inputs are available.
    It does not run an extractor or refer to a choice of witness. -/
def Uncovered (log : List FlatOrigin.Event) (i : Nat) : Prop :=
  let r := (submission log i).request
  Accepts candidate cfg r ∧ ¬ Ready (log.take i) r

theorem uncovered_iff (m : Model) (log : List FlatOrigin.Event) (i : Nat) :
    Unresolved (byKey m) candidate cfg () (log, ()) i ↔ Uncovered log i := by
  change (Accepts candidate cfg (submission log i).request ∧
    ¬ Covered (log.take i) (submission log i).request.statement ∧
    ¬ ValidReply (submission log i).request.statement
       (recover ((log.take i).map observe) (submission log i))) ↔ _
  unfold Uncovered
  dsimp only
  apply and_congr_right
  intro ok
  rw [recover_iff (log.take i) (submission log i) ok, Ready, not_or]

/-- A successful, observed call on the same statement always suffices.
    A genuine public answer received without that call need not suffice. -/
theorem from_call {a : C.Code} {z : C.Aux} {n i : Nat} {log : List FlatOrigin.Event}
    (run : log ∈ (history candidate cfg C a z n).support)
    {b : Input} {r : Request} (seen : Event.call .managed b (some r) ∈ log.take i)
    (same : r.statement = (submission log i).request.statement) :
    ¬ Uncovered log i := by
  have prior := List.mem_of_mem_take seen
  have made : some r ∈ (issue candidate cfg b).support :=
    (history_real candidate cfg C a z n run).2 _ prior
  obtain ⟨ok, st, _⟩ := produced made
  exact fun bad => bad.2 (.inl ⟨b, some r, seen, ok, st.symm.trans same⟩)

def Gap (a : C.Code) : Set (List FlatOrigin.Event) :=
  {log | Uncovered log (P.pick a (log.map publicEvent)).val}

/-- The strict failure probability is exactly the mass of insufficiently
    covered accepted submissions in the original instrumented history.
    The selector may depend on the entire measured public transcript. -/
theorem coverage_error (a : C.Code) (z : C.Aux) :
    ((game P M).joint a () z).toOuterMeasure
      {x | ExtractionFailure (game P M) .strict z x} =
    (history candidate cfg C a z (P.rounds a)).toOuterMeasure (Gap P a) := by
  rw [exact_error P M a () z]
  have projected : plays P (byKey m) a () z =
      (history candidate cfg C a z (P.rounds a)).map (fun log => (log, ())) := by
    simp only [plays, byKey, PMF.pure_map]
    rfl
  rw [projected, PMF.toOuterMeasure_map_apply]
  congr 1
  ext log
  exact uncovered_iff m log _

variable {ε δ : ℝ≥0∞}

/-- Exact criterion for this passive policy only. No independently
    sampled attempts or public provenance assumptions are required. -/
theorem strict_coverage_iff (live : Live (game P M) B) (small : ε + δ < 1) :
    KnowledgeSoundness (game P M) B .strict ε δ ↔
      ∀ a z, InScope (game P M) B a z →
        (jointBill P M a () z).fits B.extractor ∧
        (history candidate cfg C a z (P.rounds a)).toOuterMeasure (Gap P a) ≤ ε := by
  constructor
  · intro strong a z inside
    obtain ⟨e, works⟩ := strong.2.2 a ⟨z, inside⟩
    cases (show Unit from e)
    have ok := works z inside
    exact ⟨ok.1, (coverage_error P M a z) ▸ ok.2.2⟩
  · intro works
    refine ⟨live, small, ?_⟩
    intro a _
    refine ⟨(), ?_⟩
    intro z inside
    obtain ⟨paid, good⟩ := works a z inside
    refine ⟨paid, ?_, ?_⟩
    · rw [no_change P M a () z]
      exact close_same _ _
    · rwa [coverage_error P M a z]

/-- A lower bound on the error of this particular recorder. It is also
    useful when the client randomly mixes new and pre-existing inputs. -/
theorem no_input_bound (a : C.Code) (z : C.Aux) :
    (history candidate cfg C a z (P.rounds a)).toOuterMeasure
      {log | let i := (P.pick a (log.map publicEvent)).val
             Accepts candidate cfg (submission log i).request ∧
             ∀ st, ¬ Covered (log.take i) st} ≤
    ((game P M).joint a () z).toOuterMeasure
      {x | ExtractionFailure (game P M) .strict z x} := by
  rw [coverage_error P M a z]
  apply MeasureTheory.OuterMeasure.mono
  intro log h
  exact ⟨h.1, cold h.1 h.2⟩

/-- If every accepted submission has the required earlier inputs, this
    particular recorder meets the strict goal at zero error and loss.
    The coverage hypothesis must hold throughout the supported workload.
    It remains unproved for the general protocol. -/
theorem strict_from_coverage (live : Live (game P M) B)
    (paid : ∀ a z, InScope (game P M) B a z → (jointBill P M a () z).fits B.extractor)
    (coverage : ∀ a z, InScope (game P M) B a z →
      ∀ log ∈ (history candidate cfg C a z (P.rounds a)).support, ∀ i : Fin (P.rounds a),
      Accepts candidate cfg (submission log i.val).request →
        Ready (log.take i.val) (submission log i.val).request) :
    KnowledgeSoundness (game P M) B .strict 0 0 := by
  apply (strict_coverage_iff P M live (by simp)).mpr
  intro a z scope
  refine ⟨paid a z scope, le_of_eq ?_⟩
  apply (PMF.toOuterMeasure_apply_eq_zero_iff ..).mpr
  apply Set.disjoint_left.mpr
  intro log seen bad
  exact bad.2 (coverage a z scope log seen (P.pick a (log.map publicEvent)) bad.1)

/-- A direct check of the mixed experiment with this specific extension.
    A single affordable and honestly issuable prior certificate suffices.
    Other extractors are outside this negative control. -/
theorem prior_gap (F : Mixed.Fees (byKey m)) {r : Request}
    (issued : Issuable candidate cfg r) (fits : (bill r).fits B.adversary)
    {ε δ : ℝ≥0∞} :
    ¬ KnowledgeSoundness
      (Mixed.test (priorIssue candidate cfg) (byKey m) F) B .strict ε δ := by
  intro strong
  obtain ⟨e, works⟩ := Mixed.prior_necessary _ _ _ strong
  obtain ⟨_, valid⟩ := works r issued fits
  obtain ⟨_, _, _, _, _, ok⟩ := issued
  have err := valid ok
  let reply := recover (Mixed.previous r) ⟨r, []⟩
  have bad : ¬ ValidReply r.statement reply := by
    intro good
    have available := (recover_iff [.imported r] ⟨r, []⟩ ok).mp good
    exact cold (past := [.imported r]) ok (by simp [Covered]) (.inr available)
  change ((PMF.pure ()).map (fun _ => reply)).toOuterMeasure _ ≤ ε at err
  rw [PMF.pure_map] at err
  have one : (PMF.pure reply).toOuterMeasure {x | ¬ ValidReply r.statement x} = 1 := by
    apply (PMF.toOuterMeasure_apply_eq_one_iff ..).mpr
    intro x hx
    have eq : x = reply := (PMF.mem_support_pure_iff ..).mp hx
    exact eq.symm ▸ bad
  rw [one] at err
  exact (not_lt_of_ge (err.trans le_self_add)) strong.2.1

end FlatOrigin.Selection
