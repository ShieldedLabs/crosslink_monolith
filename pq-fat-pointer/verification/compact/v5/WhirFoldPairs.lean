module
import all TapeBufferReader
public import RustCheckedFold.Funs
public import WhirFoldMath

/-! The write at offset i preserves the complete unread suffix at
    offsets 2*(i+1) and later. Entries above the new active prefix
    need not be zero or be reallocated. -/
@[expose] public section
namespace Compact.Portable.WhirFold
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge RustCheckedFold
set_option maxHeartbeats 1800000
set_option maxRecDepth 2200

private theorem updated {A : Type} (xs : List A) (index : Nat) (value : A)
    (h : index < xs.length) :
    (xs.set index value).take (index+1) = xs.take index ++ [value] := by
  have valid : index < (xs.set index value).length := by simpa using h
  rw [List.take_succ_eq_append_getElem valid,List.getElem_set_self,List.take_set,
    List.set_eq_of_length_le (by simp : (xs.take index).length ≤ index)]

private theorem pairs_loop (values : Vec E) (half : Usize) (t : E) (i : Usize)
    (size : 2*half.val ≤ values.val.length) (range : i.val ≤ half.val) :
    checked_fold.pairs_loop values half t i ⦃ out =>
      out.val.length = values.val.length ∧
      out.val.take half.val = values.val.take i.val ++
        adjacent t ((values.val.take (2*half.val)).drop (2*i.val)) ⦄ := by
  rw [checked_fold.pairs_loop]
  split
  · have lt : i.val < half.val := by scalar_tac
    have max : values.val.length ≤ Usize.max := values.property
    obtain ⟨j,mul,hj⟩ := TapeBufferReader.found
      (Usize.mul_spec (x := 2#usize) (y := i) (by change 2 * i.val ≤ _; omega))
    change j.val = 2*i.val at hj
    obtain ⟨k,add,hk⟩ := TapeBufferReader.found
      (Usize.add_spec (x := j) (y := 1#usize) (by change j.val + 1 ≤ _; omega))
    change k.val = j.val+1 at hk
    obtain ⟨a,left,ha⟩ := TapeBufferReader.found
      (Vec.index_usize_spec values j (by change j.val < values.val.length; omega))
    obtain ⟨b,right,hb⟩ := TapeBufferReader.found
      (Vec.index_usize_spec values k (by change k.val < values.val.length; omega))
    obtain ⟨⟨_,put⟩,write,_,back⟩ := TapeBufferReader.found
      (Vec.index_mut_usize_spec values i (by change i.val < values.val.length; omega))
    subst put
    obtain ⟨next,inc,hn⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (by change i.val + 1 ≤ _; omega))
    change next.val = i.val+1 at hn
    simp only [mul,Vec.index_slice_index,left,add,right,field.E.Insts.CoreOpsArithAddEE.add,
      field.E.Insts.CoreOpsArithMulEE.mul,add_ok,mul_ok,Vec.index_mut_slice_index,write,inc,bind_ok,
      uncurry_apply_pair]
    let y := blend t a b
    let more := values.set i y
    have unchanged : more.val.length = values.val.length := by simp [more]
    apply spec_mono (pairs_loop more half t next (by rw [unchanged]; exact size) (by omega))
    rintro out ⟨count,answer⟩
    have live : 2*i.val < (values.val.take (2*half.val)).length := by rw [List.length_take]; omega
    have live' : 2*i.val + 1 < (values.val.take (2*half.val)).length := by rw [List.length_take]; omega
    have pair : (values.val.take (2*half.val)).drop (2*i.val) =
        a :: b :: (values.val.take (2*half.val)).drop (2*next.val) := by
      rw [List.drop_eq_getElem_cons live,List.drop_eq_getElem_cons live',
        List.getElem_take,List.getElem_take,ha,hb,show 2*next.val = 2*i.val+1+1 by omega]
      simp only [hk,hj]
    have rest : (more.val.take (2*half.val)).drop (2*next.val) =
        (values.val.take (2*half.val)).drop (2*next.val) := by
      rw [show more.val = values.val.set i.val y from Vec.set_val_eq values i y,
        List.take_set,List.drop_set,ite_eq_left (show i.val < 2*next.val by omega)]
    have head : more.val.take next.val = values.val.take i.val ++ [y] := by
      rw [show more.val = values.val.set i.val y from Vec.set_val_eq values i y,
        hn,updated values.val i.val y (by omega)]
    exact ⟨count.trans unchanged,by rw [answer,rest,head,pair,adjacent,List.append_assoc]; rfl⟩
  · have equal : i.val = half.val := by scalar_tac
    have endAt : (values.val.take (2*half.val)).length ≤ 2*half.val := by simp
    rw [spec_ok,equal,List.drop_eq_nil_of_le endAt,show adjacent t [] = [] by rfl,List.append_nil]
    exact ⟨rfl,rfl⟩
termination_by half.val-i.val
decreasing_by omega

theorem pairs (values : Vec E) (half : Usize) (t : E)
    (size : 2*half.val ≤ values.val.length) :
    checked_fold.pairs values half t ⦃ out =>
      out.val.length = values.val.length ∧
      out.val.take half.val = adjacent t (values.val.take (2*half.val)) ⦄ :=
  pairs_loop values half t 0#usize size (Nat.zero_le _)

end Compact.Portable.WhirFold
