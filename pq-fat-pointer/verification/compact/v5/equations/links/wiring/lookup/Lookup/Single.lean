module
public import Lookup.Rule
@[expose] public section
namespace RustEval.Lookup
open Aeneas
open FlatProtocol ScalarBridge FatPointer Wiring
open scoped FlatTranspose Classical
noncomputable section
set_option maxRecDepth 2000

variable {rand ev : Array Nat} {col : Algebra.Point} {k : Nat}
    {r e : Row → E} {c : Col → E}

theorem all_rules (h : Reads rand col ev k r e c) (xs : Tape) (s : Totals)
    (m : Array Nat) (hm : m.size = 561) :
    forIn (xs.map assignment) (attach s m) (rule rand col ev k) =
      if valid m xs then some (attach (applyAmount s (total r e c xs)) (xs.foldl flagged m))
      else none := by
  induction xs generalizing s m with
  | nil =>
    simp [valid,Wiring.Distinct,total_nil,apply_zero]
  | cons x xs ih =>
    rw [List.map_cons,List.forIn_cons]
    by_cases hx : clear m x
    · rw [step_clear h x s m hm hx,valid_next _ _ _ hm hx]
      have hm' : (flagged m x).size = 561 := by simp [flagged,hm]
      simp only [Option.bind_eq_bind,Option.bind_some,ih _ _ hm',apply_add,total_cons,
        List.foldl_cons]
    · rw [step_bad _ _ _ _ x s m hm hx]
      simp [valid,hx]

theorem one_plan (h : Reads rand col ev k r e c) (xs : Tape) (s : Totals) :
    chunk rand col ev (⟨561,xs.map assignment⟩,k) s =
      if Wiring.Distinct xs then some (.yield (applyAmount s (total r e c xs))) else none := by
  have h1 := all_rules h xs s (Array.replicate 561 0) (by simp)
  rw [valid_initial] at h1
  unfold chunk
  unfold attach at h1
  simp only [h1]
  split <;> simp [*]

def amount (s : Evaluation) (c : Col → E) : Amount :=
  (Wiring.dot c (accounts s).fixed,Wiring.finish (accounts s) c)

def checked (t : Evaluation) (c : Col → E) : Option Amount :=
  if t.destinations.overlap = 0#u32 then some (amount t c) else none

/-- Arbitrary incoming weights and constants. The seen array is local
to the corresponding 561-row signature segment. -/
theorem native_plan (r e diag : Grid) (key : Key) (cs : List Command) (s : Totals)
    (hd : ∀ i : Row, get diag i = get r i * get e i)
    (h : Reads rand col ev k (get r) (get e) c) :
    let xs := cs.foldl emit []
    ∃ t, run (initial r e diag key) cs = Aeneas.Std.Result.ok t ∧
      chunk rand col ev (⟨561,xs.map assignment⟩,k) s =
      (checked t c).map (fun z => .yield (applyAmount s z)) := by
  obtain ⟨t,ht,gd,weights⟩ := schedule_correct r e diag key cs hd
  have equality : amount t c = total (get r) (get e) c (cs.foldl emit []) :=
    by unfold amount total; exact congr (congrArg Prod.mk (weights c).1) (funext (weights c).2)
  refine ⟨t,ht,?_⟩
  rw [one_plan h,checked]
  simp only [gd,equality]
  split <;> rfl
end
end RustEval.Lookup
