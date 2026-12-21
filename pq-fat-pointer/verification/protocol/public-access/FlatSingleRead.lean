module

public import FlatAccessProof
public import FlatComposition

/-!
# M3-08. One external read with explicit replay costs

Compile any controller for this public interface into one that asks only
for the raw statement and proof, once. It can run the old controller as
a local subroutine. The joint distribution of its final answer and cost
is fixed by the original path law. The simulation charges for computing
and holding the view, the extra request and every original local action.
An actual efficient implementation of each local operation and the setup
fee must still be justified.
-/

@[expose] public section
namespace FlatAccess
open FlatSpec FlatContract FlatProtocol FlatRelay
open scoped ENNReal

/-- Reserve the existing dispatch and output charge for the outer return.
    `run_bound` guarantees that these steps are present on each path. -/
def reserveReturn (x : Outcome) : Cost :=
  { x.spent with steps := x.spent.steps - (1 + width x.answer) }

variable {m : Model} (L : Local m) (fee : Setup)

/-- The new machine's only external request is for the public byte pair.
    Its local subroutine sees the same two-method API, now implemented by
    a pure computation. It retains no state from a previous execution. -/
noncomputable def single : Local m where
  Code := L.Code
  State := Unit
  boot _ := ((), ticks 0)
  fuel _ := 2
  step e _ last := match last with
    | none => PMF.pure (.ask .forward (), ticks 0)
    | some (.bytes r) => (run L e (fromBytes r)).map fun x =>
        (.done x.answer, plus (fee r) (reserveReturn x))
    | some (.trace _) => PMF.pure (.done none, ticks 0)

/-- External calls only. The old calls are still charged in `x.spent`. -/
def returned (setup : Cost) (x : Outcome) : Outcome :=
  let y := prepend (ticks 0) (terminal x.answer (plus setup (reserveReturn x)))
  { y with spent := plus (ticks 0) y.spent }

/-- The other method could be unavailable or contain arbitrary data.
    Only the answer to `forward` is used by this two-transition program. -/
theorem single_law (e : L.Code) (r : Request) (external : Server)
    (read : external .forward = .bytes r) :
    run (single L fee) e external = (run L e (fromBytes r)).map (returned (fee r)) := by
  simp only [run, single, walk, read, PMF.pure_bind, PMF.bind_map, PMF.map_bind,
    Function.comp_apply, PMF.pure_map, PMF.map_comp]
  rfl

theorem returned_cost (e : L.Code) (r : Request) {x : Outcome}
    (seen : x ∈ (run L e (fromBytes r)).support) :
    (returned (fee r) x).spent = plus (ticks 1) (plus (fee r) x.spent) := by
  have work := (run_bound L e _ seen).2.1
  simp only [returned, prepend, terminal, reserveReturn, plus, ticks, Cost.mk.injEq]
  omega

theorem single_path (e : L.Code) (r : Request) (external : Server)
    (read : external .forward = .bytes r) {y : Outcome}
    (seen : y ∈ (run (single L fee) e external).support) :
    y.calls = 1 ∧ ∃ x ∈ (run L e (fromBytes r)).support,
      y.answer = x.answer ∧ y.spent = plus (ticks 1) (plus (fee r) x.spent) := by
  rw [single_law L fee _ r _ read] at seen
  obtain ⟨x, hx, rfl⟩ := (PMF.mem_support_map_iff ..).mp seen
  exact ⟨rfl, x, hx, rfl, returned_cost L fee e r hx⟩

theorem single_answers (e : L.Code) (r : Request) (external : Server)
    (read : external .forward = .bytes r) :
    (run (single L fee) e external).map Outcome.answer =
      (run L e (fromBytes r)).map Outcome.answer := by
  rw [single_law L fee _ r _ read, PMF.map_comp]
  rfl

