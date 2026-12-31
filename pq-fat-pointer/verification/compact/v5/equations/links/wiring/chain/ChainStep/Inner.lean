module
public import ChainStep.Step
@[expose] public section
namespace ChainStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

theorem steps {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (base j : U64) (c : Idx) (hs : Heads)
    (key : FlatSpec.Bytes) (hk : matchesKey b.key key)
    (align : 256 ∣ base.val) (hc : c.val < 64)
    (n : Nat) (hj : j.val+n = 4) (hn : b.next.val+n ≤ 561)
    (ps qs : Nodes) (x : Option Nat) (hv : good x)
    (hp : ps.length = c.val) (hh : decode hs = ps ++ x::qs)
    (record : Recorded r e xs b.sink) :
    ∃ t buf cs out,
      b.chains_loop0_loop0 eval base hs c j = ok (t,buf) ∧
      t.next.val = b.next.val + n ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (forIn (List.range' j.val n) x (step key base.val c.val)).run (planned b.next xs) =
        (out,planned t.next (cs.foldl emit xs)) ∧
      good out ∧ decode buf = ps ++ out::qs := by
  induction n generalizing b hs j x xs with
  | zero =>
    have ge : ¬j < 4#u64 := by change ¬j.val < 4;omega
    refine ⟨b,hs,[],x,?_,rfl,rfl,rfl,record,?_,hv,hh⟩
    · rw [Builder.chains_loop0_loop0,ite_eq_right ge]
    · simp only [List.range'_zero,List.forIn_nil,PlanCost.ret];rfl
  | succ n ih =>
    have lt : j < 4#u64 := by change j.val < 4;omega
    have bn : b.next.val < 561 := by omega
    obtain ⟨v,hv',ve⟩ := read hs c hc ps qs x hp hh
    obtain ⟨bits,u,w,as',hb,hu,hw,wn,wk,wa,wr,wp⟩ :=
      one b base j c v key hk align hc lt bn (by rw [ve];exact hv) record
    obtain ⟨buf,hbuf,he⟩ := change_head hs c b.next hc ps qs x hp hh
    have m : j.val+(1#u64:U64).val ≤ UScalar.max .U64 := by scalar_tac
    obtain ⟨j',hj',jv⟩ := RustYmm.of_spec (UScalar.add_spec m)
    change j'.val = j.val + 1 at jv
    have keyOk : matchesKey w.key key := wk.symm ▸ hk
    obtain ⟨t,z,bs,y,ht,tn,tk,ta,tr,tp,yg,yo⟩ :=
      ih w j' buf keyOk (by omega) (by omega) (some b.next.val)
        (by rintro _ h;cases h;exact bn) he wr
    refine ⟨t,z,as'++bs,y,?_,by omega,tk.trans wk,?_,?_,?_,yg,yo⟩
    · unfold addr at hu
      rw [Builder.chains_loop0_loop0,ite_eq_left lt]
      simp only [lift,bind_ok,hb,hu]
      change Std.bind (Std.Array.index_usize hs c) _ = _
      rw [hv',bind_ok]
      change Std.bind (effect u b.next v) _ = _
      rw [hw,bind_ok,hbuf,bind_ok,hj',bind_ok]
      exact ht
    · rw [PathStep.run_append,wa,bind_ok];exact ta
    · rw [List.foldl_append];exact tr
    · rw [ve] at wp
      rw [List.foldl_append,List.range'_succ,List.forIn_cons,PlanCost.bind,wp]
      rw [jv] at tp
      exact tp
end
end ChainStep
