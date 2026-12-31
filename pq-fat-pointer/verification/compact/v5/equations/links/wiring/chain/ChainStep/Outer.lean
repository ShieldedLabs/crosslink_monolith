module
public import ChainStep.Chain
@[expose] public section
namespace ChainStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

theorem length (ds : Digits) : (digits ds).length = 64 := by
  rw [digits,List.length_map,ds.property];rfl

theorem len (ds : Digits) : (Std.Array.to_slice ds).len.val = 64 := by
  rw [Slice.len_val]
  change (Std.Array.to_slice ds).val.length = 64
  rw [Std.Array.val_to_slice,ds.property];rfl

theorem next (ds : Digits) (c c' : Idx) (d : Nat) (rest : List Nat)
    (hd : (digits ds).drop c.val = d::rest) (he : c'.val = c.val+1) :
    (digits ds).drop c'.val = rest := by
  rw [he,←List.drop_drop,hd]; rfl

theorem outer {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (base : U64) (c : Idx) (hs : Heads) (ds : Digits)
    (key : FlatSpec.Bytes) (hk : matchesKey b.key key)
    (align : 256 ∣ base.val) (rest : List Nat)
    (hd : (digits ds).drop c.val = rest) (hc : c.val+rest.length = 64)
    (h : ∀ d ∈ rest, d ≤ 4) (hn : b.next.val+rest.sum ≤ 561)
    (ps : Nodes) (hp : ps.length = c.val) (hv : valid ps)
    (hh : decode hs = ps.reverse ++ List.replicate rest.length none)
    (record : Recorded r e xs b.sink) :
    ∃ buf t cs out,
      b.chains_loop0 eval ds base hs c = ok (buf,t) ∧
      t.next.val = b.next.val + rest.sum ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (forIn (rest.zipIdx c.val) ps (chain key base.val)).run
        (planned b.next xs) = (out,planned t.next (cs.foldl emit xs)) ∧
      valid out ∧ decode buf = out.reverse := by
  induction rest generalizing b c hs ps xs with
  | nil =>
    have ge : ¬c < (Std.Array.to_slice ds).len := by rw [UScalar.lt_equiv,len];simpa using hc.ge
    refine ⟨hs,b,[],ps,?_,rfl,rfl,rfl,record,?_,hv,by simpa using hh⟩
    · rw [Builder.chains_loop0,lift,bind_ok,ite_eq_right ge]
    · simp only [List.zipIdx_nil,List.forIn_nil,PlanCost.ret];rfl
  | cons d rest ih =>
    rw [List.length_cons] at hc
    rw [List.length_cons,List.replicate_succ] at hh
    rw [List.sum_cons] at hn
    have lt : c.val < 64 := by omega
    obtain ⟨v,j,u,buf,as',y,hread,hj,hu,un,uk,ua,ur,up,yg,yo⟩ := chain_ok b base c hs ds
      key hk align lt d rest hd (h d (by simp)) (by omega) ps _ hp hh record
    obtain ⟨c',hc',cv⟩ := QuadStep.inc c (by omega)
    have keyOk : matchesKey u.key key := uk.symm ▸ hk
    have valid' : valid (y :: ps) := by
      intro x hx
      rcases List.mem_cons.mp hx with rfl|hh
      · exact yg
      · exact hv x hh
    obtain ⟨z,t,bs,ys,ht,tn,tk,ta,tr,tp,ysv,yso⟩ := ih u c' buf keyOk
      (next ds c c' d rest hd cv) (by omega) (fun x hx => h x (by simp [hx]))
      (by omega) (y :: ps) (by rw [List.length_cons];omega) valid' yo ur
    refine ⟨z,t,as'++bs,ys,?_,?_,tk.trans uk,?_,?_,?_,ysv,yso⟩
    · have cl : c < (Std.Array.to_slice ds).len := by rw [UScalar.lt_equiv,len];exact lt
      rw [Builder.chains_loop0,lift,bind_ok,ite_eq_left cl,hread,bind_ok,lift,bind_ok,hj,bind_ok,hu,bind_ok]
      change Std.bind (c+1#usize) _ = _
      rw [hc',bind_ok]
      exact ht
    · rw [tn,un,List.sum_cons,Nat.add_assoc]
    · rw [PathStep.run_append,ua,bind_ok];exact ta
    · rw [List.foldl_append];exact tr
    · rw [List.foldl_append,List.zipIdx_cons,List.forIn_cons,PlanCost.bind,up]
      rw [cv] at tp
      exact tp
end
end ChainStep
