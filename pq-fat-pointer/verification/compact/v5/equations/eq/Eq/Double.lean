module
public import Eq.Funs
@[expose] public section
namespace RustEqChecked
open Aeneas Aeneas.Std Result WP ScalarBridge
open RustWide (toE ofE)
noncomputable section

abbrev F := ops.F192
abbrev V := alloc.vec.Vec F

def high (c x : F) := ofE (times (toE x) (toE c))
def low (c x : F) := ofE (plus (toE x) (times (toE x) (toE c)))

theorem endOf (xs : List F) (i : Nat) (h : i < xs.length) :
    xs.take (i+1) = xs.take i ++ [xs[i]] := by
  simpa [List.concat_eq_append] using (List.take_concat_get h).symm

theorem high_loop (original : List F) (weights : V) (challenge : F)
    (half i : Usize) (n : Nat)
    (size : half.val = original.length)
    (remaining : i.val + n = original.length)
    (room : original.length * 2 ≤ Usize.max)
    (current : weights.val = original ++ (original.take i.val).map (high challenge)) :
    spec (double_weights_loop0 weights challenge half i) fun out =>
      out.val = original ++ original.map (high challenge) := by
  induction n generalizing weights i with
  | zero =>
    have stop : ¬ i < half := by change ¬ i.val < half.val; omega
    have donei : i.val = original.length := by omega
    rw [double_weights_loop0.eq_def]
    simp [stop, spec_ok, current, donei]
  | succ n ih =>
    have next : i < half := by change i.val < half.val; omega
    have atIndex : i.val < original.length := by omega
    have inside : i.val < weights.val.length := by simp [current]; omega
    rw [double_weights_loop0.eq_def, ite_eq_left next]
    apply spec_bind (alloc.vec.Vec.index_usize_spec weights i inside)
    intro x hx
    have entry : x = original[i.val] := by
      rw [hx]
      simp only [List.getElem_of_eq current]
      exact List.getElem_append_left atIndex
    rw [ops.F192.Insts.CoreOpsArithMulF192F192.mul, RustWide.times_ok, bind_ok]
    change spec (Aeneas.Std.bind (weights.push (high challenge x)) _) _
    have capacity : weights.val.length < Usize.max := by simp [current]; omega
    apply spec_bind (alloc.vec.Vec.push_spec weights _ capacity)
    intro new pushed
    apply spec_bind (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    intro j hj
    change j.val = i.val + 1 at hj
    apply ih new j (by omega)
    rw [pushed, current, hj, endOf _ _ atIndex, List.map_append, List.map_singleton, entry]
    simp [List.append_assoc]

end
end RustEqChecked
