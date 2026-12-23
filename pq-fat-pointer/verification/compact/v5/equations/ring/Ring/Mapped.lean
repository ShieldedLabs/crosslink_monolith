module
public import Ring.Basic
@[expose] public section
namespace RustRing
open Aeneas Aeneas.Std Aeneas.Std.WP Result ScalarBridge Compact.Ring
noncomputable section

theorem set_values (v : alloc.vec.Vec E) (i : Usize) (x : E) :
    (v.set i x).val = v.val.set i.val x := by
  rw [alloc.vec.Vec.set, alloc.vec.Vec.from]
  change (Slice.from (v.val.set i.val x) _).val = _
  rw [Slice.from_val]

theorem set_prefix (v : alloc.vec.Vec E) (i : Usize) (x : E)
    (fit : i.val < v.val.length) :
    (v.set i x).val.take (i.val + 1) = v.val.take i.val ++ [x] := by
  rw [set_values]
  rw [List.set_eq_take_append_cons_drop, ite_eq_left fit, ← List.singleton_append,
    ← List.append_assoc, List.take_left']
  simp [List.length_take, Nat.min_eq_left fit.le]

theorem set_suffix (v : alloc.vec.Vec E) (i : Usize) (x : E) :
    (v.set i x).val.drop (i.val + 1) = v.val.drop (i.val + 1) := by
  rw [set_values]
  rw [List.drop_set, ite_eq_left (by omega)]

theorem set_length (v : alloc.vec.Vec E) (i : Usize) (x : E) :
    (v.set i x).val.length = v.val.length := by rw [set_values, List.length_set]

theorem generic_index_mut (v : alloc.vec.Vec E) (i : Usize) (hi : i.val < v.val.length) :
    spec (alloc.vec.Vec.index_mut (core.slice.index.SliceIndexUsizeSlice E) v i) fun (x, put) =>
      x = v.val[i.val] ∧ ∀ a, (put a).val = v.val.set i.val a := by
  unfold alloc.vec.Vec.index_mut
  change spec (do
    let (x, back) ← Slice.index_mut_usize v.slice i
    ok (x, fun a : E => alloc.vec.Vec.mk (back a))) _
  apply spec_bind (Slice.index_mut_usize_spec v.slice i (by exact hi))
  rintro ⟨x,back⟩ ⟨hx,hb⟩
  subst back
  dsimp only
  apply (spec_ok (x, fun a : E => alloc.vec.Vec.mk (v.slice.set i a))).mpr
  refine ⟨hx, ?_⟩
  intro a
  have h : (v.slice.set i a).val = v.slice.val.set i.val a := by
    rw [Slice.set, Slice.setAtNat, Slice.from_val]
  exact h

theorem coefficients_inner (f : Slice E) (v powers : alloc.vec.Vec E) (p b : Usize)
    (fp : p.val < f.val.length) (n : Nat)
    (size : b.val + n = powers.val.length)
    (space : v.val.length + n ≤ Usize.max) :
    spec (ring_coefficients_loop0_loop0 f v powers p b) fun (out, next) =>
      out.val = v.val ++ (powers.val.drop b.val).map (times f.val[p.val]) ∧
      next.val = powers.val.take b.val ++ (powers.val.drop b.val).map (frob 8) := by
  induction n generalizing v powers b with
  | zero =>
    have stop : ¬ (b < powers.len) := by
      change ¬ b.val < (alloc.vec.Vec.len powers).val
      scalar_tac
    have s : b.val = powers.val.length := by omega
    rw [ring_coefficients_loop0_loop0.eq_def]
    simp [stop, spec_ok, s]
  | succ n ih =>
    have go : b < powers.len := by
      change b.val < (alloc.vec.Vec.len powers).val
      scalar_tac
    rw [ring_coefficients_loop0_loop0.eq_def, ite_eq_left go]
    apply spec_bind (Slice.index_usize_spec f p fp)
    intro fc hfc
    have bound : b.val < powers.val.length := by omega
    apply spec_bind (alloc.vec.Vec.index_usize_spec powers b bound)
    intro pc hpc
    simp only [mul_model, bind_ok]
    apply spec_bind (alloc.vec.Vec.push_spec v (times fc pc) (by omega))
    intro added ha
    apply spec_bind (frob8 pc 1#usize (by scalar_tac))
    intro power hpow
    apply spec_bind (generic_index_mut powers b bound)
    rintro ⟨original, put⟩ ⟨_, hput⟩
    have put_val : (put power).val = (powers.set b power).val :=
      (hput _).trans (set_values _ _ _).symm
    apply spec_bind (Usize.add_spec (x := b) (y := 1#usize) (by scalar_tac))
    intro i hi
    change i.val = b.val + 1 at hi
    have count : i.val + n = (put power).val.length := by rw [hi, put_val, set_length]; omega
    have chosen : added.val.length + n ≤ Usize.max := by simp [ha]; omega
    apply spec_mono (ih _ _ i count chosen)
    rintro ⟨out, next⟩ ⟨ho, hn⟩
    simp only [put_val, hi, set_prefix powers b power bound, set_suffix, ha, List.append_assoc] at ho hn
    nth_rw 1 [List.drop_eq_getElem_cons bound]
    refine ⟨?_,?_⟩
    · simp only [ho, hfc, hpc, List.map_cons, List.singleton_append]
    · rw [hn, List.drop_eq_getElem_cons bound]
      simp only [hpow, List.map_cons, List.singleton_append, hpc]
      rfl

end
end RustRing