/-- The exact program budget includes the new read and the setup fee. -/
noncomputable def onePass (e : Program L) : Program (single L fee) where
  code := e.code
  limit r := plus (ticks 1) (plus (fee r) (e.limit r))
  paid r y seen := by
    obtain ⟨_, x, hx, _, cost⟩ := single_path L fee e.code r (fromBytes r) rfl seen
    have paid := e.paid r x hx
    rw [cost]
    simp only [Cost.fits, plus, ticks] at paid ⊢
    omega

/-- This service has no transcript to give. It never computes `inspect`. -/
def raw (r : Request) : Server
  | .forward => .bytes r
  | .verifier => .trace none

noncomputable def once : Readers m where
  Code := Program L
  run e r := (run (single L fee) e.code (raw r)).map Outcome.answer
  cost e r := (onePass L fee e).limit r

theorem once_paid (e : Program L) (r : Request) {y : Outcome}
    (seen : y ∈ (run (single L fee) e.code (raw r)).support) :
    y.calls = 1 ∧ y.spent.fits ((once L fee).cost e r) := by
  obtain ⟨count, x, hx, _, cost⟩ := single_path L fee e.code r (raw r) rfl seen
  have paid := e.paid r x hx
  refine ⟨count, ?_⟩
  rw [cost]
  change (plus (ticks 1) (plus (fee r) x.spent)).fits
    (plus (ticks 1) (plus (fee r) (e.limit r)))
  simp only [Cost.fits, plus, ticks] at paid ⊢
  omega

variable {P : Inputs} {B B' : Budget m} {ε δ : ℝ≥0∞}

/-- A free, faithful stored record can be removed if all components of
    the budget can cover replay plus the additional raw request. Any
    instruction cost beyond dispatch belongs in `fee`. -/
theorem one_read {reserve : Cost} (same : B'.adversary = B.adversary)
    (charge : ∀ r, P.allowed r → (bill r).fits B.adversary → (fee r).fits reserve)
    (room : (plus B.extractor (plus (ticks 1) reserve)).fits B'.extractor)
    (strong : KnowledgeSoundness (recorded L (fun _ => ticks 0) P) B .strict ε δ) :
    PublicOpening P (once L fee) B' ε := by
  obtain ⟨e, works⟩ := public_necessary L (fun _ => ticks 0) strong
  refine ⟨e, ?_⟩
  intro r allowed fits
  rw [same] at fits
  obtain ⟨budget, opens⟩ := works r allowed fits
  constructor
  · have paid := charge r allowed fits
    change (plus (bill r) (plus (ticks 0) (e.limit r))).fits B.extractor at budget
    change (plus (bill r) (plus (ticks 1) (plus (fee r) (e.limit r)))).fits B'.extractor
    apply fits_trans _ room
    simp only [Cost.fits, plus, ticks] at budget paid ⊢
    omega
  · intro ok
    change ((run (single L fee) e.code (raw r)).map Outcome.answer).toOuterMeasure _ ≤ ε
    rw [single_answers L fee _ r (raw r) rfl]
    exact opens ok

/-- With the stronger premise for *all* admissible prior byte pairs,
    and a budgeted postprocessing implementation in the larger experiment,
    one such reader suffices for every public submission law. No assumption
    that a reader for issued pairs extends to other pairs is made. -/
theorem all_pairs {E : Experiment m candidate cfg} {reserve : Cost}
    (same : B'.adversary = B.adversary)
    (charge : ∀ r, FitsPrior r → (bill r).fits B.adversary → (fee r).fits reserve)
    (room : (plus B.extractor (plus (ticks 1) reserve)).fits B'.extractor)
    (strong : KnowledgeSoundness
      (recorded L (fun _ => ticks 0) (arbitraryPrior candidate cfg)) B .strict ε δ)
    (live : Live E B') (copies : (copyCost 1048814).fits B'.adversary)
    (post : CanPostprocess E B' (once L fee)) :
    KnowledgeSoundness E B' .strict ε 0 :=
  from_reader candidate_format live copies post (lt_of_le_of_lt le_self_add strong.2.1)
    (one_read L fee same charge room strong)

end FlatAccess
