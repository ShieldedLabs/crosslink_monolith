module
public import VerifyTape.Controller
@[expose] public section
namespace RustPackTape
open Aeneas Aeneas.Std Result WP FlatProtocol FlatProtocol.Algebra
noncomputable section

theorem zip_weights (xs q : Point) (start count : Nat) (room : xs.length ≤ count) :
    List.zipWith mul xs ((List.range' start count).map (atIndex q)) =
      (xs.zipIdx start).map (fun x => mul x.1 (atIndex q x.2)) := by
  induction xs generalizing start count with
  | nil => rfl
  | cons x tail ih =>
    cases count with
    | zero => simp at room
    | succ count =>
      simp only [List.range'_succ,List.map_cons,List.zipWith_cons_cons,List.zipIdx_cons]
      rw [ih (start+1) count (by simpa using room)]

theorem dot_mle (xs q : Point) (n : Nat) (room : xs.length ≤ n) :
    dot xs ((List.range n).map (atIndex q)) = mle xs q := by
  rw [dot,List.range_eq_range',zip_weights xs q 0 n room]
  rfl

theorem fixed_coefficients {α : Type} (layout : ops.HashLayout α) (ctx : α)
    (opening : ops.BlakeOpening) (groups block height : Usize)
    (groupCount : layout.groups ctx = ok groups) (blockSize : layout.block_log ctx = ok block)
    (highLog : layout.high_log ctx = ok height)
    (size : RustCoefficientInput.Geometry opening.point.val.length groups block height) :
    spec (ops.coefficients layout ctx opening) fun (low,coeff) =>
      let p := opening.point.val.map wordValue
      low.val.map RustPackDot.value = p.take 6 ++ (p.drop 8).take block.val ∧
      coeff.val.map RustPackDot.value = Compact.Packing.coefficients groups.val block.val height.val p := by
  exact RustCoefficientInput.coefficients_exact (layoutOf layout) checkedFn ctx
    ⟨opening.point,opening.slices⟩ () groups block height groupCount blockSize highLog
    (fun p width => RustEqChecked.checked p width) size

end
end RustPackTape
