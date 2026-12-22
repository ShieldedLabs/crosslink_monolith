module
public import NativePlan.Primitives
@[expose] public section
namespace NativePlan
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

def pattern (i j : Nat) (bs : FlatSpec.Bytes) (a : Nat) (_ : PUnit) :
    Flow (ForInStep PUnit) := do
  fixWord i (j+a) (low 8 (bs.drop (8*a)))
  return .yield PUnit.unit

def assigns (i j : Nat) (bs : FlatSpec.Bytes) (a : Nat) (_ : PUnit) :
    Model (ForInStep PUnit) := do
  Algebra.assign i (j+a) (.literal (low 8 (bs.drop (8*a))))
  return .yield PUnit.unit

def fixes (i j m : Nat) (bs : FlatSpec.Bytes) : Flow Unit := do
  forIn (List.range' 0 m) PUnit.unit (pattern i j bs)

theorem fixes_eq (i j m : Nat) (bs : FlatSpec.Bytes) :
    Algebra.fix i j m bs = (do
      forIn (List.range' 0 m) PUnit.unit (assigns i j bs)) := by
  simp only [Algebra.fix,_root_.Std.Legacy.Range.forIn_eq_forIn_range',
    _root_.Std.Legacy.Range.size,Nat.sub_zero,Nat.add_one_sub_one,Nat.div_one]
  rfl

theorem assigns_ok {k : Key} {n : Nat} (i j m from' : Nat) (bs : FlatSpec.Bytes)
    (hi : i < 561) (hj : j+from'+m ≤ 18) :
    Align (forIn (List.range' from' m) PUnit.unit (pattern i j bs))
      (forIn (List.range' from' m) PUnit.unit (assigns i j bs)) k k n n (fun _ => True) := by
  induction m generalizing from' with
  | zero =>
    rw [List.range'_zero,List.forIn_nil,List.forIn_nil]
    exact unit _ trivial
  | succ m ih =>
    rw [List.range'_succ]
    apply seq_yield (l := k) (u := n) (p := fun _ => True)
    · unfold pattern assigns
      apply seq (fixWord_ok _ _ _ hi (by omega) (low_bound _))
      intro a _
      exact unit _ ⟨_,rfl,trivial⟩
    · rintro ⟨⟩ _
      exact ih (from'+1) (by omega)

theorem fixes_ok {k : Key} {n : Nat} (i j m : Nat) (bs : FlatSpec.Bytes)
    (hi : i < 561) (hj : j+m ≤ 18) :
    Align (fixes i j m bs) (Algebra.fix i j m bs) k k n n (fun _ => True) := by
  rw [fixes,fixes_eq]
  exact assigns_ok i j m 0 bs hi (by omega)
end
end NativePlan
