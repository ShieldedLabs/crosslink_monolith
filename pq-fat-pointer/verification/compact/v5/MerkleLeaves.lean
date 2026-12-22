module
public import MerkleFetch

/-! The projected native back-reader over any ordered vector of positions.
    Its input may include repeated or unsorted positions. -/
@[expose] public section
namespace Compact.Portable.ReaderLeaves
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec RustNonce ReaderNonce ReaderTranscript MerkleFrontier

set_option maxHeartbeats 1200000
set_option maxRecDepth 2048

private theorem read_key (src : Keys) (i : Usize) (x : U64) (rest : List U64)
    (eq : src.val.drop i.val = x :: rest) :
    i < src.len ∧ src.index_usize i = ok x ∧
      ∃ j : Usize, (i + 1#usize) = ok j ∧ j.val = i.val + 1 ∧ src.val.drop j.val = rest := by
  have bound : i.val < src.val.length := by
    have len := congrArg List.length eq
    rw [List.length_drop,List.length_cons] at len
    omega
  have one : i < src.len := by
    change i.val < src.len.val
    simpa using bound
  obtain ⟨val,read,entry⟩ := found (alloc.vec.Vec.index_usize_spec src i bound)
  obtain ⟨j,suc,n⟩ := found (Usize.add_spec
    (by exact Nat.le_trans bound src.property : i.val + (1#usize).val ≤ Usize.max))
  have head := congrArg (fun xs => xs[0]?) eq
  simp only [List.getElem?_drop,Nat.add_zero,List.getElem?_eq_getElem bound,
    List.getElem?_cons_zero,Option.some.injEq] at head
  refine ⟨one,?_,j,suc,n,?_⟩
  · rw [read,entry,head]
  · rw [n,←List.drop_drop,eq]
    rfl

private theorem token_size (t u : T) (n : Nat) (p : Slice U8)
    (h : BackExit t n bytes (.Ok p,u)) : (bytes p).length = n := by
  simp only [BackExit] at h
  have cut := h.1
  unfold TapeCursor.cutBack at cut
  split at cut
  · simp only [Option.some.injEq,Prod.mk.injEq] at cut
    rw [←cut.1,List.length_drop]
    omega
  · contradiction

theorem loop (t : T) (src : Keys) (w width : Usize) (i : Usize) (v : Table)
    (rest : List U64) (eq : src.val.drop i.val = rest) (size : v.val.length = i.val)
    (bound : Bounded t) (fits : w.val ≤ width.val) (scale : 8*w.val ≤ Usize.max) :
    transcript.Transcript.merkle_leaves_loop t src w width v i ⦃ out =>
      Collected t w.val width.val (keys rest) (table v) out ⦄ := by
  induction rest generalizing t i v with
  | nil =>
    have stop : ¬i < src.len := by
      change ¬i.val < src.len.val
      simpa using (Nat.not_lt.mpr (List.drop_eq_nil_iff.mp eq))
    rw [transcript.Transcript.merkle_leaves_loop]
    simp only [stop,ite_false,spec_ok]
    exact done _ bound _ _ _
  | cons q qs ih =>
    obtain ⟨lt,read,j,suc,n,tail⟩ := read_key src i q qs eq
    have space : v.val.length + 1 ≤ Usize.max := by rw [size,←n]; scalar_tac
    obtain ⟨pad,sub,hpad,_⟩ := found (Usize.sub_spec fits)
    obtain ⟨stride,mul,bytesEq⟩ := found (Usize.mul_spec (x := 8#usize) (y := w) scale)
    obtain ⟨leaf,resize,zerosEq⟩ := found (zeros width pad)
    obtain ⟨⟨status,u⟩,call,post⟩ := found (back_exact t bound stride)
    rw [transcript.Transcript.merkle_leaves_loop]
    simp only [lt,ite_true,sub,bind_ok,mul,resize,call,uncurry_apply_pair]
    rw [bytesEq,show (8#usize).val = 8 by rfl] at post
    cases status with
    | Err e =>
      simp only [BackExit] at post
      obtain ⟨rfl,rfl,small⟩ := post
      simp [core.result.Result.Insts.CoreOpsTry.branch,
        core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
        core.convert.FromSame.from]
      exact fail _ bound _ _ q.val (keys qs) _ small
    | Ok p =>
      rw [hpad] at zerosEq
      obtain ⟨filled,wordsEq,answer⟩ := found
        (row leaf p w width fits zerosEq (token_size t u _ p post))
      obtain ⟨next,push,entries⟩ := found (alloc.vec.Vec.push_spec v (q,filled) space)
      have len : next.val.length = j.val := by simp [entries,size,n]
      have limit : Bounded u := by simp only [BackExit] at post; exact post.2.2.1
      have acc : table next = table v ++ [decoded w.val width.val (q.val,bytes p)] := by
        simp [table,entries,answer,decoded]
      simp only [core.result.Result.Insts.CoreOpsTry.branch,bind_ok,wordsEq,
        alloc.vec.Vec.index_slice_index,read,push,suc]
      apply spec_mono (ih u j next tail len limit)
      intro out h
      rw [acc] at h
      exact prepend (q := q.val) post h

theorem leaves (t : T) (src : Keys) (w width : Usize)
    (bound : Bounded t) (fits : w.val ≤ width.val) (scale : 8*w.val ≤ Usize.max) :
    transcript.Transcript.merkle_leaves t src w width ⦃ out =>
      Collected t w.val width.val (keys src.val) [] out ⦄ := by
  exact loop t src w width 0#usize (alloc.vec.Vec.with_capacity Entry src.len)
    src.val rfl rfl bound fits scale

end Compact.Portable.ReaderLeaves
