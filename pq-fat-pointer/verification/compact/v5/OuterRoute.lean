module
import all Init.Control.State
import all Init.Control.Option
import all TapeBufferReader
public import Controller
public import OuterPlan

/-!
The extracted outer loop requests a schedule and invokes the translated
phase on demand. A pure list built by LevelPlan is only a specification
for this proof. The executable adapter never precomputes the schedules.
-/
@[expose] public section
namespace Compact.Portable.OuterRoute
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP
open FlatSpec FlatProtocol PhysicalTape PhasePlan
set_option maxHeartbeats 900000
set_option maxRecDepth 2048

variable {E : Type} (reader : FlatProtocol.Level → PhaseRoute.Reader E) (bad : E)

def adapter : RustOuter.Reader State E Bytes RustLevel.Schedule where
  schedule t mu lanes i length count := do
    let data ← RustLevel.schedule mu lanes i length count
    match data with
    | none => ok (.Err bad,t)
    | some d => ok (.Ok d,t)
  phase t root data count :=
    RustPhase.run (reader (ReaderLevel.unpack count.val data).1) t root data count

private theorem cons (g : Shape) (mu lanes : Usize)
    (hm : mu.val = g.mu) (hw : lanes.val = g.lanes)
    (length : Nat) (x : Nat × Nat) (e : LevelPlan.Entry)
    (row : LevelPlan.one g length x = ok e) (xs : List (Nat × Nat)) (root : Bytes) :
    OuterPlan.indexed (adapter reader bad) mu lanes length (x::xs) root =
      chain (fun t => RustPhase.run (reader e.view.1) t root e.data e.count)
        (fun next => OuterPlan.indexed (adapter reader bad) mu lanes length xs (next.getD root)) := by
  obtain ⟨count,i⟩ := x
  unfold LevelPlan.one at row
  split at row
  · rename_i size
    obtain ⟨out,raw,_⟩ := TapeBufferReader.found (ReaderLevel.schedule_exact
      (machine g.mu size.1) (machine g.lanes size.2.1)
      (machine i size.2.2.1) (machine length size.2.2.2.1) (machine count size.2.2.2.2))
    cases out with
    | none => simp only [raw,bind_ok,fail_not_ok] at row
    | some data =>
      simp only [raw,bind_ok,Result.ok.injEq] at row
      subst e
      have m : machine g.mu size.1 = mu := UScalar.eq_of_val_eq hm.symm
      have w : machine g.lanes size.2.1 = lanes := UScalar.eq_of_val_eq hw.symm
      rw [m,w] at raw
      funext t
      rw [OuterPlan.indexed,dite_eq_left size.2.2]
      simp only [adapter,raw,bind_ok,uncurry_apply_pair,chain,LevelPlan.Entry.view]
  · simp only [fail_not_ok] at row

def discardRoot (f : Op State E Bytes) : Program Unit := do
  let _ ← PhaseRoute.checked f
  pure ()

private theorem table (g : Shape) (mu lanes : Usize)
    (hm : mu.val = g.mu) (hw : lanes.val = g.lanes)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64)
    (xs : List (Nat × Nat)) (valid : ∀ x ∈ xs, x ∈ (queries g.mu).zipIdx) :
    ∃ es, xs.mapM (LevelPlan.one g (queries g.mu).length) = ok es ∧
      ∀ root, discardRoot (OuterPlan.indexed (adapter reader bad) mu lanes
        (queries g.mu).length xs root) = Controller.phases reader es root := by
  induction xs with
  | nil =>
    refine ⟨[],rfl,?_⟩
    intro root
    simp only [OuterPlan.indexed,discardRoot,PhaseRoute.checked_ret,pure_bind,Controller.phases]
  | cons x xs ih =>
    obtain ⟨e,okrow,_⟩ := LevelPlan.one_exact g range width x (valid _ (by simp))
    obtain ⟨es,rows,rest⟩ := ih fun a ha => valid a (List.mem_cons_of_mem _ ha)
    refine ⟨e::es,?_,?_⟩
    · rw [List.mapM_cons,okrow,rows]
      simp only [bind_tc_eq,bind_ok,pure_tc_eq]
    intro root
    rw [cons reader bad g mu lanes hm hw _ x e okrow,Controller.phases]
    simp only [discardRoot,PhaseRoute.checked_chain,bind_assoc,PhaseRoute.invoke]
    exact congrArg (fun k => PhaseRoute.invoke (reader e.view.1) root e.data e.count >>= k)
      (funext fun next => rest (next.getD root))

def invoke (mu lanes : Usize) (counts : Slice Usize) (root : Bytes) : Program Unit :=
  discardRoot fun t => RustOuter.run (adapter reader bad) t root mu lanes counts

/-- The native slice is read left to right. Query lookup itself is an
    explicit premise. No phase callback laws or success assumptions. -/
theorem invoke_eq (g : Shape) (mu lanes : Usize) (counts : Slice Usize)
    (hm : mu.val = g.mu) (hw : lanes.val = g.lanes)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64)
    (same : OuterPlan.numbers counts = queries g.mu) (es : List LevelPlan.Entry)
    (build : LevelPlan.build g (queries g.mu) = ok es) (root : Bytes) :
    invoke reader bad mu lanes counts root = Controller.phases reader es root := by
  obtain ⟨entries,proof,eq⟩ := table reader bad g mu lanes hm hw range width
    (queries g.mu).zipIdx (fun _ h => h)
  have identical : entries = es := Result.ok_injective (proof.symm.trans build)
  subst es
  unfold invoke
  simp only [OuterPlan.run_eq,same]
  exact eq root

/-- Keep the actual query-count slice. A caller using the translated
    geometry can enter here without rebuilding count words from a list. -/
def phases (g : Shape) (counts : Slice Usize) (root : Bytes) : Program Unit :=
  if h : fitsWord g.mu ∧ fitsWord g.lanes then
    invoke reader bad (machine g.mu h.1) (machine g.lanes h.2) counts root
  else primitive fun _ => fail .panic

theorem phases_eq (g : Shape) (counts : Slice Usize)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64)
    (same : OuterPlan.numbers counts = queries g.mu) (es : List LevelPlan.Entry)
    (build : LevelPlan.build g (queries g.mu) = ok es) (root : Bytes) :
    phases reader bad g counts root = Controller.phases reader es root := by
  have cap : 64 ≤ Usize.max := by scalar_tac
  have fits : fitsWord g.mu ∧ fitsWord g.lanes := by unfold fitsWord; omega
  rw [phases,dite_eq_left fits]
  exact invoke_eq reader bad g _ _ counts rfl rfl range width same es build root

/-- The eager list on the specification side disappears entirely here.
    Only the supplied counts, geometry and per-phase callback laws remain. -/
theorem phases_physical (laws : ∀ v, PhaseRoute.Laws (reader v) v)
    (g : Shape) (counts : Slice Usize)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64)
    (same : OuterPlan.numbers counts = queries g.mu) (root : Bytes) :
    phases reader bad g counts root = PhysicalRoute.phases (levels g) root := by
  obtain ⟨es,build,rows⟩ := LevelPlan.build_exact g range width
  rw [phases_eq reader bad g counts range width same es build root,
    Controller.phases_eq reader laws es (Controller.row g es range width rows),
    LevelPlan.ordered g es rows]

end Compact.Portable.OuterRoute
