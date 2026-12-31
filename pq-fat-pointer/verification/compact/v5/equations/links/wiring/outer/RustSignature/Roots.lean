module
public import RustSignature.Address
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 700000


abbrev Roots := Vec 16#usize (Option Idx)
def seen (roots : Roots) (n : Nat) : PlanCost.Nodes :=
  (roots.val.take n).reverse.map (Option.map fun i => i.val)

theorem update (roots : Roots) (t x : Idx) (h : t.val < 16) :
    ∃ u, Std.Array.update roots t (some x) = ok u ∧
      seen u (t.val+1) = some x.val :: seen roots t.val := by
  have small : t.val < roots.val.length := by rw [roots.property];exact h
  obtain ⟨u,hu,rfl⟩ := RustYmm.of_spec (Std.Array.update_spec roots t (some x) small)
  refine ⟨_,hu,?_⟩
  rw [seen,seen,Std.Array.set_val_eq,List.take_add_one,List.take_set_of_le (le_refl _),
    List.getElem?_set_self small]
  simp

theorem full (roots : Roots) :
    NativePlan.buffer (seen roots 16).reverse = Std.Array.to_slice roots := by
  have len : roots.val.length = 16 := roots.property
  have eq : (seen roots 16).reverse = roots.val.map (Option.map fun i => i.val) := by
    rw [seen,List.take_of_length_le (le_of_eq len),←List.map_reverse,List.reverse_reverse]
  rw [eq,NativePlan.buffer,dite_eq_left (by rw [List.length_map,len])]
  apply Std.Slice.ext
  rw [Std.Slice.from_val,Std.Array.val_to_slice,List.map_map]
  refine (List.map_congr_left (g := id) ?_).trans (by simp)
  intro x _
  cases x with
  | none => rfl
  | some i => simp only [Function.comp_apply,Option.map_some,idx_val,id_eq]

theorem crown (b : State) (roots : Roots) (ht : U64) {A : Type} (k : Nat → State → Result A) :
    exec (NativePlan.crown ht.val (seen roots 16)) b k =
      (do let z ← Builder.quad eval b (Std.Array.to_slice roots)
            (NativePlan.word (7 <<< 54 ||| ht.val <<< 4)) 2#u32
          k z.1.val z.2.1) := by
  simp only [exec,NativePlan.crown,StateT.run,full,Builder.quad,Std.bind_assoc,bind_ok]
  congr 1;funext z;rcases z with ⟨i,t,w⟩;erw [bind_ok];rfl

end
end RustSignature
