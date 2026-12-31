module
public import Ring.MapLaw
@[expose] public section
namespace RustRing
open Aeneas Aeneas.Std Aeneas.Std.WP ScalarBridge Compact.Ring
open FlatProtocol FlatProtocol.Algebra
noncomputable section

def weights (f g : List Scalar) (n : Nat) : List Scalar :=
  (f.zipIdx n).flatMap fun (x,i) => g.map fun y => Algebra.mul x (Algebra.frob y (8*i))

theorem coefficients_scalar (f g : List E) (n : Nat) :
    (coefficientRows f (g.map (Compact.Ring.frob (8*n)))).map scalar =
      weights (f.map scalar) (g.map scalar) n := by
  induction f generalizing n with
  | nil => rfl
  | cons x xs ih =>
    simp only [coefficientRows, List.map_cons, List.map_append, weights, List.zipIdx_cons,
      List.flatMap_cons, List.map_map, Function.comp_def]
    have shift : (fun a => Compact.Ring.frob 8 (Compact.Ring.frob (8*n) a)) =
        Compact.Ring.frob (8*(n+1)) := by
      funext a
      rw [frob_comp, Nat.mul_succ]
    have rows := ih (n+1)
    unfold weights at rows
    simp only [List.map_map, Function.comp_def] at rows
    rw [shift, rows]
    simp only [times_scalar, scalar_frob]

private theorem map_zero_frob (xs : List E) : xs.map (Compact.Ring.frob 0) = xs := by
  induction xs with
  | nil => rfl
  | cons x xs ih => exact congrArg (List.cons x) ih

theorem coefficients_correct (f g : Slice E) (space : f.val.length * g.val.length ≤ Usize.max) :
    spec (ring_coefficients f g) fun out =>
      out.val.map scalar = weights (f.val.map scalar) (g.val.map scalar) 0 := by
  apply spec_mono (coefficients f g space)
  intro out h
  rw [h]
  simpa only [Nat.mul_zero, map_zero_frob] using coefficients_scalar f.val g.val 0

def image (cs : List Scalar) (x : Scalar) : Scalar :=
  Algebra.sum (cs.zipIdx.map fun (c,i) => Algebra.mul c (Algebra.frob x i))

theorem target_correct (s f g : Slice E) (outer : f.val.length = 8) (inner : g.val.length = 8) :
    spec (ring_target s f g) fun out =>
      scalar out = Algebra.poly ((s.val.map scalar).map (image (weights (f.val.map scalar) (g.val.map scalar) 0))) 2 := by
  apply spec_mono (expanded_target s f g outer)
  intro out h
  rw [h, horner_ref, horner_correct, gen_scalar]
  simp only [List.map_map, Function.comp_def]
  apply congrArg (fun xs => Algebra.poly xs 2)
  apply List.map_congr_left
  intro x _
  rw [← phi_coefficients _ _ _ inner]
  have hx := psi_scalar (coefficientRows f.val g.val) zero x 0
  change scalar (psiFold zero x (coefficientRows f.val g.val)) = _ at hx
  rw [hx, image, Algebra.sum, zero_scalar]
  have hcs : (coefficientRows f.val g.val).map scalar =
      weights (f.val.map scalar) (g.val.map scalar) 0 := by
    simpa only [Nat.mul_zero, map_zero_frob] using coefficients_scalar f.val g.val 0
  rw [← hcs, ← List.map_zipIdx, List.map_map]
  rfl

theorem basis_correct (r q c : Slice E) (shape : r.val.length = q.val.length) :
    spec (ring_weight r q c) fun out =>
      scalar out = Algebra.sum ((c.val.map scalar).zipIdx.map fun (k,i) =>
        Algebra.mul k (Algebra.eq ((r.val.map scalar).map (fun v => Algebra.frob v i)) (q.val.map scalar))) := by
  apply spec_mono (ring_basis r q c shape)
  intro out h
  rw [h]
  have hb := basis_scalar q.val c.val r.val zero 0
  rw [Algebra.sum, ← List.map_zipIdx, List.map_map]
  simpa only [map_zero_frob, zero_scalar, Function.comp_def, Prod.map, id_eq] using hb

end
end RustRing
