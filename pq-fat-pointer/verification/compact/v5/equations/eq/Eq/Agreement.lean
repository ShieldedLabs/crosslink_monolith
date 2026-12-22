module
public import Eq.Lower
@[expose] public section
namespace RustEqChecked
open Aeneas Aeneas.Std Result WP ScalarBridge FlatProtocol
open RustWide (toE ofE)
noncomputable section

theorem child_values (c : F) (xs : List F) :
    ((xs.map (low c) ++ xs.map (high c)).map toE) =
      doubleWeights (toE c) (xs.map toE) := by
  rw [double_tail]
  simp only [List.map_append,List.map_map,Function.comp_def,low,high]
  rfl

theorem table_loop (point : Slice F) (table : V) (i : Usize) (n : Nat)
    (remaining : i.val + n = point.val.length)
    (machine : 2^point.val.length ≤ Usize.max)
    (entries : table.val.map toE = weights ((point.val.take i.val).map toE)) :
    spec (eq_table_checked_loop point table i) fun out =>
      out.val.map toE = weights (point.val.map toE) := by
  induction n generalizing table i with
  | zero =>
    have stop : ¬ i < point.len := by
      change ¬ i.val < point.len.val
      rw [Slice.len_val]
      change ¬ i.val < point.val.length
      omega
    have donei : i.val = point.val.length := by omega
    rw [eq_table_checked_loop.eq_def, ite_eq_right stop]
    simp [spec_ok,entries,donei]
  | succ n ih =>
    have index : i.val < point.val.length := by omega
    have go : i < point.len := by change i.val < point.len.val; simpa using index
    have len : table.val.length = 2^i.val := by
      simpa [weights_length, Nat.min_eq_left index.le] using congrArg List.length entries
    have room : table.val.length * 2 ≤ Usize.max := by
      rw [len, ← Nat.pow_succ]
      exact le_trans (Nat.pow_le_pow_right (by decide) (by omega)) machine
    rw [eq_table_checked_loop.eq_def, ite_eq_left go]
    apply spec_bind (Slice.index_usize_spec point i index)
    intro x hx
    apply spec_bind (twice table x room)
    intro grown growth
    apply spec_bind (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    intro j hj
    change j.val = i.val+1 at hj
    apply ih _ j (by omega)
    rw [growth, child_values, entries, hj, endOf _ _ index,
      List.map_append, List.map_singleton, weights_snoc, hx]

theorem checked (point : Slice F) (width : point.val.length < System.Platform.numBits) :
    spec (eq_table_checked point) fun out =>
      out.val.map toE = weights (point.val.map toE) := by
  have count : point.len.val < System.Platform.numBits := by simpa using width
  unfold eq_table_checked
  apply spec_bind (Usize.ShiftLeft_spec 1#usize point.len count)
  intro capacity _
  simp only [ops.F192.ONE, bind_ok]
  let empty := alloc.vec.Vec.with_capacity F capacity
  have room : empty.val.length < Usize.max := by
    simp [empty, alloc.vec.Vec.with_capacity, alloc.vec.Vec.new]
    scalar_tac
  apply spec_bind (alloc.vec.Vec.push_spec empty (ofE one) room)
  intro table entry
  apply table_loop point table 0#usize point.val.length (by simp)
  · have h : 2^point.val.length < 2^System.Platform.numBits :=
      Nat.pow_lt_pow_right (by decide) width
    rw [Usize.max, Usize.numBits, UScalarTy.Usize_numBits_eq]
    change 2^point.val.length ≤ 2^System.Platform.numBits - 1
    exact Nat.le_sub_one_of_lt h
  · simp [entry,empty, alloc.vec.Vec.with_capacity, alloc.vec.Vec.new]
    rfl

end
end RustEqChecked
