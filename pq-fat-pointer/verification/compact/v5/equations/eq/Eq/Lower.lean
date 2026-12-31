module
public import Eq.Double
@[expose] public section
namespace RustEqChecked
open Aeneas Aeneas.Std Result WP ScalarBridge
open RustWide (toE ofE)
noncomputable section

def mixed (orig : List F) (c : F) (i : Nat) :=
  ((orig.take i).map (low c) ++ orig.drop i) ++ orig.map (high c)

theorem set_mixed (orig : List F) (c : F) (i : Nat) (h : i < orig.length) :
    (mixed orig c i).set i (low c orig[i]) = mixed orig c (i+1) := by
  have first : ((orig.take i).map (low c)).length = i := by simp [Nat.min_eq_left h.le]
  have room : i < (((orig.take i).map (low c)) ++ orig.drop i).length := by
    simp
    omega
  unfold mixed
  rw [List.set_append_left _ _ room, List.set_append_right _ _ first.le, first, Nat.sub_self,
    List.drop_eq_getElem_cons h, List.set_cons_zero, endOf _ _ h, List.map_append,
    List.map_singleton]
  simp [List.append_assoc]

theorem lower_get (orig : List F) (c : F) (i : Nat) (h : i < orig.length)
    (bound : i < (mixed orig c i).length) :
    (mixed orig c i)[i] = orig[i] := by
  have first : ((orig.take i).map (low c)).length = i := by simp [Nat.min_eq_left h.le]
  have room : i < (((orig.take i).map (low c)) ++ orig.drop i).length := by
    simp
    omega
  calc
    _ = (((orig.take i).map (low c)) ++ orig.drop i)[i] :=
      List.getElem_append_left room
    _ = (orig.drop i)[i-((orig.take i).map (low c)).length]'(by
        rw [first, Nat.sub_self]; simp; omega) :=
      List.getElem_append_right first.le
    _ = orig[i] := by
      simp only [first, Nat.sub_self, List.getElem_drop, Nat.add_zero]

theorem upper_get (orig : List F) (c : F) (i : Nat) (h : i < orig.length)
    (bound : orig.length+i < (mixed orig c i).length) :
    (mixed orig c i)[orig.length+i] = high c orig[i] := by
  have size : ((orig.take i).map (low c) ++ orig.drop i).length = orig.length := by
    simp [Nat.min_eq_left h.le]
    omega
  calc
    _ = (orig.map (high c))[orig.length+i-(((orig.take i).map (low c)) ++ orig.drop i).length]'(by
      rw [size]; simpa using h) :=
      List.getElem_append_right (by rw [size]; omega)
    _ = high c orig[i] := by
      simp only [size, List.getElem_map, Nat.add_sub_cancel_left]

theorem low_loop (orig : List F) (weights : V) (challenge : F)
    (half i : Usize) (n : Nat) (size : half.val = orig.length)
    (remaining : i.val + n = orig.length) (room : orig.length*2 ≤ Usize.max)
    (current : weights.val = mixed orig challenge i.val) :
    spec (double_weights_loop1 weights half i) fun out =>
      out.val = orig.map (low challenge) ++ orig.map (high challenge) := by
  induction n generalizing weights i with
  | zero =>
    have stop : ¬ i < half := by change ¬ i.val < half.val; omega
    have donei : i.val = orig.length := by omega
    rw [double_weights_loop1.eq_def]
    simp [stop, spec_ok, current, donei, mixed]
  | succ n ih =>
    have h : i.val < orig.length := by omega
    have next : i < half := by change i.val < half.val; omega
    have length : weights.val.length = 2*orig.length := by
      simp [current, mixed, Nat.min_eq_left h.le]
      omega
    have inside : i.val < weights.val.length := by omega
    rw [double_weights_loop1.eq_def, ite_eq_left next]
    apply spec_bind (alloc.vec.Vec.index_usize_spec weights i inside)
    intro x hx
    have hx' : x = orig[i.val] := by
      rw [hx, List.getElem_of_eq current]
      exact lower_get orig challenge i.val h _
    apply spec_bind (Usize.add_spec (x := half) (y := i) (by omega))
    intro j hj
    change j.val = half.val + i.val at hj
    have insidej : j.val < weights.val.length := by omega
    apply spec_bind (alloc.vec.Vec.index_usize_spec weights j insidej)
    intro y hy
    have hy' : y = high challenge orig[i.val] := by
      rw [hy, List.getElem_of_eq current]
      have pick : orig.length + i.val < (mixed orig challenge i.val).length := by
        rw [← current, ← size, ← hj]
        exact insidej
      simpa only [← size, ← hj] using upper_get orig challenge i.val h pick
    have add : RustWide.add x y = ok (low challenge orig[i.val]) := by
      rw [RustWide.add_ok, hx', hy']
      rfl
    rw [ops.F192.Insts.CoreOpsArithAddF192F192.add, add, bind_ok]
    rw [alloc.vec.Vec.index_mut_slice_index]
    apply spec_bind (alloc.vec.Vec.index_mut_usize_spec weights i inside)
    rintro ⟨_,back⟩ ⟨_,hb⟩
    apply spec_bind (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    intro m hm
    change m.val = i.val + 1 at hm
    apply ih _ m (by omega)
    rw [hb, alloc.vec.Vec.set_val_eq, current, hm, set_mixed _ _ _ h]

theorem twice (weights : V) (challenge : F) (room : weights.val.length * 2 ≤ Usize.max) :
    spec (double_weights weights challenge) fun result =>
      result.val = weights.val.map (low challenge) ++ weights.val.map (high challenge) := by
  unfold double_weights
  apply spec_bind (high_loop weights.val weights challenge weights.len 0#usize weights.val.length
    (by simp) (by simp) room (by simp))
  intro upper hu
  exact low_loop weights.val upper challenge weights.len 0#usize weights.val.length
    (by simp) (by simp) room (by simpa [mixed] using hu)

end
end RustEqChecked
