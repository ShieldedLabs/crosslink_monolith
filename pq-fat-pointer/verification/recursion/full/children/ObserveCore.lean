module
public import Observe.Funs

@[expose] public section
namespace RustFullObserve
open Aeneas Aeneas.Std Result WP
open RustFullQuorum (found)

theorem suffix_clean (s : Slice U64) (clean : Bool) (i : Usize) :
    Reader.observe_loop s clean i =
      ok (clean && (s.val.drop i.val).all (fun x => decide (x = 0#u64))) := by
  rw [Reader.observe_loop]
  cases clean with
  | false => rfl
  | true =>
    by_cases inside : i.val < s.val.length
    · have test : i < s.len := by scalar_tac
      obtain ⟨x,read,equal⟩ := found (Slice.index_usize_spec s i (by scalar_tac))
      obtain ⟨j,inc,jVal⟩ := found (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
      simp only [ite_true,ite_eq_left test,read,bind_ok,inc]
      have again := suffix_clean s (decide (x = 0#u64)) j
      rw [again,jVal,List.drop_eq_getElem_cons inside,List.all_cons,equal]
      rfl
    · have test : ¬i < s.len := by scalar_tac
      have empty : s.val.drop i.val = [] := List.drop_eq_nil_of_le (by omega)
      simp only [ite_true,ite_eq_right test,empty,List.all_nil,Bool.and_self]
termination_by s.val.length-i.val
decreasing_by
  have step : j.val = i.val+1 := by scalar_tac
  rw [step]
  omega

def keep (v : Triple) (width j : Usize) : U64 :=
  if j < width then v.val[j.val]! else 0#u64

theorem chooseSlot (v : Triple) (b : ops.Builder) (width j : Usize)
    (bound : j.val < 3) :
    Reader.observe.closure.Insts.CoreOpsFunctionFnTupleUsizeU64.call (width,b,v) j =
      ok (keep v width j) := by
  unfold Reader.observe.closure.Insts.CoreOpsFunctionFnTupleUsizeU64.call keep
  change (if j < width then (do
    let x ← Array.index_usize v j
    ops.Builder.word b x) else ops.Builder.zero b) = _
  by_cases choose : j < width
  · obtain ⟨x,read,equals⟩ := found (Array.index_usize_spec v j (by scalar_tac))
    rw [ite_eq_left choose,ite_eq_left choose,read,bind_ok,ops.Builder.word,equals]
    have valid : j.val < v.val.length := by scalar_tac
    simp only [List.getElem!_eq_getElem?_getD,List.getElem?_eq_getElem valid,Option.getD_some]
  · simp only [ite_eq_right choose,ops.Builder.zero]

def truncated (v : Triple) (width : Usize) : Triple :=
  Array.make 3#usize [keep v width 0#usize,keep v width 1#usize,keep v width 2#usize]

def slot (v : Triple) (width : Usize) (tag : U64) : H :=
  Array.make 4#usize [keep v width 0#usize,keep v width 1#usize,keep v width 2#usize,tag]

def zeroTriple : Triple := Array.repeat 3#usize 0#u64

def readValue (r : Reader) (width : Usize) : Triple × Bool :=
  match r.raw with
  | none => (zeroTriple,r.valid)
  | some src =>
    match src.scalars.val[r.pos.val]? with
    | none => (zeroTriple,false)
    | some v => (v,r.valid && (v.val.drop width.val).all (fun x => decide (x = 0#u64)))

def nextPending (old : alloc.vec.Vec H) (add : H) : Result (alloc.vec.Vec H) :=
  alloc.vec.Vec.push old add

def finishObserve (r : Reader) (width : Usize) (tag : U64) : Result (Triple × Reader) := do
  let (val,valid) := readValue r width
  let next ← r.pos + 1#usize
  let pending ← nextPending r.pending (slot val width tag)
  ok (truncated val width,{r with pos := next,valid,pending})

def rotateIfFull [RustFullReader.BlockHash] (r : Reader) : Result Reader := do
  if r.pending.len = 4#usize then
    let (_, after) ← r.squeeze
    ok after
  else ok r


private theorem tripleRead (a b c : U64) :
    Array.index_usize (Array.make 3#usize [a,b,c]) 0#usize = ok a ∧
    Array.index_usize (Array.make 3#usize [a,b,c]) 1#usize = ok b ∧
    Array.index_usize (Array.make 3#usize [a,b,c]) 2#usize = ok c := by
  constructor
  · obtain ⟨x,read,equal⟩ := found (Array.index_usize_spec (Array.make 3#usize [a,b,c])
      0#usize (by scalar_tac))
    exact read.trans (congrArg Result.ok equal)
  · constructor
    · obtain ⟨x,read,equal⟩ := found (Array.index_usize_spec (Array.make 3#usize [a,b,c])
        1#usize (by scalar_tac))
      exact read.trans (congrArg Result.ok equal)
    · obtain ⟨x,read,equal⟩ := found (Array.index_usize_spec (Array.make 3#usize [a,b,c])
        2#usize (by scalar_tac))
      exact read.trans (congrArg Result.ok equal)

theorem observe_exact [RustFullReader.BlockHash] (r : Reader) (width : Usize) (tag : U64)
    (bound : width.val ≤ 3) :
    r.observe width tag = (do
      massert (r.ground.isNone)
      let current ← rotateIfFull r
      finishObserve current width tag) := by
  unfold Reader.observe rotateIfFull
  simp only [core.option.Option.is_none]
  congr 1
  funext ()
  congr 1
  funext current
  have choose0 (v : Triple) := chooseSlot v current.b width 0#usize (by scalar_tac)
  have choose1 (v : Triple) := chooseSlot v current.b width 1#usize (by scalar_tac)
  have choose2 (v : Triple) := chooseSlot v current.b width 2#usize (by scalar_tac)
  have read0 (v : Triple) := (tripleRead (keep v width 0#usize) (keep v width 1#usize)
    (keep v width 2#usize)).1
  have read1 (v : Triple) := (tripleRead (keep v width 0#usize) (keep v width 1#usize)
    (keep v width 2#usize)).2.1
  have read2 (v : Triple) := (tripleRead (keep v width 0#usize) (keep v width 1#usize)
    (keep v width 2#usize)).2.2
  have zeroDef : Array.repeat 3#usize 0#u64 = zeroTriple := rfl
  simp only [core.option.Option.as_ref,zeroDef,bind_ok,finishObserve,readValue]
  cases raw : current.raw with
  | none =>
    simp only [choose0,choose1,choose2,read0,read1,read2,bind_ok,
      ops.Builder.num,truncated,slot,nextPending]
    rfl
  | some src =>
    have read : core.slice.Slice.get (core.slice.index.SliceIndexUsizeSlice Triple)
        src.scalars.deref current.pos = ok src.scalars.val[current.pos.val]? := by
      unfold core.slice.Slice.get core.slice.index.SliceIndexUsizeSlice
      simp [core.slice.index.Usize.get,alloc.vec.Vec.deref]
    simp only [read,bind_ok]
    cases get : src.scalars.val[current.pos.val]? with
    | none =>
      simp only [choose0,choose1,choose2,read0,read1,read2,bind_ok,
        ops.Builder.num,truncated,slot,nextPending]
      rfl
    | some v =>
      let range : core.ops.range.RangeFrom Usize := ⟨width⟩
      have within : range.start ≤ v.to_slice.length := by scalar_tac
      obtain ⟨s,slice,suf,_⟩ := found
        (core.slice.index.SliceIndexRangeFromUsizeSlice.index.step_spec range v.to_slice within)
      have cut : s.val = v.val.drop width.val := by rw [suf,Array.val_to_slice]
      have sliced : core.slice.index.SliceIndexRangeFromUsizeSlice.index ⟨width⟩ v.to_slice =
          ok s := slice
      simp only [Array.index_SliceIndexRangeFromUsizeSlice,sliced,bind_ok,suffix_clean s true 0#usize,
        cut,show (0#usize).val = 0 from rfl,List.drop_zero,Bool.true_and,choose0,choose1,choose2,
        read0,read1,read2,ops.Builder.num,truncated,slot,nextPending]
      rfl

end RustFullObserve
