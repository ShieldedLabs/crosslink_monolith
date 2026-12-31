module
public import WordDigits.Binomial
@[expose] public section
namespace WordDigits
open Aeneas Aeneas.Std Result ScalarBridge RustEval FatPointer.Wots
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

abbrev Slots := ChainStep.Digits
def data := ChainStep.digits
def mask (d x : Nat) := if x < d then x else 4
def live (d : Nat) (xs : List Nat) := xs.filter (fun x => decide (d ≤ x))

theorem stable_mask (d : Nat) (xs : List Nat) (h : ∀ x ∈ live d xs, d < x) :
    xs.map (mask (d+1)) = xs.map (mask d) := by
  apply List.map_congr_left
  intro x hx
  have ne : x ≠ d := by
    intro e;subst x
    exact (h d (by simp [live,hx])).false
  unfold mask
  split <;> split <;> omega

theorem view (d x : Nat) (xs tail : List Nat) :
    ((x::xs).map (mask d)).reverse ++ tail = (xs.map (mask d)).reverse ++ mask d x :: tail := by
  simp

theorem slot (a : Slots) (j : Idx) (front tail : List Nat) (x : Nat)
    (hj : j.val = front.length) (h : data a = front ++ x::tail) :
    ∃ v, Std.Array.index_usize a j = ok v ∧ v.val = x ∧
      ∀ w, ∃ b, Std.Array.update a j w = ok b ∧ data b = front ++ w.val::tail := by
  have len : (data a).length = 64 := ChainStep.length _
  rw [h,List.length_append,List.length_cons] at len
  have hi : j.val < 64 := by omega
  have hi' : j.val < a.val.length := by rw [a.property];exact hi
  obtain ⟨v,hv,rfl⟩ := RustYmm.of_spec (Std.Array.index_usize_spec a j hi')
  refine ⟨_,hv,?_,?_⟩
  · have e : (data a)[j.val]? = some x := by
      rw [h,List.getElem?_append,ite_eq_right (by omega),hj,Nat.sub_self];rfl
    rw [data,ChainStep.digits,List.getElem?_map,List.getElem?_eq_getElem hi'] at e
    exact Option.some.inj e
  · intro w
    refine ⟨_,indexed a j w hi,?_⟩
    rw [data,ChainStep.digits,put,Std.Array.from_val,List.map_set]
    unfold data ChainStep.digits at h
    rw [h]
    change (front ++ x::tail).set j.val w.val = _
    rw [List.set_append_right _ _ (by omega),hj,Nat.sub_self];rfl

theorem use_table (n k : Idx) (hn : n.val < 64) (hk : k.val < 24) :
    ∃ t a z, BINOMIAL = ok t ∧ Std.Array.index_usize t n = ok a ∧
      Std.Array.index_usize a k = ok z ∧ z.val = n.val.choose k.val := by
  obtain ⟨t,ht,h⟩ := table_correct
  exact ⟨t,_,_,ht,ix t n hn,ix (RustEval.get t ⟨n.val,hn⟩) k hk,h ⟨_,hn⟩ ⟨_,hk⟩ (Or.inl hn)⟩
end
end WordDigits
