module
public import Reduction.Round
@[expose] public section
namespace RustReduction
open Aeneas Aeneas.Std Aeneas.Std.WP Result
open FlatProtocol

def successive (rho : Scalar) (count : Nat) (weight : Scalar) : List Scalar :=
  match count with
  | 0 => []
  | n + 1 => weight :: successive rho n (Algebra.mul weight rho)

theorem weights_loop (rho weight : ops.F192) (weights : alloc.vec.Vec ops.F192)
    (count : Usize) (room : weights.val.length + count.val ≤ Usize.max) :
    WP.spec (reduction_weights_loop rho weights weight count) fun out =>
      out.val.map value = weights.val.map value ++ successive (value rho) count.val (value weight) := by
  generalize hn : count.val = n
  induction n generalizing weight weights count with
  | zero =>
    have hz : count = 0#usize := by
      apply UScalar.eq_of_val_eq
      exact hn
    subst count
    rw [reduction_weights_loop.eq_def]
    simp [spec_ok, successive]
  | succ n ih =>
    have hz : count ≠ 0#usize := by
      intro h
      rw [h] at hn
      contradiction
    rw [reduction_weights_loop.eq_def]
    have test : (count != 0#usize) = true := by simp [hz]
    simp only [test, ite_true]
    apply spec_bind (alloc.vec.Vec.push_spec weights weight (by omega))
    intro ws hw
    obtain ⟨w, hm, hv⟩ := RustWide.mul_correct weight rho
    unfold ops.F192.Insts.CoreOpsArithMulAssignF192.mul_assign
    rw [hm, bind_ok]
    have pos : (1#usize).val ≤ count.val := by scalar_tac
    apply spec_bind (Usize.sub_spec (x := count) (y := 1#usize) pos)
    intro remaining hremaining
    have hrem : remaining.val = n := by scalar_tac
    have capacity : ws.val.length + remaining.val ≤ Usize.max := by
      simp only [hw, List.length_append, List.length_cons, List.length_nil, hrem]
      omega
    apply spec_mono (ih w ws remaining capacity hrem)
    intro out hout
    have vw : value w = Algebra.mul (value weight) (value rho) := hv
    simpa [hw, List.append_assoc, successive, vw] using hout

theorem weights_correct (rho : ops.F192) (n : Usize) :
    WP.spec (reduction_weights rho n) fun out =>
      out.val.map value = successive (value rho) n.val 1 := by
  unfold reduction_weights ops.F192.ONE
  rw [bind_ok]
  apply spec_mono (weights_loop _ _ _ _ (by simp [alloc.vec.Vec.with_capacity, alloc.vec.Vec.new]; scalar_tac))
  intro out hout
  exact hout

theorem triples_eq : TRIPLES = ok 11008#usize := by
  have check : spec TRIPLES (fun (x : Usize) => x.val = 11008) := by
    have adds : spec ADDS (fun (x : Usize) => x.val = 336) := by
      unfold ADDS
      apply spec_bind (Usize.mul_spec (x := 7#usize) (y := 8#usize) (by scalar_tac))
      intro a ha
      apply spec_mono (Usize.mul_spec (x := a) (y := 6#usize) (by scalar_tac))
      intro b hb
      scalar_tac
    unfold TRIPLES
    apply spec_bind adds
    intro a ha
    apply spec_bind (Usize.mul_spec (x := a) (y := 32#usize) (by scalar_tac))
    intro b hb
    apply spec_mono (Usize.add_spec (x := b) (y := 256#usize) (by scalar_tac))
    intro c hc
    scalar_tac
  generalize ht : TRIPLES = x at check ⊢
  cases x using Result.cases with
  | ret a =>
    have qa := (spec_ok (p := fun (x : Usize) => x.val = 11008) a).mp check
    exact congrArg ok (UScalar.eq_of_val_eq (by simpa using qa))
  | vis => simp at check
  | div => simp at check

theorem new_correct (rho : ops.F192) (selector : alloc.vec.Vec ops.F192) :
    WP.spec (reduce_new rho selector) fun out =>
      out.point.val = [] ∧ out.weights.val.map value = successive (value rho) 11008 1 ∧
        out.selector = selector ∧ value out.claim = 0 := by
  unfold reduce_new Reduction.new
  rw [triples_eq, bind_ok]
  apply spec_bind (weights_correct rho 11008#usize)
  intro weights hw
  simp only [ops.F192.ZERO, bind_ok, spec_ok]
  exact ⟨rfl, hw, trivial, rfl⟩

end RustReduction
