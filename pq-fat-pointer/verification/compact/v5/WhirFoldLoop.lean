module
import all TapeBufferReader
public import WhirFoldPairs
public import WhirFoldLanes

/-! Exact contraction of all the active lane pairs through the last
    assertion and index access. The live vector may have an unused suffix. -/
@[expose] public section
namespace Compact.Portable.WhirFold
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge RustCheckedFold
set_option maxHeartbeats 1600000
set_option maxRecDepth 1900

private theorem rounds (alphas : Slice E) (values : Vec E) (active i : Usize) (rest : List E)
    (tail : alphas.val.drop i.val = rest)
    (size : active.val = 2^rest.length) (available : active.val ≤ values.val.length) :
    ∃ out last, checked_fold.reduce_loop values alphas active i = ok (out,last) ∧
      last.val = 1 ∧ out.val[0]? = some (evaluateFrom rest 0 (values.val.take active.val)) := by
  induction rest generalizing values active i with
  | nil =>
    have len := congrArg List.length tail
    rw [List.length_drop,List.length_nil] at len
    have done : ¬ i < alphas.len := by scalar_tac
    change active.val = 1 at size
    have hi : 0 < values.val.length := by omega
    refine ⟨values,active,?_,size,?_⟩
    · rw [checked_fold.reduce_loop,ite_eq_right done]
    · rw [size,List.take_succ_eq_append_getElem hi,List.take_zero,List.nil_append,
        List.getElem?_eq_getElem hi,evaluateFrom,show weight [] 0 = one by rfl,times_one,
        evaluateFrom,plus_zero]
  | cons t rest ih =>
    have len := congrArg List.length tail
    rw [List.length_drop,List.length_cons] at len
    have pos : i.val < alphas.val.length := by omega
    have more : i < alphas.len := by scalar_tac
    rw [List.drop_eq_getElem_cons pos] at tail
    obtain ⟨eq,suffix⟩ := List.cons.inj tail
    obtain ⟨alpha,read,ha⟩ := TapeBufferReader.found (Slice.index_usize_spec alphas i pos)
    rw [ha,eq] at read
    obtain ⟨half,div,hh⟩ := TapeBufferReader.found (Usize.div_spec active (by decide : (2#usize).val ≠ 0))
    change half.val = active.val / 2 at hh
    rw [List.length_cons,pow_succ] at size
    have twice : active.val = 2*half.val := by omega
    have room : 2*half.val ≤ values.val.length := by omega
    obtain ⟨vs,reduce,hv,hs⟩ := TapeBufferReader.found (pairs values half t room)
    obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (Nat.le_trans pos alphas.property))
    change j.val = i.val + 1 at hj
    obtain ⟨out,last,recStep,oneLeft,first⟩ := ih vs half j (by rw [hj,suffix]) (by omega) (by omega)
    refine ⟨out,last,?_,oneLeft,?_⟩
    · rw [checked_fold.reduce_loop,ite_eq_left more]
      simp only [div,read,reduce,inc,bind_ok,recStep]
    · have live : (values.val.take (2*half.val)).length = 2*half.val := by
        rw [List.length_take,Nat.min_eq_left room]
      rw [first,hs,contract t rest 0 half.val _ live,twice]

theorem reduce (values : Vec E) (alphas : Slice E)
    (size : values.val.length = 2^alphas.val.length) :
    checked_fold.reduce values alphas = ok (evaluateFrom alphas.val 0 values.val) := by
  obtain ⟨out,last,step,hl,h⟩ := rounds alphas values values.len 0#usize alphas.val rfl size le_rfl
  have done : last = 1#usize := UScalar.eq_of_val_eq hl
  have all : values.val.take values.len.val = values.val := List.take_of_length_le le_rfl
  rw [all] at h
  obtain ⟨pos,eq⟩ := List.getElem?_eq_some_iff.mp h
  obtain ⟨answer,read,result⟩ := TapeBufferReader.found (Vec.index_usize_spec out 0#usize pos)
  have final : answer = evaluateFrom alphas.val 0 values.val := result.trans eq
  simp only [checked_fold.reduce,step,bind_ok,uncurry_apply_pair,done,massert_True,eq_self,
    Vec.index_slice_index,read,final]

theorem folded (first : Bool) (words : Slice field.K) (alphas : Slice E)
    (width : (packed first words.val).length = 2^alphas.val.length) :
    checked_fold.folded first words alphas =
      ok (evaluateFrom alphas.val 0 (packed first words.val)) := by
  obtain ⟨values,run,hv⟩ := TapeBufferReader.found (lanes first words)
  have size : values.val.length = 2^alphas.val.length := by rw [hv,width]
  simp only [checked_fold.folded,run,bind_ok,reduce values alphas size,hv]

end Compact.Portable.WhirFold
