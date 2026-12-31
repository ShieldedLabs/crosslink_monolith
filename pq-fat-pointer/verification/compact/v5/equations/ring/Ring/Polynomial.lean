module
public import Ring.Basic
@[expose] public section
namespace RustRing
open Aeneas Aeneas.Std Aeneas.Std.WP Result ScalarBridge Compact.Ring
noncomputable section

def psiFold (acc power : E) (xs : List E) : E :=
  (xs.foldl (fun (a,p) b => (plus a (times b p), times p p)) (acc,power)).1

theorem psi_loop (g : Slice E) (acc power : E) (i : Usize)
    (count : Nat) (fit : i.val + count = g.val.length) :
    spec (ring_psi_loop g acc power i) fun out =>
      out = psiFold acc power (g.val.drop i.val) := by
  induction count generalizing i acc power with
  | zero =>
    rw [ring_psi_loop.eq_def]
    have stop : ¬ i < g.len := by
      change ¬ i.val < g.len.val
      scalar_tac
    have empty : g.val.drop i.val = [] := by apply List.drop_eq_nil_of_le; omega
    simp [stop, spec_ok, psiFold, empty]
  | succ n ih =>
    rw [ring_psi_loop.eq_def]
    have more : i < g.len := by
      change i.val < g.len.val
      scalar_tac
    rw [ite_eq_left more]
    have lt : i.val < g.val.length := by omega
    apply spec_bind (Slice.index_usize_spec g i lt)
    intro c hc
    simp only [mul_model, field.E.Insts.CoreOpsArithAddAssignE.add_assign,
      add_model, square_model, bind_ok]
    apply spec_bind (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    intro j hj
    have next : j.val + n = g.val.length := by scalar_tac
    apply spec_mono (ih _ _ j next)
    intro out hout
    have shift : j.val = i.val + 1 := hj
    rw [List.drop_eq_getElem_cons lt, hout, hc, shift]
    rfl

theorem psi (x : E) (g : Slice E) :
    spec (ring_psi x g) fun y => y = psiFold zero x g.val := by
  unfold ring_psi field.E.ZERO
  rw [bind_ok]
  exact spec_mono (psi_loop g zero x 0#usize g.val.length (by simp)) (by simp)

def hornerWith (x acc : E) (cs : List E) : E :=
  cs.foldr (fun c a => plus (times a x) c) acc

theorem horner_loop (coeff : Slice E) (x acc : E) (i : Usize) (bound : i.val ≤ coeff.val.length) :
    spec (ring_horner_loop coeff x acc i) fun y =>
      y = hornerWith x acc (coeff.val.take i.val) := by
  generalize hn : i.val = count
  induction count generalizing i acc with
  | zero =>
    have z : i = 0#usize := UScalar.eq_of_val_eq hn
    subst i
    rw [ring_horner_loop.eq_def]
    simp [spec_ok, hornerWith]
  | succ n ih =>
    have nz : i ≠ 0#usize := by
      intro h
      rw [h] at hn
      contradiction
    have cond : (i != 0#usize) = true := by simp [nz]
    rw [ring_horner_loop.eq_def]
    simp only [cond, ite_true]
    have pos : (1#usize).val ≤ i.val := by scalar_tac
    apply spec_bind (Usize.sub_spec (x := i) (y := 1#usize) pos)
    intro j hj
    have hcount : j.val = n := by scalar_tac
    have fits : j.val < coeff.val.length := by omega
    simp only [mul_model, bind_ok]
    apply spec_bind (Slice.index_usize_spec coeff j fits)
    intro c hc
    simp only [add_model, bind_ok]
    apply spec_mono (ih _ j fits.le hcount)
    intro out hout
    rw [hout, ← hcount, ← List.take_concat_get fits]
    simp only [List.concat_eq_append, hornerWith, List.foldr_append, List.foldr_cons, List.foldr_nil, hc]

theorem horner_ok (coeff : Slice E) (point : E) :
    spec (ring_horner coeff point) fun y => y = hornerWith point zero coeff.val := by
  unfold ring_horner field.E.ZERO
  rw [bind_ok]
  apply spec_mono (horner_loop coeff point zero coeff.len (by simp))
  intro y hy
  simpa [Slice.len_val] using hy

theorem horner_ref (point : E) (cs : List E) :
    hornerWith point zero cs = horner cs point := by
  rw [horner, List.foldl_reverse, hornerWith]

end
end RustRing
