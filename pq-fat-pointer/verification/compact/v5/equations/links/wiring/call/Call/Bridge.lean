module
public import Call.Funs
public import Lookup.Batch
@[expose] public section
namespace RustCall
open Aeneas Aeneas.Std Result ScalarBridge RustEval
noncomputable section

def evaluation : Wiring Evaluation :=
  ⟨apply_zero, apply_key, apply_fix, apply_copy⟩

def trailer (len : Idx) : U64 := (UScalar.cast .U64 len ||| 115964116992#u64)

theorem trailer_eq (len : Idx) (h : len.val ≤ 64) :
    (trailer len).val = len.val + 27 * 2^32 := by
  have hv := UScalar.cast_val_mod_pow_of_inBounds_eq .U64 len
    (by change len.val < 2^64; omega)
  rw [trailer,UScalar.val_or,hv,Nat.or_comm]
  change 2^32 * 27 ||| len.val = _
  rw [← Nat.two_pow_add_eq_or_of_lt (by omega),Nat.add_comm,Nat.mul_comm]

def commands (i : Idx) (hi : i.val < 561) (key : Key) (counter lenFlag : U64)
    (j : Idx) (hl : 4 ≤ j.val) (hu : j.val ≤ 12) : List Command :=
  let tail : List Command := [.zeros i j hi hl hu, .fix i 12#usize counter hi (by decide),
    .fix i 13#usize lenFlag hi (by decide)]
  if i != 2#usize then .key i key hi :: tail else tail

theorem call_eq (b : Builder Evaluation) (counter : U64) (len : Idx)
    (hi : b.next.val < 561) (hl : len.val ≤ 64) :
    ∃ next j : Idx, ∃ hlo : 4 ≤ j.val, ∃ hhi : j.val ≤ 12,
      next.val = b.next.val + 1 ∧ j.val = 4 + len.val/8 ∧
      b.call evaluation counter len =
        (do let t ← run b.sink (commands b.next hi b.key counter (trailer len) j hlo hhi)
            ok (b.next, {b with sink := t, next := next})) := by
  have bound : b.next.val + (1#usize : Idx).val ≤ UScalar.max .Usize := by scalar_tac
  obtain ⟨next,hn,nv⟩ := RustYmm.of_spec (UScalar.add_spec bound)
  obtain ⟨q,hq,qv⟩ := UScalar.div_spec len (y := 8#usize) (by decide)
  change q.val = len.val/8 at qv
  have bq : (4#usize : Idx).val + q.val ≤ UScalar.max .Usize := by scalar_tac
  obtain ⟨j,hj,jv⟩ := RustYmm.of_spec (UScalar.add_spec bq)
  change j.val = 4 + q.val at jv
  have shift : 27#u64 <<< 32#i32 = ok 115964116992#u64 := rfl
  refine ⟨next,j,by omega,by omega,nv,by omega,?_⟩
  by_cases he : (b.next != 2#usize) = true <;>
    simp only [Builder.call,hn,bind_ok,he,evaluation,hq,hj,lift,shift,commands,
      ite_true,Bool.false_eq_true,ite_false,run,invoke,Std.bind_assoc,trailer]
end
end RustCall
