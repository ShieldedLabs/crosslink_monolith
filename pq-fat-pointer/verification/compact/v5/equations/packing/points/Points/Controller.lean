module
import all TapeBufferReader
public import Points.Weights
public import Coeff.Views
@[expose] public section
namespace RustPackPoints
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol Compact.Portable
open RustPackDot (value)
open FlatProtocol.Algebra (Point atIndex mle)
noncomputable section
set_option maxHeartbeats 2100000
set_option maxRecDepth 2600

structure Bounds (p : Slice ops.F192) (block width groups : Usize) : Prop where
  pivot : 8 + block.val ≤ p.val.length
  indexing : p.val.length - (8 + block.val) < System.Platform.numBits
  fit : groups.val ≤ 2^(p.val.length - (8 + block.val))
  high : width.val < System.Platform.numBits
  room : 6 + block.val + width.val ≤ Usize.max

abbrev Answer := core.result.Result (alloc.vec.Vec Entry) ops.VerifierError

def lower (p : Slice ops.F192) (block : Nat) : Point :=
  (p.val.map value).take 6 ++ ((p.val.map value).drop 8).take block

def upper (p : Slice ops.F192) (block : Nat) : Point :=
  (p.val.map value).drop (8+block)

theorem controller {α : Type} (layout : ops.HashLayout α) (ctx : α)
    (t next : ops.Transcript) (p : Slice ops.F192) (target : ops.F192)
    (values : alloc.vec.Vec ops.E) (groups block high : Usize)
    (ng : layout.groups ctx = ok groups) (nb : layout.block_log ctx = ok block)
    (nh : layout.high_log ctx = ok high) (bounds : Bounds p block high groups)
    (reader : ops.Transcript.next_scalars t groups = ok (.Ok values,next))
    (amount : values.val.length = groups.val) :
    spec (verify_points layout t ctx p target) fun (r,u) => u = next ∧
      if mle (values.val.map wordValue) (upper p block.val) == value target then
        ∃ out, r = .Ok out ∧ out.val.map view = expected (lower p block.val) high.val values.val 0
      else r = .Err 1#u8 := by
  unfold verify_points
  simp only [ng, reader, bind_ok]
  change spec (do
    let b ← core.result.Result.Insts.CoreOpsTry.branch (.Ok values : core.result.Result _ ops.VerifierError)
    match b with
    | .Continue ys =>
      let n ← layout.block_log ctx
      let k ← 8#usize + n
      let a ← core.slice.index.Slice.index
        (core.slice.index.SliceIndexRangeToUsizeSlice ops.F192) p ⟨6#usize⟩
      let low ← alloc.slice.Slice.to_vec ops.F192.Insts.CoreCloneClone a
      let middle ← core.slice.index.Slice.index
        (core.slice.index.SliceIndexRangeUsizeSlice ops.F192) p ⟨8#usize,k⟩
      let low ← alloc.vec.Vec.extend_from_slice ops.F192.Insts.CoreCloneClone low middle
      let upper ← core.slice.index.Slice.index
        (core.slice.index.SliceIndexRangeFromUsizeSlice ops.F192) p ⟨k⟩
      let w ← ops.eq_table_checked upper
      let sum ← ops.packed_dot
        (verify_points.closure.Insts.CoreOpsFunctionFnTupleShared0EF192 layout) w.deref ys.deref ()
      let b ← ops.F192.Insts.CoreCmpPartialEqF192.eq sum target
      if b then
        let height ← layout.high_log ctx
        let a ← opening_claims ys.deref low.deref height
        ok ((.Ok a : Answer),next)
      else ok ((.Err 1#u8 : Answer),next)
    | .Break residual =>
      let r ← core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual
        (alloc.vec.Vec Entry) (core.convert.FromSame ops.VerifierError) residual
      ok (r,next)) _
  simp only [core.result.Result.Insts.CoreOpsTry.branch,bind_ok,nb]
  have cap : 8 + block.val ≤ Usize.max := le_trans bounds.pivot p.property
  apply spec_bind (Usize.add_spec (x := 8#usize) (y := block) cap)
  intro pivot hp
  change pivot.val = 8 + block.val at hp
  have lowerOK := bounds.pivot
  apply spec_bind (core.slice.index.SliceIndexRangeToUsizeSlice.index.step_spec ⟨6#usize⟩ p (by
    change 6 ≤ p.val.length; omega))
  rintro front ⟨frontAt,frontSize⟩
  apply spec_bind (alloc.slice.Slice.to_vec_spec ops.F192.Insts.CoreCloneClone front (fun _ _ => rfl))
  intro low lowEq
  apply spec_bind (core.slice.index.SliceIndexRangeUsizeSlice.index.step_spec ⟨8#usize,pivot⟩ p
    (by scalar_tac) (by change pivot.val ≤ p.val.length; omega))
  rintro middle ⟨mid,midSize⟩
  have lsize : low.val.length = 6 := by
    change front.val.length = 6 at frontSize
    exact (congrArg Slice.length lowEq.symm).trans frontSize
  have msize : middle.val.length = block.val := by
    change middle.val.length = pivot.val - 8 at midSize
    omega
  apply spec_bind (RustCoefficientInput.extend_exact low middle (by
    rw [lsize,msize]
    have := bounds.room
    omega))
  intro loc hloc
  apply spec_bind (core.slice.index.SliceIndexRangeFromUsizeSlice.index.step_spec ⟨pivot⟩ p
    (by change pivot.val ≤ p.val.length; omega))
  rintro tail ⟨ht,sz⟩
  change tail.val.length = p.val.length - pivot.val at sz
  apply spec_bind (RustEqChecked.valuesChecked tail (by rw [sz,hp]; exact bounds.indexing))
  intro weights weightsEq
  have wlen : weights.val.length = 2^(p.val.length-(8+block.val)) := by
    simpa only [List.length_map,List.length_range,sz,hp] using congrArg List.length weightsEq
  have table : weights.deref.val.map value = (List.range weights.deref.val.length).map (atIndex (upper p block.val)) := by
    change weights.val.map value = (List.range (2^tail.val.length)).map (atIndex (tail.val.map value)) at weightsEq
    simpa [alloc.vec.Vec.deref, upper, ht,hp,wlen,sz, List.map_drop] using weightsEq
  apply spec_bind (packed_claim layout weights.deref values.deref (upper p block.val) (by
    simpa [alloc.vec.Vec.deref,amount,wlen] using bounds.fit) table)
  intro check hc
  have vals : values.deref.val = values.val := by simp [alloc.vec.Vec.deref]
  rw [vals] at hc
  change spec (Aeneas.Std.bind (ok (value check == value target)) _) _
  rw [bind_ok,hc]
  split
  · simp only [nh,bind_ok]
    have locSize : loc.deref.val.length = 6 + block.val := by
      simp [alloc.vec.Vec.deref,hloc,lsize,msize]
    apply spec_bind (all_claims values.deref loc.deref high bounds.high (by rw [locSize]; exact bounds.room))
    intro out hout
    simp only [spec_ok]
    refine ⟨trivial,out,rfl,?_⟩
    have lowerEq : loc.deref.val.map value = lower p block.val := by
      have eq : low.val = front.val := congrArg Slice.val lowEq.symm
      simp [alloc.vec.Vec.deref,hloc,lower,eq,frontAt,mid,hp,List.slice,List.map_drop,List.map_take]
    simpa only [vals,lowerEq] using hout
  · simp [spec_ok]

end
end RustPackPoints
