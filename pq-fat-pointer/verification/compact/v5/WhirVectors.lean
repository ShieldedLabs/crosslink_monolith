module
import all TapeBufferReader
public import WhirVectorEq

/-! Vector growth, concatenation, suffix selection and lane rotation in
    the checked verifier. On a valid profile all lengths fit in usize. -/
@[expose] public section
namespace Compact.Portable.WhirVectors
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge RustCheckedVectors
set_option maxHeartbeats 1200000
set_option maxRecDepth 1800

theorem grow (xs : Vec E) (ys : Slice E) (i : Usize)
    (room : xs.val.length + (ys.val.length - i.val) ≤ Usize.max) :
    ∃ zs, checked_vectors.extend_loop xs ys i = ok zs ∧
      zs.val = xs.val ++ ys.val.drop i.val := by
  rw [checked_vectors.extend_loop]
  split
  · have pos : i.val < ys.val.length := by assumption
    obtain ⟨x,read,hx⟩ := TapeBufferReader.found (Slice.index_usize_spec ys i pos)
    obtain ⟨zs,push,hz⟩ := TapeBufferReader.found (Vec.push_spec xs x (by omega))
    obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    change j.val = i.val + 1 at hj
    have len : zs.val.length = xs.val.length + 1 := by simp [hz]
    obtain ⟨out,call,eq⟩ := grow zs ys j (by omega)
    refine ⟨out,by simp only [read,push,inc,bind_ok,call],?_⟩
    rw [eq,hz,hx,hj,List.drop_eq_getElem_cons pos,List.append_assoc]
    rfl
  · have done : ys.val.length ≤ i.val := by scalar_tac
    exact ⟨xs,rfl,by simp [List.drop_eq_nil_of_le done]⟩
termination_by ys.val.length - i.val
decreasing_by omega

theorem extend (xs : Vec E) (ys : Slice E)
    (room : xs.val.length + ys.val.length ≤ Usize.max) :
    ∃ zs, checked_vectors.extend xs ys = ok (zs.len,zs) ∧ zs.val = xs.val ++ ys.val := by
  obtain ⟨zs,run,eq⟩ := grow xs ys 0#usize room
  exact ⟨zs,by simp only [checked_vectors.extend,run,bind_ok],by simpa using eq⟩

theorem concat (xs ys : Slice E) (room : xs.val.length + ys.val.length ≤ Usize.max) :
    ∃ zs, checked_vectors.concat xs ys = ok zs ∧ zs.val = xs.val ++ ys.val := by
  obtain ⟨n,inc,_⟩ := TapeBufferReader.found
    (Usize.add_spec (x := xs.len) (y := ys.len) room)
  obtain ⟨zs,first,eq⟩ := extend (Vec.with_capacity _ n) xs (by
    simp [Vec.with_capacity])
  have same : zs.val = xs.val := by simpa [Vec.with_capacity] using eq
  obtain ⟨out,second,answer⟩ := extend zs ys (by rw [same]; exact room)
  exact ⟨out,by simp only [checked_vectors.concat,inc,first,second,bind_ok,uncurry_apply_pair],
    by rw [answer,same]⟩

theorem suffix (xs : Slice E) (start : Usize) (fits : start.val ≤ xs.val.length) :
    checked_vectors.suffix xs start = ok (xs.drop start) := by
  rw [checked_vectors.suffix,Slice.index_SliceIndexRangeFromUsizeSliceInst,
    core.slice.index.SliceIndexRangeFromUsizeSlice.index,ite_eq_left fits]

theorem rotate (xs : Slice E) (lane : Usize) (fits : lane.val ≤ xs.val.length) :
    ∃ zs, checked_vectors.rotate xs lane = ok zs ∧
      zs.val = xs.val.drop lane.val ++ xs.val.take lane.val := by
  obtain ⟨ys,read,eq⟩ : ∃ ys, core.slice.index.Slice.index
      (core.slice.index.SliceIndexRangeToUsizeSlice E) xs { «end» := lane } = ok ys ∧
      ys.val = xs.val.take lane.val := by
    rw [Slice.index_SliceIndexRangeToUsizeSliceInst,
      core.slice.index.SliceIndexRangeToUsizeSlice.index,ite_eq_left fits]
    exact ⟨_,rfl,by simp⟩
  obtain ⟨out,call,answer⟩ := concat (xs.drop lane) ys (by
    rw [Slice.getElem!_val_drop,eq,List.length_drop,List.length_take]
    have bound := xs.property
    omega)
  refine ⟨out,?_,by rw [answer,Slice.getElem!_val_drop,eq]⟩
  have left := suffix xs lane fits
  unfold checked_vectors.suffix at left
  simp only [checked_vectors.rotate,left,read,bind_ok,call]

end Compact.Portable.WhirVectors
