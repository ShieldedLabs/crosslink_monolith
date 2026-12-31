module
public import Ring.Polynomial
public import Ring.Generator
@[expose] public section
namespace RustRing
open Aeneas Aeneas.Std Aeneas.Std.WP Result ScalarBridge Compact.Ring
noncomputable section

theorem images_loop (s g : Slice E) (images : alloc.vec.Vec E)
    (count : Nat) (h : images.val.length + count = s.val.length) :
    spec (ring_target_loop0 s g images) fun rows =>
      rows.val = images.val ++ (s.val.drop images.val.length).map (fun e => psiFold zero e g.val) := by
  induction count generalizing images with
  | zero =>
    have stop : ¬ (alloc.vec.Vec.len images < s.len) := by
      change ¬ (alloc.vec.Vec.len images).val < s.len.val
      scalar_tac
    rw [ring_target_loop0.eq_def]
    have empty : s.val.drop images.val.length = [] := by apply List.drop_eq_nil_of_le; omega
    simp [stop, spec_ok, empty]
  | succ n ih =>
    rw [ring_target_loop0.eq_def]
    have more : alloc.vec.Vec.len images < s.len := by
      change (alloc.vec.Vec.len images).val < s.len.val
      scalar_tac
    rw [ite_eq_left more]
    have index : (alloc.vec.Vec.len images).val < s.val.length := by scalar_tac
    apply spec_bind (Slice.index_usize_spec s (alloc.vec.Vec.len images) index)
    intro e he
    apply spec_bind (psi e g)
    intro value hv
    apply spec_bind (alloc.vec.Vec.push_spec images value (by scalar_tac))
    intro out hout
    have len : out.val.length = images.val.length + 1 := by simp [hout]
    apply spec_mono (ih out (by omega))
    intro rows hrows
    have fits : images.val.length < s.val.length := by omega
    rw [hrows, len, hout, List.drop_eq_getElem_cons fits, List.map_cons, List.append_assoc]
    simp only [hv, he, alloc.vec.Vec.len_val, List.singleton_append]

def targetFold (images : List E) : List E → E → E → E
  | [], _, acc => acc
  | x :: xs, z, acc =>
    let p := xs.length
    let next := frob 8 z
    targetFold images xs next
      (plus acc (times x (frob (8*p) (hornerWith next zero images))))

theorem target_loop (f : Slice E) (images : alloc.vec.Vec E)
    (acc z : E) (p : Usize) (limit : p.val ≤ f.val.length) (small : 8 * p.val ≤ Usize.max) :
    spec (ring_target_loop1 f images acc z p) fun out =>
      out = targetFold images.val (f.val.take p.val).reverse z acc := by
  generalize hcount : p.val = n
  induction n generalizing p acc z with
  | zero =>
    have eq : p = 0#usize := UScalar.eq_of_val_eq hcount
    subst p
    rw [ring_target_loop1.eq_def]
    simp [spec_ok, targetFold]
  | succ n ih =>
    have nz : p ≠ 0#usize := by
      intro h
      rw [h] at hcount
      contradiction
    rw [ring_target_loop1.eq_def]
    have test : (p != 0#usize) = true := by simp [nz]
    simp only [test, ite_true]
    have pos : (1#usize).val ≤ p.val := by scalar_tac
    apply spec_bind (Usize.sub_spec (x := p) (y := 1#usize) pos)
    intro k hk
    have k_eq : k.val = n := by scalar_tac
    have bound : k.val < f.val.length := by omega
    apply spec_bind (frob8 z 1#usize (by scalar_tac))
    intro next hn
    apply spec_bind (Slice.index_usize_spec f k bound)
    intro r hr
    apply spec_bind (horner_ok (alloc.vec.Vec.deref images) next)
    intro u hu
    apply spec_bind (frob8 u k (by omega))
    intro power hp
    simp only [mul_model, field.E.Insts.CoreOpsArithAddAssignE.add_assign,
      add_model, bind_ok]
    apply spec_mono (ih _ next _ bound.le (by omega) k_eq)
    intro out h
    rw [h, ← k_eq, ← List.take_concat_get bound]
    simp only [List.concat_eq_append, List.reverse_append, List.reverse_singleton,
      List.singleton_append, targetFold, List.length_reverse, List.length_take,
      Nat.min_eq_left bound.le, hr, hp, hu, hn, alloc.vec.Vec.deref, Slice.from_val]
    rfl

theorem target (s f g : Slice E) (fit : 8 ≤ f.val.length) :
    spec (ring_target s f g) fun out =>
      out = targetFold (s.val.map (fun e => psiFold zero e g.val)) (f.val.take 8).reverse gen zero := by
  unfold ring_target
  have empty : (alloc.vec.Vec.with_capacity E s.len).val = [] := rfl
  apply spec_bind (images_loop s g _ s.val.length (by simp [empty]))
  intro rows hrows
  simp only [field.E.ZERO, field.E.GEN, bind_ok]
  unfold RING_MAP_WIDTH
  apply spec_mono (target_loop f rows zero gen 8#usize fit (by scalar_tac))
  intro out h
  simpa [hrows, empty] using h

end
end RustRing
