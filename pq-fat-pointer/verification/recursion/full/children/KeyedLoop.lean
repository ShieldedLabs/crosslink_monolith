module
public import KeyedIo

@[expose] public section
namespace RustFullKeyed
open Aeneas Aeneas.Std Result WP
open RustFullReader (Enumerated nextElem noElem lowHalf)
open RustFullQuorum (found)

def flagWord (first last : Bool) : U64 :=
  match first,last with
  | true,true => 27#u64
  | true,false => 17#u64
  | false,true => 26#u64
  | false,false => 16#u64

/-- The lower 32 bits are the byte count, the upper 32 bits are the
    exact single-chunk BLAKE3 flags. -/
theorem control64 (first last : Bool) :
    (control 64#usize (flagWord first last)).val = 64 + 2^32*(flagWord first last).val := by
  have count : (UScalar.cast .U64 64#usize).val = 64 := by scalar_tac
  have countEq : UScalar.cast .U64 64#usize = 64#u64 := by scalar_tac
  cases first <;> cases last <;> rw [control,countEq] <;>
    simp only [flagWord,UScalar.val,UScalar.bv_or,U64.ofNat_bv] <;> decide +kernel

theorem flags_exact (first last : Bool) :
    (do
      let f ← proof_hash.flags first last
      ok (core.convert.num.FromU64U32.from f)) = ok (flagWord first last) := by
  cases first <;> cases last <;>
    simp only [proof_hash.flags,ite_true,Bool.false_eq_true,ite_false,lift,bind_ok,
      proof_hash.KEYED,proof_hash.START,proof_hash.END,proof_hash.ROOT,flagWord] <;> rfl

theorem flaggedCall [Compress] (cv : Slot) (m : Block) (first last : Bool)
    (rest : Block → Result Block) :
    (do
      let f ← proof_hash.flags first last
      let packed ← lift (core.convert.num.FromU64U32.from f)
      let y ← call cv m 0#u64 64#usize packed
      rest y) = Std.bind (ops.Builder.compress () (inputWords cv m 0#u64 64#usize
        (flagWord first last))) rest := by
  have h := congrArg (fun a => Std.bind a (fun f => Std.bind (call cv m 0#u64 64#usize f) rest))
    (flags_exact first last)
  simpa only [bind_tc_eq,Std.bind_assoc,bind_ok,call_exact,lift] using h

/-- Apply the compressor to one complete block at a time. The terminal
    block is the only root, and returns its whole eight-word output. -/
def runBlocks [Compress] (cv : Slot) (first : Bool) : List Block → Result Block
  | [] => fail .panic
  | [m] => ops.Builder.compress () (inputWords cv m 0#u64 64#usize (flagWord first true))
  | m :: next :: rest => do
      let x ← ops.Builder.compress () (inputWords cv m 0#u64 64#usize (flagWord first false))
      runBlocks (lowHalf x) false (next :: rest)

/-- Operand and flag order of every call from the actual recursive
    keyed hash loop, including error propagation from the compressor. -/
theorem keyed_loop_exact [Compress] (it : Enumerated Block) (input : Slice Block)
    (cv : Slot) (same : it.iter.slice = input) (count : it.count.val = it.iter.i)
    (bounded : input.val.length ≤ 16) :
    keyed_loop it input cv = runBlocks cv (it.iter.i = 0) (input.val.drop it.iter.i) := by
  by_cases inside : it.iter.i < input.val.length
  · let m := input.val[it.iter.i]
    have inside' : it.iter.i < it.iter.slice.val.length := by rwa [same]
    obtain ⟨next,read,src,pos,num⟩ := nextElem it inside' count
    have current : it.iter.slice.val[it.iter.i] = m := by
      dsimp only [m]
      congr 1
      exact congrArg Slice.val same
    have get : core.iter.adapters.enumerate.IteratorEnumerate.next
        (core.iter.traits.iterator.IteratorSliceIter Block) it = ok (some (it.count,m),next) := by
      rwa [← current]
    obtain ⟨j,inc,idx⟩ := found (Usize.add_spec (x := it.count) (y := 1#usize) (by scalar_tac))
    have jEq : j.val = it.iter.i+1 := by scalar_tac
    have first : decide (it.count = 0#usize) = decide (it.iter.i = 0) := by
      apply decide_eq_decide.mpr
      simp only [UScalar.eq_equiv,count]
      rfl
    have nextInput : next.iter.slice = input := src.trans same
    have nextCount : next.count.val = next.iter.i := by omega
    have nextFirst : decide (next.iter.i = 0) = false := decide_eq_false (by omega)
    rw [keyed_loop,get,bind_ok]
    simp only [uncurry_apply_pair,inc,bind_ok]
    rw [first]
    by_cases final : it.iter.i+1 = input.val.length
    · have stop : j = Slice.len input := by scalar_tac
      have one : input.val.drop (it.iter.i+1) = [] := List.drop_eq_nil_of_le (by omega)
      simp only [stop,decide_true,ite_true,List.drop_eq_getElem_cons inside,one]
      change (do
        let f ← proof_hash.flags (decide (it.iter.i=0)) true
        let packed ← lift (core.convert.num.FromU64U32.from f)
        let z ← call cv m 0#u64 64#usize packed
        ok z) = _
      exact (flaggedCall cv m (decide (it.iter.i=0)) true Result.ok).trans
        (Std.bind_pure _)
    · have more : it.iter.i+1 < input.val.length := by omega
      have test : ¬j = Slice.len input := by scalar_tac
      simp only [ite_eq_right test,decide_eq_false test,List.drop_eq_getElem_cons inside,
        List.drop_eq_getElem_cons more]
      change (do
        let f ← proof_hash.flags (decide (it.iter.i=0)) false
        let packed ← lift (core.convert.num.FromU64U32.from f)
        let x ← call cv m 0#u64 64#usize packed
        let y ← ops.low x
        keyed_loop next input y) = _
      refine (flaggedCall cv m (decide (it.iter.i=0)) false
        (fun x => do
          let y ← ops.low x
          keyed_loop next input y)).trans ?_
      simp only [runBlocks]
      congr 1
      funext x
      simp only [ops.low,bind_ok]
      rw [keyed_loop_exact next input (lowHalf x) nextInput nextCount bounded,nextFirst,pos,
        List.drop_eq_getElem_cons more]
  · have done : it.iter.slice.val.length ≤ it.iter.i := by rw [same]; omega
    obtain ⟨next,stop⟩ := noElem it done
    rw [keyed_loop,stop,bind_ok,List.drop_eq_nil_of_le (by omega)]
    rfl
termination_by input.val.length-it.iter.i
decreasing_by rw [pos]; omega


theorem keyed_exact [Compress] (key : Key) (input : Slice Block) :
    keyed key input =
      if 1 ≤ input.val.length ∧ input.val.length ≤ 16 then
        runBlocks (keyWords key) true input.val
      else fail .assertionFailure := by
  have length : (Slice.len input).val = input.val.length := rfl
  by_cases nonempty : 1 ≤ input.val.length
  · have atLeast : Slice.len input ≥ 1#usize := by scalar_tac
    by_cases within : input.val.length ≤ 16
    · have atMost : Slice.len input ≤ 16#usize := by scalar_tac
      let it : Enumerated Block := ⟨⟨input,0⟩,0#usize⟩
      obtain ⟨first,read,_⟩ := found (Slice.index_usize_spec input 0#usize (by scalar_tac))
      obtain ⟨w,word,_⟩ := found (Array.index_usize_spec first 0#usize (by scalar_tac))
      have start :
          core.iter.traits.iterator.Iterator.enumerate.trait_default
            (core.iter.traits.iterator.IteratorSliceIter Block) ⟨input,0⟩ = ok it := rfl
      simp only [keyed,massert,atLeast,atMost,ite_true,bind_ok,read,word,ops.builder,
        ops.constant,core.slice.Slice.iter,start,nonempty,within,and_self]
      change keyed_loop it input (keyWords key) = runBlocks (keyWords key) true input.val
      exact keyed_loop_exact it input _ rfl rfl within
    · have large : ¬ Slice.len input ≤ 16#usize := by scalar_tac
      simp [keyed,massert,atLeast,large,within]
  · have zero : ¬ Slice.len input ≥ 1#usize := by scalar_tac
    simp [keyed,massert,zero,nonempty]

end RustFullKeyed
