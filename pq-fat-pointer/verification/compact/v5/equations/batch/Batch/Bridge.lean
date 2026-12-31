module
public import Batch.Funs
@[expose] public section
namespace RustBatch
open Aeneas Aeneas.Std Aeneas.Std.WP Result ScalarBridge FlatProtocol
noncomputable section

def collect (a acc : E) (xs : List E) : E :=
  xs.foldr (fun x s => times a (plus s x)) acc

theorem prefix_loop {A G : Type} (closure : core.ops.function.Fn G A E)
    (decode : A → E) (read : G) (law : ∀ x, closure.call read x = ok (decode x))
    (a acc : E) (values : Slice A) (i : Usize) (bound : i.val ≤ values.val.length) :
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
    simp only [law, bind_ok, field.E.Insts.CoreOpsArithAddEE.add, field.E.Insts.CoreOpsArithMulEE.mul,
      add_ok, mul_ok]
    apply spec_mono (ih _ j index.le size)
    intro out ho
    rw [ho, ← size, ← List.take_concat_get index]
    simp only [List.concat_eq_append, List.map_append, List.map_singleton, collect, List.foldr_append,
      List.foldr_cons, List.foldr_nil, hx]

theorem horner_cons (x a : E) (xs : List E) :
    horner (x :: xs) a = plus (times (horner xs a) a) x := by
  unfold horner
  rw [List.reverse_cons, List.foldl_append, List.foldl_cons, List.foldl_nil]

theorem collect_horner (a : E) (xs : List E) :
    collect a zero xs = times a (horner xs a) := by
  induction xs with
  | nil =>
    change zero = times a zero
    exact (times_zero _).symm
  | cons x xs ih =>
    change times a (plus (collect a zero xs) x) = _
    rw [ih, horner_cons, times_comm (horner xs a) a]

theorem batch_exact {A G : Type} (closure : core.ops.function.Fn G A E)
    (decode : A → E) (read : G) (law : ∀ x, closure.call read x = ok (decode x))
    (a ring : E) (xs : Slice A) :
    spec (batch_slice closure a ring xs read) fun out =>
       scalar out = Algebra.poly (scalar ring :: xs.val.map fun x => scalar (decode x)) (scalar a) := by
  unfold batch_slice field.E.ZERO
  rw [bind_ok]
  apply spec_bind (prefix_loop closure decode read law a zero xs xs.len (by simp))
  intro sum hsum
  simp only [field.E.Insts.CoreOpsArithAddEE.add, add_ok, spec_ok]
  rw [hsum, Slice.len_val, List.take_length, collect_horner, plus_comm ring,
    times_comm a, ← horner_cons, horner_correct]
  simp only [List.map_cons, List.map_map, Function.comp_def]

end
end RustBatch
