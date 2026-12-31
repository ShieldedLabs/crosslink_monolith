module
public import Batch.Bridge
@[expose] public section
namespace RustBatch
open Aeneas Aeneas.Std Aeneas.Std.WP Result ScalarBridge FlatProtocol
noncomputable section

private theorem prefix_members {A G : Type} (closure : core.ops.function.Fn G A E)
    (decode : A → E) (read : G) (a acc : E) (values : Slice A)
    (law : ∀ x ∈ values.val, closure.call read x = ok (decode x))
    (i : Usize) (bound : i.val ≤ values.val.length) :
    spec (batch_slice_loop closure a values read i acc) fun out =>
       out = collect a acc ((values.val.take i.val).map decode) := by
  generalize hn : i.val = n
  induction n generalizing acc i with
  | zero =>
    have iz : i = 0#usize := UScalar.eq_of_val_eq hn
    subst i
    rw [batch_slice_loop.eq_def]
    simp [spec_ok, collect]
  | succ n ih =>
    have nz : i ≠ 0#usize := by intro hz; rw [hz] at hn; contradiction
    have go : (i != 0#usize) = true := by simp [nz]
    rw [batch_slice_loop.eq_def]
    simp only [go, ite_true]
    apply spec_bind (Usize.sub_spec (x := i) (y := 1#usize) (by scalar_tac))
    intro j hj
    have size : j.val = n := by scalar_tac
    have index : j.val < values.val.length := by omega
    apply spec_bind (Slice.index_usize_spec values j index)
    intro x hx
    have belongs : x ∈ values.val := by
      rw [hx]
      exact List.getElem_mem index
    simp only [law x belongs, bind_ok, field.E.Insts.CoreOpsArithAddEE.add, field.E.Insts.CoreOpsArithMulEE.mul,
      add_ok, mul_ok]
    apply spec_mono (ih _ j index.le size)
    intro out ho
    rw [ho, ← size, ← List.take_concat_get index]
    simp only [List.concat_eq_append, List.map_append, List.map_singleton, collect, List.foldr_append,
      List.foldr_cons, List.foldr_nil, hx]

theorem batch_members {A G : Type} (closure : core.ops.function.Fn G A E)
    (decode : A → E) (read : G) (a ring : E) (xs : Slice A)
    (law : ∀ x ∈ xs.val, closure.call read x = ok (decode x)) :
    spec (batch_slice closure a ring xs read) fun out =>
       scalar out = Algebra.poly (scalar ring :: xs.val.map fun x => scalar (decode x)) (scalar a) := by
  unfold batch_slice field.E.ZERO
  rw [bind_ok]
  apply spec_bind (prefix_members closure decode read a zero xs law xs.len (by simp))
  intro sum hsum
  simp only [field.E.Insts.CoreOpsArithAddEE.add, add_ok, spec_ok]
  rw [hsum, Slice.len_val, List.take_length, collect_horner, plus_comm ring,
    times_comm a, ← horner_cons, horner_correct]
  simp only [List.map_cons, List.map_map, Function.comp_def]

end
end RustBatch
