module
public import ChainStep.Base
@[expose] public section
namespace ChainStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

def effect (b : Builder Evaluation) (i : Idx) (x : Option Idx) :
    Result (Builder Evaluation) :=
  match x with
  | none => ok b
  | some prev => do
    let t ← eval.copy b.sink i 4#usize prev 2#usize
    ok { b with sink := t }

theorem one {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (base j : U64) (c : Idx) (x : Option Idx)
    (key : FlatSpec.Bytes) (hk : matchesKey b.key key)
    (align : 256 ∣ base.val) (hc : c.val < 64) (hj : j.val < 4)
    (hn : b.next.val < 561) (hv : good (x.map (fun p => p.val)))
    (record : Recorded r e xs b.sink) :
    ∃ bits u t cs,
      UScalar.cast .U64 c <<< 2#i32 = ok bits ∧
      b.call eval (addr base bits j) 16#usize = ok (b.next,u) ∧
      effect u b.next x = ok t ∧
      t.next.val = b.next.val + 1 ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (step key base.val c.val j.val (x.map (fun p => p.val))).run (planned b.next xs) =
        (.yield (some b.next.val),planned t.next (cs.foldl emit xs)) := by
  obtain ⟨bits,hbits,bv⟩ := counter base j c align hc hj
  obtain ⟨u,as',hu,un,uk,ua,ur,up⟩ := call_correct (pass b) (addr base bits j)
    16#usize key hk hn (by decide) record
  have hb : b.call eval (addr base bits j) 16#usize = ok (b.next,back u) := by
    rw [call_eq,hu,bind_ok];rfl
  · simp only [pass,bv,show (16#usize : Idx).val = 16 by rfl] at up
    cases x with
    | none =>
      refine ⟨bits,back u,back u,as',hbits,hb,rfl,un,uk,ua,ur,?_⟩
      simp only [Option.map_none,step,PlanCost.bind,up,PlanCost.ret]
      rfl
    | some prev =>
      have hp := hv prev.val rfl
      obtain ⟨s,hs,hr⟩ := copy_ok ur b.next 4#usize prev 2#usize hn hp (by decide) (by decide)
      let cmd := Command.copy b.next 4#usize prev 2#usize hn hp (by decide) (by decide)
      refine ⟨bits,back u,{back u with sink := s},as'++[cmd],hbits,hb,?_,un,uk,?_,?_,?_⟩
      · simp only [effect,eval,back,hs,bind_ok]
      · change run b.sink as' = _ at ua
        rw [PathStep.run_append,ua,bind_ok,run]
        change Std.bind (apply_copy u.sink b.next 4#usize prev 2#usize) _ = _
        rw [hs,bind_ok,run]
      · rw [List.foldl_append];exact hr
      · have hc' := PathStep.copied b.next u.next prev 4#usize hn hp (by decide) (as'.foldl emit xs)
        change (Algebra.copy b.next.val 4 2 prev.val).run _ = _ at hc'
        simp only [Option.map_some,step,PlanCost.bind,up,PlanCost.ret,List.foldl_append,hc']
        rfl
end
end ChainStep
