module
public import NativeDecode

/-! The constructor's four little-endian u64 key words use its actual
array::from_fn closure, with every index and slice conversion in bounds. -/
@[expose] public section
namespace Compact.Portable.NativeInstance
open Aeneas Aeneas.Std Result WP RustPilot RustInstance FlatSpec FlatProtocol
set_option maxHeartbeats 1100000

private theorem one_word (p : Slice U8) (len : p.val.length = 32)
    (i : Usize) (hi : i.val < (4#usize).val) :
    words.closure.Insts.CoreOpsFunctionFnMutTupleUsizeU64.call_mut (N := 4#usize) p i
      ⦃ out => out.1.val = low 8 ((bytes p).drop (8*i.val)) ∧ out.2 = p ⦄ := by
  unfold words.closure.Insts.CoreOpsFunctionFnMutTupleUsizeU64.call_mut
  step as ⟨start, hs⟩
  step as ⟨stop, he⟩
  step as ⟨part, hp, hl⟩
  step as ⟨r, hr⟩
  cases r with
  | Err x =>
    cases x
    simp only at hr
    exfalso
    apply hr
    scalar_tac
  | Ok arr =>
    simp only at hr
    simp only [core.result.Result.unwrap,bind_ok,lift,spec_ok]
    rw [ReaderDecode.le64]
    simp only [bytes,Array.to_slice,Slice.from_val,hr.1,hp,List.slice,he,Nat.add_sub_cancel_left,
      hs,List.map_take,List.map_drop,low,and_true]

theorem words_key (p : Slice U8) (len : p.val.length = 32) :
    words 4#usize p ⦃ key => PathWords.limbs key = PathWords.digestWords (bytes p) ⦄ := by
  unfold words
  apply spec_mono (core.array.from_fn.spec_stateless 4#usize
    (words.closure.Insts.CoreOpsFunctionFnMutTupleUsizeU64 4#usize) p
    (post := fun j z => z.1.val = low 8 ((bytes p).drop (8*j)) ∧ z.2 = p)
    (one_word p len) (fun _ _ h => h.2))
  intro a h
  have count : a.val.length = 4 := a.property
  apply List.ext_getElem
  · simp [PathWords.limbs, PathWords.digestWords]
  · intro j hj _
    have lt : j < a.val.length := by simpa [PathWords.limbs] using hj
    have point : a.val[j].val = low 8 ((bytes p).drop (8*j)) := (h j lt).1
    simp only [PathWords.limbs,List.getElem_map,point]
    have range : j < 4 := by omega
    interval_cases j <;> rfl

end Compact.Portable.NativeInstance
