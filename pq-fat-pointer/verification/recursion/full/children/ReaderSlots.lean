module
public import Reader.Funs
public import QuorumBorrow

@[expose] public section
namespace RustFullReader
open Aeneas Aeneas.Std Result WP
open RustFullQuorum (found)
set_option maxHeartbeats 1800000
set_option maxRecDepth 2500

abbrev Enumerated (α : Type) := core.iter.adapters.enumerate.Enumerate (core.slice.iter.Iter α)
abbrev Slots := Enumerated Slot
abbrev iterSlots := core.iter.traits.iterator.IteratorSliceIter Slot

def block (b : Blocks) (i : Fin 3) : Block :=
  b.val[i.val]'(by have := b.property; scalar_tac)

def word (b : Block) (i : Fin 8) : U64 :=
  b.val[i.val]'(by have := b.property; scalar_tac)

def slotWord (b : Slot) (i : Fin 4) : U64 :=
  b.val[i.val]'(by have := b.property; scalar_tac)

/-- The payload of the translated loop writes one complete four-word slot
    to a bounded block through a checked mutable slice. -/
def setSlot (b : Blocks) (j start stop : Usize) (slot : Slot) : Result Blocks := do
  let (a, putBlock) ← Array.index_mut_usize b j
  let (r,putWords) ← core.array.Array.index_mut
    (core.ops.index.IndexMutSlice (core.slice.index.SliceIndexRangeUsizeSlice U64))
    a ⟨start,stop⟩
  let source ← lift (Array.to_slice slot)
  let v ← core.slice.Slice.copy_from_slice core.marker.CopyU64 r source
  ok (putBlock (putWords v))

