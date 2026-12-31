module
import all TapeBufferReader
public import RustCheckedRows.Funs

/-! The actual standalone powers loop and the ordered weighted sum
    on paired rows. Every multiplication is linked to RustField. -/
@[expose] public section
namespace Compact.Portable.WhirPowers
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge
open RustCheckedRows
set_option maxHeartbeats 1300000
set_option maxRecDepth 1900

noncomputable section

/-- The next power is multiplication on the right, as in the host. -/
def series (t : E) : E → Nat → List E
  | _, 0 => []
  | start, n+1 => start :: series t (times start t) n

theorem length (t c : E) (n : Nat) : (series t c n).length = n := by
  induction n generalizing c with
  | zero => rfl
  | succ n ih => rw [series,List.length_cons,ih]

private theorem generate (t : E) (count : Usize) (saved : Vec E) (c : E) (i : Usize)
    (size : saved.val.length = i.val) :
    checked_rows.powers_loop t count saved c i ⦃ out =>
      out.val = saved.val ++ series t c (count.val - i.val) ⦄ := by
  rw [checked_rows.powers_loop]
  split
  · have lt : i.val < count.val := by scalar_tac
    obtain ⟨ws,push,eq⟩ := TapeBufferReader.found
      (Vec.push_spec saved c (by rw [size]; scalar_tac))
    obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    change j.val = i.val + 1 at hj
    have len : ws.val.length = j.val := by simp [eq,hj,size]
    simp only [push,field.E.Insts.CoreOpsArithMulEE.mul,mul_ok,inc,bind_ok]
    apply spec_mono (generate t count ws (times c t) j len)
    intro out h
    rw [h,eq,show count.val-i.val = (count.val-j.val)+1 by omega,series,
        List.append_assoc,List.cons_append,List.nil_append]
  · have le : count.val ≤ i.val := by scalar_tac
    rw [spec_ok,Nat.sub_eq_zero_of_le le,series,List.append_nil]
termination_by count.val - i.val
decreasing_by omega

/-- Includes zero queries, zero scalar and every other field input. -/
theorem powers (t : E) (count : Usize) :
    checked_rows.powers t count ⦃ ws => ws.val = series t one count.val ⦄ := by
  simp only [checked_rows.powers,field.E.ONE,bind_ok]
  exact generate t count _ one 0#usize rfl

/-- Pointwise input to the accumulation loop. This does not assume a
    batch result, vector-length check, or scalar-weighted operation. -/
def Folded {R : Type} (row : checked_rows.Row R) (first : Bool) (xs : Slice E)
    (words : Vec U64) (y : E) : Prop :=
  row.folded first words.deref xs = ok y

private theorem element {A : Type} (xs : Slice A) (i : Usize) (a : A) (rest : List A)
    (atIndex : xs.val.drop i.val = a::rest) :
    i < xs.len ∧ xs.index_usize i = ok a ∧ xs.val.drop (i.val+1) = rest := by
  have length := congrArg List.length atIndex
  rw [List.length_drop,List.length_cons] at length
  have pos : i.val < xs.val.length := by omega
  rw [List.drop_eq_getElem_cons pos] at atIndex
  obtain ⟨head,tail⟩ := List.cons.inj atIndex
  obtain ⟨v,hv,he⟩ := TapeBufferReader.found (Slice.index_usize_spec xs i pos)
  rw [he,head] at hv
  exact ⟨by scalar_tac,hv,tail⟩

private theorem accumulate {R : Type} (row : checked_rows.Row R) (first : Bool)
    (words : Slice (Vec U64)) (xs ws : Slice E) (t c acc : E) (i : Usize)
    (remaining : List (Vec U64)) (ys : List E)
    (read : List.Forall₂ (Folded row first xs) remaining ys)
    (rows : words.val.drop i.val = remaining)
    (weights : ws.val.drop i.val = series t c ys.length) :
    checked_rows.batch_loop row first words xs ws acc i = ok (plus acc (times c (horner ys t))) := by
  induction read generalizing i c acc with
  | nil =>
    have len := congrArg List.length rows
    rw [List.length_drop,List.length_nil] at len
    have done : ¬ i < words.len := by scalar_tac
    rw [checked_rows.batch_loop,ite_eq_right done]
    change ok acc = ok (plus acc (times c zero))
    rw [times_zero,plus_zero]
  | @cons a y rows' ys' pick _ ih =>
    obtain ⟨pos,ha,rest⟩ := element words i a rows' rows
    rw [List.length_cons,series] at weights
    obtain ⟨taken,hc,next⟩ := element ws i _ _ weights
    obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    change j.val = i.val + 1 at hj
    unfold Folded at pick
    rw [checked_rows.batch_loop,ite_eq_left pos,ite_eq_left taken]
    simp only [ha,hc,pick,field.E.Insts.CoreOpsArithMulEE.mul,mul_ok,
      field.E.Insts.CoreOpsArithAddEE.add,add_ok,inc,bind_ok]
    rw [ih (times c t) _ j (by rw [hj,rest]) (by rw [hj,next])]
    have h : horner (y::ys') t = plus y (times t (horner ys' t)) := by
      rw [horner,List.reverse_cons,List.foldl_append,List.foldl_cons,List.foldl_nil,
        plus_comm,times_comm]
      rfl
    rw [h,plus_assoc,times_assoc,times_plus]

theorem batch {R : Type} (row : checked_rows.Row R) (first : Bool)
    (words : Slice (Vec U64)) (xs ws : Slice E) (t : E) (ys : List E)
    (read : List.Forall₂ (Folded row first xs) words.val ys)
    (weights : ws.val = series t one ys.length) :
    checked_rows.batch row first words xs ws = ok (horner ys t) := by
  simp only [checked_rows.batch,field.E.ZERO,bind_ok]
  rw [accumulate row first words xs ws t one zero 0#usize _ ys read rfl weights,
    one_times,plus_comm,plus_zero]

end
end Compact.Portable.WhirPowers
