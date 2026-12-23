module
public import Points.Claims
public import VerifyTape.Weights
@[expose] public section
namespace RustPackPoints
open Aeneas Aeneas.Std WP Result FlatProtocol
open FlatProtocol.Algebra (Point mul dot mle atIndex)
open RustPackDot (value)
noncomputable section

theorem dot_comm (xs ys : Point)
    (boundedX : ∀ x ∈ xs, x < 2^192) (boundedY : ∀ y ∈ ys, y < 2^192) :
    dot xs ys = dot ys xs := by
  have lists : List.zipWith mul xs ys = List.zipWith mul ys xs := by
    induction xs generalizing ys with
    | nil => simp
    | cons x xs ih =>
      cases ys with
      | nil => simp
      | cons y ys =>
        simp only [List.zipWith_cons_cons]
        rw [ScalarBridge.mul_comm_bounded _ _ (boundedX x (by simp)) (boundedY y (by simp))]
        rw [ih ys (fun a ha => boundedX a (List.mem_cons_of_mem _ ha))
          (fun b hb => boundedY b (List.mem_cons_of_mem _ hb))]
  simp only [dot,lists]

theorem packed_claim {α : Type} (layout : ops.HashLayout α)
    (weights : Slice ops.F192) (values : Slice ops.E) (q : Point)
    (geometry : values.val.length ≤ weights.val.length)
    (weightsEq : weights.val.map value =
      (List.range weights.val.length).map (atIndex q)) :
    spec (ops.packed_dot
      (verify_points.closure.Insts.CoreOpsFunctionFnTupleShared0EF192 layout) weights values ()) fun s =>
      value s = mle (values.val.map wordValue) q := by
  apply spec_mono (RustPackDot.packed_dot_exact
    (verify_points.closure.Insts.CoreOpsFunctionFnTupleShared0EF192 layout)
    fromWords () (fun _ => rfl) weights values)
  intro sum hs
  change value sum = dot (weights.val.map value) (values.val.map wordValue) at hs
  rw [hs,dot_comm,weightsEq,RustPackTape.dot_mle]
  · simpa only [List.length_map] using geometry
  · intro x hx
    obtain ⟨y,_,rfl⟩ := List.mem_map.mp hx
    exact ScalarBridge.scalar_lt _
  · intro y hy
    obtain ⟨x,_,rfl⟩ := List.mem_map.mp hy
    exact ScalarBridge.scalar_lt _

end
end RustPackPoints
