module
public import Points.Bits
@[expose] public section
namespace RustPackPoints
open Aeneas Aeneas.Std WP Result FlatProtocol
open FlatProtocol.Algebra (Point)
noncomputable section

abbrev Entry := alloc.vec.Vec ops.E × ops.E

def view (q : Entry) : Point × Scalar := (q.1.val.map wordValue,wordValue q.2)

theorem exposed (x : ops.F192) : wordValue (toWords x) = RustPackDot.value x := by
  cases x; rfl

def expected (low : Point) (width : Nat) (entries : List ops.E) (start : Nat) :=
  (entries.zipIdx start).map fun (x,i) => (low ++ Algebra.bits width i,wordValue x)

theorem claims_loop (values : Slice ops.E) (low : Slice ops.F192) (high i : Usize)
    (acc : alloc.vec.Vec Entry) (left : Nat) (remain : i.val + left = values.val.length)
    (width : high.val < System.Platform.numBits)
    (pointRoom : low.val.length + high.val ≤ Usize.max)
    (claimRoom : acc.val.length + left ≤ Usize.max) :
    spec (opening_claims_loop0 values low high acc i) fun out =>
      out.val.map view = acc.val.map view ++
        expected (low.val.map RustPackDot.value) high.val (values.val.drop i.val) i.val := by
  induction left generalizing acc i with
  | zero =>
    have stop : ¬ i < values.len := by change ¬ i.val < values.len.val; scalar_tac
    have donei : i.val = values.val.length := by omega
    rw [opening_claims_loop0.eq_def,ite_eq_right stop]
    simp [spec_ok,donei,expected]
  | succ left ih =>
    have index : i.val < values.val.length := by omega
    have go : i < values.len := by change i.val < values.len.val; scalar_tac
    rw [opening_claims_loop0.eq_def,ite_eq_left go]
    apply spec_bind (Usize.add_spec (x := low.len) (y := high) (by simpa using pointRoom))
    intro cap _
    let empty := alloc.vec.Vec.with_capacity ops.E cap
    have blank : empty.val = [] := by simp [empty,alloc.vec.Vec.with_capacity,alloc.vec.Vec.new]
    apply spec_bind (output_exact low empty (by rw [blank]; simp))
    intro lower h
    rw [blank,List.nil_append] at h
    have available : lower.val.length + high.val ≤ Usize.max := by simpa [h] using pointRoom
    apply spec_bind (bit_loop high i 0#usize lower high.val (by simp) width available)
    intro p hp
    have digits : p.val.map wordValue = (low.val.map RustPackDot.value) ++ Algebra.bits high.val i.val := by
      simpa [h,exposed,Algebra.bits,← List.range_eq_range',Function.comp_def, show digit i.val = fun j => if i.val.testBit j then 1 else 0 by rfl] using hp
    apply spec_bind (Slice.index_usize_spec values i index)
    intro x hx
    apply spec_bind (alloc.vec.Vec.push_spec acc (p,x) (by omega))
    intro buf stored
    apply spec_bind (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    intro j hj
    change j.val = i.val+1 at hj
    have more : buf.val.length + left ≤ Usize.max := by
      have l : buf.val.length = acc.val.length + 1 := by rw [stored,List.length_append]; rfl
      omega
    apply spec_mono (ih j buf (by omega) more)
    intro out end_eq
    rw [end_eq,stored,hj,List.drop_eq_getElem_cons index]
    have entry : view (p,x) = (low.val.map RustPackDot.value ++ Algebra.bits high.val i.val,
        wordValue values.val[i.val]) := by simp [view,hx,digits]; rfl
    simp only [List.map_append,List.map_nil,expected,List.zipIdx_cons,List.map_cons,
      List.append_assoc,entry]
    rfl

theorem all_claims (values : Slice ops.E) (low : Slice ops.F192) (width : Usize)
    (bitWidth : width.val < System.Platform.numBits) (room : low.val.length + width.val ≤ Usize.max) :
    spec (opening_claims values low width) fun out =>
      out.val.map view = expected (low.val.map RustPackDot.value) width.val values.val 0 := by
  unfold opening_claims
  apply spec_mono (claims_loop values low width 0#usize _ values.val.length (by simp) bitWidth room (by
    have := values.property
    simpa [alloc.vec.Vec.with_capacity,alloc.vec.Vec.new] using this))
  intro out h
  simpa [alloc.vec.Vec.with_capacity,alloc.vec.Vec.new] using h

end
end RustPackPoints