theorem setSlot_exact (b : Blocks) (j start stop : Usize) (slot : Slot)
    (index : j.val < 3) (width : stop.val = start.val + 4) (ends : stop.val ≤ 8) :
    ∃ out newBlock,
      setSlot b j start stop slot = ok out ∧
      out = b.set j newBlock ∧
      newBlock.val = (block b ⟨j.val,index⟩).val.setSlice! start.val slot.val := by
  unfold setSlot
  obtain ⟨⟨a,putBlock⟩,get,eqA,eqPut⟩ :=
    found (Array.index_mut_usize_spec b j (by simpa using index))
  rw [get,bind_ok]
  simp only [uncurry_apply_pair]
  let r : core.ops.range.Range Usize := ⟨start,stop⟩
  obtain ⟨⟨s,putWords⟩,slice,_,length,kept⟩ :=
    found (Array.index_mut_SliceIndexRangeUsizeSlice.step a r (by scalar_tac) (by scalar_tac))
  rw [slice,bind_ok]
  simp only [uncurry_apply_pair,lift,bind_ok]
  have lengthEq : s.length = (Array.to_slice slot).length := by
    rw [length,Array.length_to_slice]
    change stop.val - start.val = (4#usize).val
    scalar_tac
  obtain ⟨copied,copy,copiedEq⟩ :=
    found (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU64 s slot.to_slice lengthEq)
  rw [copy,bind_ok]
  refine ⟨putBlock (putWords copied),putWords copied,rfl,?_,?_⟩
  · rw [eqPut]
  · rw [kept,copiedEq,Array.val_to_slice,eqA]
    rfl

/-- Every successful iteration uses the next original pending slot. -/
theorem nextElem {α : Type} (it : Enumerated α) (inRange : it.iter.i < it.iter.slice.val.length)
    (count : it.count.val = it.iter.i) :
    ∃ next,
      core.iter.adapters.enumerate.IteratorEnumerate.next (core.iter.traits.iterator.IteratorSliceIter α) it =
        ok (some (it.count,it.iter.slice.val[it.iter.i]),next) ∧
      next.iter.slice = it.iter.slice ∧ next.iter.i = it.iter.i+1 ∧
      next.count.val = it.count.val+1 := by
  let more := { it.iter with i := it.iter.i+1 }
  have pos : it.iter.i < it.iter.slice.len := by simpa using inRange
  have rd : (core.iter.traits.iterator.IteratorSliceIter α).next it.iter ⦃ (r : Option α × core.slice.iter.Iter α) =>
      r.1 = some it.iter.slice.val[it.iter.i] ∧ r.2 = more ⦄ := by
    change core.slice.iter.IteratorSliceIter.next it.iter ⦃ r => _ ⦄
    rw [core.slice.iter.IteratorSliceIter.next,dite_eq_left pos,spec_ok]
    exact ⟨rfl,rfl⟩
  obtain ⟨⟨o,next⟩,run,result,rest,index⟩ := found
    (core.iter.adapters.enumerate.IteratorEnumerate.next_some_spec (core.iter.traits.iterator.IteratorSliceIter α) it _ more rd (by scalar_tac))
  exact ⟨next,result ▸ run,by rw [rest],by rw [rest],index⟩

theorem noElem {α : Type} (it : Enumerated α) (done : it.iter.slice.val.length ≤ it.iter.i) :
    ∃ next, core.iter.adapters.enumerate.IteratorEnumerate.next (core.iter.traits.iterator.IteratorSliceIter α) it = ok (none,next) := by
  have stop : ¬it.iter.i < it.iter.slice.len := by scalar_tac
  have rd : (core.iter.traits.iterator.IteratorSliceIter α).next it.iter ⦃ r => r.1 = none ∧ r.2 = it.iter ⦄ := by
    change core.slice.iter.IteratorSliceIter.next it.iter ⦃ r => _ ⦄
    rw [core.slice.iter.IteratorSliceIter.next,dite_eq_right stop,spec_ok]
    exact ⟨rfl,rfl⟩
  obtain ⟨⟨o,next⟩,run,result⟩ := found
    (core.iter.adapters.enumerate.IteratorEnumerate.next_none_spec (core.iter.traits.iterator.IteratorSliceIter α) it it.iter rd)
  exact ⟨next,result.1 ▸ run⟩


/-- One source-projected loop step uses the checked slot address and
    replaces only those four words. -/
theorem loopStep (it : Slots) (b : Blocks)
    (index : it.iter.i < it.iter.slice.val.length)
    (count : it.count.val = it.iter.i) (width : it.iter.slice.val.length ≤ 4) :
    ∃ next out j start stop,
      next.iter.slice = it.iter.slice ∧ next.iter.i = it.iter.i+1 ∧
      next.count.val = next.iter.i ∧
      (j : Usize).val = (it.iter.i+1)/2 ∧ (start : Usize).val = 4*((it.iter.i+1)%2) ∧
      (stop : Usize).val = start.val+4 ∧
      setSlot b j start stop it.iter.slice.val[it.iter.i] = ok out ∧
      Reader.squeeze_loop it b = Reader.squeeze_loop next out := by
  obtain ⟨next,read,src,pos,cnt⟩ := nextElem it index count
  obtain ⟨one,add,oneVal⟩ := found
    (Usize.add_spec (x := it.count) (y := 1#usize) (by scalar_tac))
  have oneEq : one.val = it.iter.i+1 := by scalar_tac
  obtain ⟨parity,rem,parityVal⟩ := found
    (UScalar.rem_spec one (y := 2#usize) (by scalar_tac))
  obtain ⟨off,mul,offVal⟩ := found
    (UScalar.mul_spec (x := 4#usize) (y := parity) (by scalar_tac))
  obtain ⟨j,divide,jVal⟩ :=
    (UScalar.div_spec one (y := 2#usize) (by scalar_tac))
  obtain ⟨stop,plus,stopVal⟩ := found
    (Usize.add_spec (x := off) (y := 4#usize) (by scalar_tac))
  have jEq : j.val = (it.iter.i+1)/2 := by scalar_tac
  have offEq : off.val = 4*((it.iter.i+1)%2) := by scalar_tac
  have stopEq : stop.val = off.val+4 := by scalar_tac
  obtain ⟨out,_,write,_,_⟩ := setSlot_exact b j off stop it.iter.slice.val[it.iter.i]
    (by omega) stopEq (by omega)
  refine ⟨next,out,j,off,stop,src,pos,by omega,jEq,offEq,stopEq,write,?_⟩
  rw [Reader.squeeze_loop,read,bind_ok]
  simp only [uncurry_apply_pair,add,bind_ok,rem,mul,divide,plus]
  have same := congrArg (fun r => Std.bind r (Reader.squeeze_loop next)) write
  rw [bind_ok] at same
  rw [← same]
  simp only [setSlot,Std.bind_assoc]
  congr 1
  funext p
  rcases p with ⟨a,put⟩
  simp only [uncurry_apply_pair,Std.bind_assoc]
  congr 1
  funext p
  rcases p with ⟨s,put⟩
  simp only [uncurry_apply_pair,Std.bind_assoc,bind_ok]

theorem loopDone (it : Slots) (b : Blocks) (done : it.iter.slice.val.length ≤ it.iter.i) :
    Reader.squeeze_loop it b = ok b := by
  obtain ⟨next,get⟩ := noElem it done
  rw [Reader.squeeze_loop,get,bind_ok]
  rfl

end RustFullReader
