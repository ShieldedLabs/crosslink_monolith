module
public import Ring.Mapped
@[expose] public section
namespace RustRing
open Aeneas Aeneas.Std Aeneas.Std.WP Result ScalarBridge Compact.Ring
noncomputable section

def coefficientRows : List E → List E → List E
  | [], _ => []
  | f :: fs, powers => powers.map (times f) ++ coefficientRows fs (powers.map (frob 8))

theorem coefficients_outer (f : Slice E) (v powers : alloc.vec.Vec E) (p : Usize)
    (n : Nat) (size : p.val + n = f.val.length)
    (space : v.val.length + n * powers.val.length ≤ Usize.max) :
    spec (ring_coefficients_loop0 f v powers p) fun out =>
      out.val = v.val ++ coefficientRows (f.val.drop p.val) powers.val := by
  induction n generalizing v powers p with
  | zero =>
    have stop : ¬ p < f.len := by
      change ¬ p.val < f.len.val
      scalar_tac
    have empty : f.val.drop p.val = [] := by apply List.drop_eq_nil_of_le; omega
    rw [ring_coefficients_loop0.eq_def]
    simp [stop, spec_ok, empty, coefficientRows]
  | succ n ih =>
    have go : p < f.len := by
      change p.val < f.len.val
      scalar_tac
    rw [ring_coefficients_loop0.eq_def, ite_eq_left go]
    have route : p.val < f.val.length := by omega
    have room : v.val.length + powers.val.length ≤ Usize.max := by
      rw [Nat.succ_mul] at space
      omega
    apply spec_bind (coefficients_inner f v powers p 0#usize route powers.val.length (by simp) room)
    rintro ⟨built,powers'⟩ ⟨hpre,hp⟩
    apply spec_bind (Usize.add_spec (x := p) (y := 1#usize) (by scalar_tac))
    intro i hi
    change i.val = p.val + 1 at hi
    simp only [show (0#usize : Usize).val = 0 by rfl, List.take_zero, List.drop_zero, List.nil_append] at hpre hp
    have next : i.val + n = f.val.length := by omega
    have room' : built.val.length + n * powers'.val.length ≤ Usize.max := by
      simp only [hpre, hp, List.length_append, List.length_map]
      rw [Nat.succ_mul] at space
      omega
    apply spec_mono (ih _ _ i next room')
    intro out hout
    rw [hout, hpre, hp, hi, List.drop_eq_getElem_cons route, coefficientRows, List.append_assoc]

theorem coefficients (f g : Slice E) (space : f.val.length * g.val.length ≤ Usize.max) :
    spec (ring_coefficients f g) fun out => out.val = coefficientRows f.val g.val := by
  unfold ring_coefficients
  apply spec_bind (alloc.slice.Slice.to_vec_spec field.E.Insts.CoreCloneClone g (by
    intro x _; rfl))
  intro powers hp
  have h : powers.val = g.val := by exact congrArg Slice.val hp.symm
  have empty : (alloc.vec.Vec.with_capacity E K_BITS).val = [] := rfl
  apply spec_mono (coefficients_outer f _ powers 0#usize f.val.length (by simp) (by
    simpa [empty, h] using space))
  intro out hout
  simpa [empty, h] using hout

end
end RustRing
