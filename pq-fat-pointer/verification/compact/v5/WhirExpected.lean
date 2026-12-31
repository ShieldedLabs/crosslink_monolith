module
import all TapeBufferReader
import all WhirPowers
public import WhirBasis

/-! A complete dot product of the ordered residual coefficients with the
    corresponding monomials is exactly FlatProtocol.Algebra.evaluate. -/
@[expose] public section
namespace Compact.Portable.WhirFold
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge RustCheckedFold
open FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1550000
set_option maxRecDepth 2100

theorem expected_spec (xs : Point) (ns : List (Scalar × Scalar)) (q : Nat)
    (size : xs.length = 2^ns.length) :
    Algebra.dot xs (table (novel ns q)) = Algebra.evaluate xs ns q := by
  have length : (table (novel ns q)).length = xs.length := by
    rw [table_size,factor_order,factors_length,size]
  unfold Algebra.dot Algebra.evaluate
  apply congrArg Algebra.sum
  apply List.ext_getElem
  · simp [length]
  · intro i ha hb
    rw [List.getElem_zipWith,table_index,List.getElem_map,List.getElem_zipIdx]
    simp only [Nat.zero_add,monomial]

private theorem accumulate (xs : Slice E) (bs : Vec E) (a : E) (i : Usize)
    (us vs : List E) (tail : xs.val.drop i.val = us)
    (rest : bs.val.drop i.val = vs) (same : us.length = vs.length) :
    checked_fold.expected_loop xs bs a i ⦃ out =>
      scalar out = (List.zipWith mul (us.map scalar) (vs.map scalar)).foldl (· ^^^ ·) (scalar a) ⦄ := by
  induction us generalizing i a vs with
  | nil =>
    have len := congrArg List.length tail
    rw [List.length_drop,List.length_nil] at len
    have done : ¬ i < xs.len := by scalar_tac
    rw [checked_fold.expected_loop,ite_eq_right done,spec_ok]
    rfl
  | cons u us ih =>
    cases vs with
    | nil => simp at same
    | cons v vs =>
      obtain ⟨more,read,after⟩ := WhirPowers.element xs i _ _ tail
      have pos : i.val < bs.val.length := by
        have n := congrArg List.length rest
        rw [List.length_drop,List.length_cons] at n
        omega
      rw [List.drop_eq_getElem_cons pos] at rest
      obtain ⟨head,suffix⟩ := List.cons.inj rest
      obtain ⟨y,access,hy⟩ := TapeBufferReader.found (Vec.index_usize_spec bs i pos)
      rw [hy,head] at access
      obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
        (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
      change j.val = i.val + 1 at hj
      rw [checked_fold.expected_loop,ite_eq_left more]
      simp only [read,bind_ok,Vec.index_slice_index,access,field.E.Insts.CoreOpsArithAddEE.add,
        field.E.Insts.CoreOpsArithMulEE.mul,add_ok,mul_ok,inc]
      have next := ih (plus a (times u v)) j vs (by rw [hj,after]) (by rw [hj,suffix])
        (by simpa using same)
      simpa only [List.map_cons,List.zipWith_cons_cons,List.foldl_cons,plus_eq,times_scalar] using next

theorem expected (xs : Slice E) (ns : Slice (E × E)) (q : U64)
    (small : ns.val.length ≤ 5) (size : xs.val.length = 2^ns.val.length) :
    checked_fold.expected xs ns q ⦃ out =>
      scalar out = Algebra.evaluate (xs.val.map scalar) (normView ns.val) q.val ⦄ := by
  obtain ⟨basis,run,result⟩ := TapeBufferReader.found (monomials ns q xs.len small)
  have same : xs.val.length = basis.val.length := by
    have h := congrArg List.length result
    rw [List.length_map,table_size,factor_order,factors_length,normView,List.length_map] at h
    exact size.trans h.symm
  simp only [checked_fold.expected,run,field.E.ZERO,bind_ok]
  apply spec_mono (accumulate xs basis zero 0#usize xs.val basis.val rfl rfl same)
  intro value eq
  rw [eq,result,zero_scalar,← expected_spec _ _ _ (by simp [normView,size])]
  rfl

end Compact.Portable.WhirFold
