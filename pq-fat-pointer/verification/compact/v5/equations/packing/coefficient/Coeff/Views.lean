module
public import Coeff.Funs
@[expose] public section
namespace RustCoefficientInput
open Aeneas Aeneas.Std Result WP FlatProtocol ScalarBridge
open RustPackCoeff (value)
noncomputable section

abbrev F := ops.F192
abbrev V := alloc.vec.Vec F

local instance : Inhabited F := ⟨⟨0#u64,0#u64,0#u64⟩⟩

theorem convert_loop (input : alloc.vec.Vec ops.E) (acc : V) (i : Usize) (left : Nat)
    (remaining : i.val + left = input.val.length) (room : acc.val.length + left ≤ Usize.max) :
    spec (coefficients_loop input acc i) fun out =>
      out.val = acc.val ++ (input.val.drop i.val).map fromWords := by
  induction left generalizing acc i with
  | zero =>
    have stop : ¬ i < input.len := by change ¬ i.val < input.len.val; scalar_tac
    have donei : i.val = input.val.length := by omega
    rw [coefficients_loop.eq_def,ite_eq_right stop]
    simp [spec_ok, donei]
  | succ left ih =>
    have hi : i.val < input.val.length := by omega
    have go : i < input.len := by change i.val < input.len.val; scalar_tac
    rw [coefficients_loop.eq_def,ite_eq_left go]
    apply spec_bind (alloc.vec.Vec.index_usize_spec input i hi)
    intro x hx
    simp only [ops.from_scalar,bind_ok]
    apply spec_bind (alloc.vec.Vec.push_spec acc (fromWords x) (by omega))
    intro extended he
    apply spec_bind (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    intro j hj
    change j.val = i.val+1 at hj
    apply spec_mono (ih extended j (by omega) (by simp [he]; omega))
    intro out hout
    rw [hout,he,hj,List.drop_eq_getElem_cons hi, List.map_cons, ← hx, List.append_assoc]
    rfl

theorem extend_exact (low : V) (tail : Slice F) (room : low.val.length + tail.val.length ≤ Usize.max) :
    spec (alloc.vec.Vec.extend_from_slice ops.F192.Insts.CoreCloneClone low tail) fun out =>
      out.val = low.val ++ tail.val := by
  unfold alloc.vec.Vec.extend_from_slice
  have appendFits : low.length + tail.length ≤ Usize.max := room
  rw [dite_eq_left appendFits]
  apply spec_bind (List.clone_spec (clone := ops.F192.Insts.CoreCloneClone.clone) (l := tail.val)
    (fun _ _ => rfl))
  intro cloned hc
  simp [spec_ok, alloc.vec.Vec.from_val, hc]

theorem weight_scalar (words : List F) (p : Algebra.Point) (ys : List F)
    (input : words.map value = p) (computed : ys.map RustWide.toE = weights (words.map RustWide.toE))
    (i : Nat) (hi : i < ys.length) :
    value ys[i]! = Algebra.atIndex p i := by
  have size : i < (weights (words.map RustWide.toE)).length := by
    rw [← computed,List.length_map]
    exact hi
  rw [getElem!_pos ys i hi]
  have same : RustWide.toE ys[i] = (weights (words.map RustWide.toE))[i] := by
    calc
      _ = (ys.map RustWide.toE)[i]'(by simpa using hi) := (List.getElem_map ..).symm
      _ = _ := List.getElem_of_eq computed _
  unfold value
  rw [same,weights_correct _ i size,List.map_map]
  change Algebra.eq (words.map value) _ = _
  rw [input]
  have len : words.length = p.length := by simpa only [List.length_map] using congrArg List.length input
  simp [Algebra.atIndex, len]

end
end RustCoefficientInput
