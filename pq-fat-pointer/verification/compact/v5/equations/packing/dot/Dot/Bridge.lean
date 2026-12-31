module
public import Dot.Funs
@[expose] public section
namespace RustPackDot
open Aeneas Aeneas.Std Aeneas.Std.WP Result
open FlatProtocol ScalarBridge

def value (x : ops.F192) : Scalar := scalar (RustWide.toE x)

theorem dot_loop {A G : Type} (closure : core.ops.function.Fn G A ops.F192)
    (decode : A → ops.F192) (read : G) (law : ∀ a, closure.call read a = ok (decode a))
    (w : Slice ops.F192) (v : Slice A) (acc : ops.F192) (i : Usize) (n : Nat)
    (remaining : i.val + n = min w.val.length v.val.length) :
    spec (packed_dot_loop closure w v read acc i) fun out =>
      value out = (List.zipWith Algebra.mul ((w.val.drop i.val).map value)
        ((v.val.drop i.val).map fun a => value (decode a))).foldl (· ^^^ ·) (value acc) := by
  induction n generalizing i acc with
  | zero =>
    rw [packed_dot_loop.eq_def]
    by_cases left : w.val.length ≤ v.val.length
    · have endw : i.val = w.val.length := by simp [Nat.min_eq_left left] at remaining; exact remaining
      have stop : ¬ i < w.len := by
        change ¬ i.val < w.len.val
        scalar_tac
      simp [stop, endw, spec_ok]
    · have right : v.val.length ≤ w.val.length := by omega
      have endv : i.val = v.val.length := by simp [Nat.min_eq_right right] at remaining; exact remaining
      have stop : ¬ i < v.len := by
        change ¬ i.val < v.len.val
        scalar_tac
      by_cases other : i < w.len <;> simp [other, stop, endv, spec_ok]
  | succ n ih =>
    rw [packed_dot_loop.eq_def]
    have wi : i.val < w.val.length := by omega
    have vi : i.val < v.val.length := by omega
    have goW : i < w.len := by
      change i.val < w.len.val
      scalar_tac
    have goV : i < v.len := by
      change i.val < v.len.val
      scalar_tac
    rw [ite_eq_left goW, ite_eq_left goV]
    apply spec_bind (Slice.index_usize_spec w i wi)
    intro x hx
    apply spec_bind (Slice.index_usize_spec v i vi)
    intro y hy
    rw [law, bind_ok]
    obtain ⟨product, hm, hp⟩ := RustWide.mul_correct x (decode y)
    obtain ⟨sum, ha, hs⟩ := RustWide.add_correct acc product
    simp only [ops.F192.Insts.CoreOpsArithMulF192F192.mul, ops.F192.Insts.CoreOpsArithAddAssignF192.add_assign,
      hm, ha, bind_ok]
    apply spec_bind (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    intro j hj
    change j.val = i.val + 1 at hj
    apply spec_mono (ih sum j (by omega))
    intro out ho
    rw [ho, List.drop_eq_getElem_cons wi, List.drop_eq_getElem_cons vi]
    simp only [List.map_cons, List.zipWith_cons_cons, List.foldl_cons, hj, ← hx, ← hy,
      value, hs, hp]

theorem packed_dot_exact {A G : Type} (closure : core.ops.function.Fn G A ops.F192)
    (decode : A → ops.F192) (read : G) (law : ∀ a, closure.call read a = ok (decode a))
    (w : Slice ops.F192) (v : Slice A) :
    spec (packed_dot closure w v read) fun out =>
      value out = Algebra.dot (w.val.map value) (v.val.map fun a => value (decode a)) := by
  unfold packed_dot ops.F192.ZERO
  rw [bind_ok]
  apply spec_mono (dot_loop closure decode read law w v _ 0#usize
     (min w.val.length v.val.length) (by simp))
  intro out h
  have zero : value ⟨0#u64, 0#u64, 0#u64⟩ = 0 := rfl
  simpa [Algebra.dot, Algebra.sum, zero] using h

end RustPackDot
