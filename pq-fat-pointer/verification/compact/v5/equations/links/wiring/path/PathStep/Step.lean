module
public import PathStep.Bits
@[expose] public section
namespace PathStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol
noncomputable section
set_option maxRecDepth 2048

def layer (key : FlatSpec.Bytes) (prev side addr : Nat) : Algebra.Build Nat := do
  let i ← Algebra.call key addr 32
  Algebra.copy i side 2 prev
  return i

theorem copied (i next prev side : Idx) (hi : i.val < 561)
    (hp : prev.val < 561) (hj : side.val+2 ≤ 18) (xs : Tape) :
    (Algebra.copy i.val side.val 2 prev.val).run (planned next xs) =
      ((),planned next (emit xs (.copy i side prev 2#usize hi hp (by decide) hj))) := by
  simp only [Algebra.copy,_root_.Std.Legacy.Range.forIn_eq_forIn_range',
    _root_.Std.Legacy.Range.size]
  rfl

theorem run_append (s : Evaluation) (as' bs : List Command) :
    run s (as' ++ bs) = (do let t ← run s as'; run t bs) := by
  induction as' generalizing s with
  | nil => simp only [List.nil_append,run,bind_ok]
  | cons a as' ih => simp only [List.cons_append,run,ih,Std.bind_assoc]

theorem layer_ok {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (prev : Idx) (index base : U64) (shift h : U32)
    (key : FlatSpec.Bytes) (hk : matchesKey b.key key)
    (align : 2^(shift.val+4) ∣ base.val) (hs : shift.val ≤ 14) (hh : h.val < 16)
    (hi : index.val < 2^shift.val) (hn : b.next.val < 561)
    (hp : prev.val < 561) (record : Recorded r e xs b.sink) :
    ∃ t : Builder Evaluation, ∃ cs : List Command,
      root eval b prev index base shift h = ok ((b.next,half index),t) ∧
      t.next.val = b.next.val+1 ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (layer key prev.val (if index.val.testBit 0 then 6 else 4)
        (base.val + h.val*2^shift.val + (index.val >>> 1))).run (planned b.next xs) =
        (b.next.val,planned t.next (cs.foldl emit xs)) := by
  obtain ⟨bits,hbits,eaddr⟩ := counter base index shift h align hs hh hi
  let addr := base ||| bits ||| half index
  obtain ⟨v,j,hv,hj,jv⟩ := word_side index
  have hjb : j.val + 2 ≤ 18 := by rw [jv]; split <;> decide
  obtain ⟨u,as',hu,un,uk,hsink,ur,uplan⟩ := call_correct (pass b) addr 32#usize key hk hn
      (by decide) record
  obtain ⟨t,ht,tr⟩ := copy_ok ur b.next j prev 2#usize hn hp (by decide) hjb
  let cmd := Command.copy b.next j prev 2#usize hn hp (by decide) hjb
  dsimp only [pass] at hsink
  unfold addr at hu uplan
  refine ⟨{back u with sink := t},as' ++ [cmd],?_,un,uk,?_,?_,?_⟩
  · simp only [root,Builder.iteration,lift,bind_ok,half_eq,hbits,PathStep.call_eq,hu,hv,hj]
    exact congrArg (fun z => Std.bind z
      (fun t => ok ((b.next,half index),{back u with sink := t}))) ht |>.trans (bind_ok ..)
  · rw [run_append,hsink,bind_ok,run]
    change Std.bind (apply_copy u.sink b.next j prev 2#usize) _ = _
    rw [ht,bind_ok,run]
  · rw [List.foldl_append]
    exact tr
  · rw [← jv,←eaddr,List.foldl_append]
    have p := copied b.next u.next prev j hn hp hjb (as'.foldl emit xs)
    simp only [StateT.run,pass,show (32#usize : Idx).val = 32 by rfl] at uplan
    simp only [StateT.run] at p
    simp only [layer,StateT.run,Bind.bind,StateT.bind]
    rw [uplan]
    simp only [p]
    rfl
end
end PathStep
