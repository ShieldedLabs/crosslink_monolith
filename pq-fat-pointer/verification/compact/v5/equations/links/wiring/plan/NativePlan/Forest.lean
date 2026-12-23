module
public import NativePlan.Fors
@[expose] public section
namespace NativePlan
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 400000

theorem root_ok {k : Key} {key : FlatSpec.Bytes} {n : Nat}
    (hk : matchesKey k key) (hn : n+12 ≤ 561)
    (packed ht t : Nat) (roots : Nodes) (hh : ht < 2^30) (htree : t < 16)
    (h : ChainStep.valid roots) :
    Align (root packed ht t roots) (fors key packed ht t roots)
      k k n (n+12) (fun z => ∃ ys, z = .yield ys ∧
        ChainStep.valid ys ∧ ys.length = roots.length+1) := by
  have hi := Nat.mod_lt (packed >>> (11*t)) (by decide : 0 < 2048)
  obtain ⟨a,ha⟩ := leaf_address ht t _ hh htree hi
  obtain ⟨u,hu,ub⟩ := PathStep.fors_base ht t hh htree
  simp only [root,fors,a,u]
  apply seq (call_ok hk (by omega : n < 561) _ 16 ha (by decide))
  intro ix he;subst ix
  apply seq (path_ok hk (by omega : n+1+11 ≤ 561) n _ _ (by omega) hi ub hu)
  intro v hv
  apply unit
  refine ⟨_,rfl,?_,rfl⟩
  intro x hx
  rcases List.mem_cons.mp hx with rfl|hx
  · rintro _ he;cases he;exact hv
  · exact h x hx

theorem forest_ok {k : Key} {key : FlatSpec.Bytes} {n : Nat}
    (hk : matchesKey k key) (m : Nat) (hn : n+m*12 ≤ 561)
    (packed ht t : Nat) (roots : Nodes) (hh : ht < 2^30) (htree : t+m ≤ 16)
    (h : ChainStep.valid roots) :
    Align (forIn (List.range' t m) roots (root packed ht))
      (forIn (List.range' t m) roots (fors key packed ht))
      k k n (n+m*12) (fun ys => ChainStep.valid ys ∧ ys.length = roots.length+m) := by
  induction m generalizing n t roots with
  | zero =>
    rw [List.range'_zero,List.forIn_nil,List.forIn_nil]
    exact unit _ ⟨h,rfl⟩
  | succ m ih =>
    rw [List.range'_succ]
    apply seq_yield _ _ (root_ok hk (by omega : n+12 ≤ 561) packed ht t roots hh (by omega) h)
    rintro ys ⟨hy,ly⟩
    rw [show n+(m+1)*12 = n+12+m*12 by omega,show roots.length+(m+1) = ys.length+m by omega]
    exact ih (by omega) (t+1) ys (by omega) hy

def forest (packed ht : Nat) : Flow Nodes :=
  forIn (List.range' 0 16) [] (root packed ht)

theorem roots_ok {k : Key} {key : FlatSpec.Bytes}
    (hk : matchesKey k key) (packed ht : Nat) (hh : ht < 2^30) :
    Align (forest packed ht) (forIn [:16] [] (fors key packed ht))
      k k 4 196 (fun ys => ChainStep.valid ys ∧ ys.length = 16) := by
  rw [_root_.Std.Legacy.Range.forIn_eq_forIn_range']
  exact forest_ok hk 16 (by decide : 4+16*12 ≤ 561) packed ht 0 [] hh
    (by decide) (by simp [ChainStep.valid])
end
end NativePlan
