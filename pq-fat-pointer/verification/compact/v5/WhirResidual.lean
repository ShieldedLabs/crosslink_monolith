module
import all TapeBufferReader
public import WhirFold

/-! The final multilinear evaluation uses the same ordered pair reduction
    as the row openings. A failing length guard returns before any fold.
    The full guard equivalence is stated for the extraction's 64-bit target.
    All reachable v5 evaluations are also proved without a target assumption. -/
@[expose] public section
namespace Compact.Portable.WhirFold
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge RustCheckedFold
open FlatProtocol WhirBatch
set_option maxHeartbeats 1350000

private theorem copy (xs : Vec E) :
    CloneVec.clone field.E.Insts.CoreCloneClone xs = ok xs := by
  obtain ⟨s,run,eq⟩ := TapeBufferReader.found
    (Slice.clone_spec (s := xs.slice) (clone := field.E.Insts.CoreCloneClone.clone)
      (fun _ _ => rfl))
  subst s
  rw [CloneVec.clone,run]
  simp

private theorem shift (i : Usize) (small : i.val < System.Platform.numBits) :
    (1#usize <<< i) ⦃ y => y.val = 2^i.val ⦄ := by
  have fits : 2^i.val < Usize.size := by
    rw [Usize.size,Usize.numBits,UScalarTy.Usize_numBits_eq]
    exact Nat.pow_lt_pow_right (by decide) small
  apply spec_mono (Usize.ShiftLeft_spec 1#usize i small)
  intro z hz
  rw [hz.1,Nat.shiftLeft_eq]
  change 1 * 2^i.val % Usize.size = _
  rw [Nat.one_mul,Nat.mod_eq_of_lt fits]

theorem eval_small (xs : Vec E) (tail : Slice E) (small : tail.val.length < System.Platform.numBits) :
    checked_fold.eval xs tail =
      ok (if xs.val.length = 2^tail.val.length then some (evaluateFrom tail.val 0 xs.val)
          else none) := by
  have lt : tail.val.length < 64 := by cases System.Platform.numBits_eq <;> omega
  have safe : ¬ tail.len >= 64#usize := by scalar_tac
  obtain ⟨n,run,size⟩ := TapeBufferReader.found (shift tail.len small)
  change n.val = 2^tail.val.length at size
  simp only [checked_fold.eval,ite_eq_right safe,run,bind_ok]
  by_cases width : xs.val.length = 2^tail.val.length
  · simp [size,copy,reduce xs tail width,width]
  · have different : xs.len ≠ n := by
      intro eq
      exact width ((congrArg UScalar.val eq).trans size)
    simp [different,width]

theorem eval_size (word : System.Platform.numBits = 64) (xs : Vec E) (tail : Slice E) :
    checked_fold.eval xs tail =
      ok (if tail.val.length < 64 ∧ xs.val.length = 2^tail.val.length
          then some (evaluateFrom tail.val 0 xs.val) else none) := by
  by_cases small : tail.val.length < 64
  · simpa only [small,true_and] using eval_small xs tail (by omega)
  · have large : tail.len >= 64#usize := by scalar_tac
    simp [checked_fold.eval,large,small]

/-- The host maps None via ok_or(MultilinearSize). -/
def eval {Err : Type} (bad : Err) (xs tail : VectorE) : Result (core.result.Result E Err) := do
  let out ← checked_fold.eval xs tail.deref
  match out with
  | some value => ok (.Ok value)
  | none => ok (.Err bad)

theorem eval_ok {Err : Type} (bad : Err) (xs tail : VectorE)
    (size : (point xs).length = 2^(point tail).length) (small : (point tail).length ≤ 5) :
    ∃ b, eval bad xs tail = ok (.Ok b) ∧ scalar b = Algebra.mle (point xs) (point tail) := by
  simp only [point,List.length_map] at size small
  have tiny : tail.val.length < System.Platform.numBits := by cases System.Platform.numBits_eq <;> omega
  have step := eval_small xs tail.deref (by simpa only [Vec.deref,Slice.from_val] using tiny)
  simp only [Vec.deref,Slice.from_val,size,ite_true] at step
  refine ⟨_,?_,mle_spec _ _⟩
  simp only [eval,Vec.deref,step,bind_ok]

end Compact.Portable.WhirFold
