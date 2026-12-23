module
public import VerifyTape.Funs
@[expose] public section
namespace RustPackTape
open Aeneas Aeneas.Std Aeneas.Std.WP Result
noncomputable section

set_option maxHeartbeats 800000

theorem output_loop (xs : Slice ops.F192) (out : alloc.vec.Vec ops.E) (i : Usize) (n : Nat)
    (remaining : i.val + n = xs.val.length) (room : out.val.length + n ≤ Usize.max) :
    spec (append_point_loop out xs i) fun result =>
      result.val = out.val ++ (xs.val.drop i.val).map toWords := by
  induction n generalizing out i with
  | zero =>
    rw [append_point_loop.eq_def]
    have stop : ¬ i < xs.len := by
      change ¬ i.val < xs.len.val
      scalar_tac
    have h : i.val = xs.val.length := by omega
    simp [stop, h, spec_ok]
  | succ n ih =>
    rw [append_point_loop.eq_def]
    have hi : i.val < xs.val.length := by omega
    have next : i < xs.len := by
      change i.val < xs.len.val
      scalar_tac
    rw [ite_eq_left next]
    apply spec_bind (Slice.index_usize_spec xs i hi)
    intro x hx
    simp only [ops.to_scalar, bind_ok]
    apply spec_bind (alloc.vec.Vec.push_spec out (toWords x) (by omega))
    intro more hm
    apply spec_bind (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    intro j hj
    change j.val = i.val + 1 at hj
    apply spec_mono (ih more j (by omega) (by simp [hm]; omega))
    intro final hfinal
    rw [hfinal, hm, List.drop_eq_getElem_cons hi, ← hx, List.map_cons, List.append_assoc]
    simp only [hj, List.singleton_append]

theorem output_exact (xs : Slice ops.F192) (out : alloc.vec.Vec ops.E)
    (room : out.val.length + xs.val.length ≤ Usize.max) :
    spec (append_point out xs) fun result => result.val = out.val ++ xs.val.map toWords := by
  simpa using output_loop xs out 0#usize xs.val.length (by simp) room

end
end RustPackTape
