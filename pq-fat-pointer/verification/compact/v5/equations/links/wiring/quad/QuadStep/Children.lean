module
public import QuadStep.Child
@[expose] public section
namespace QuadStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

def part (children : Nodes) (i j k n : Nat) : Algebra.Build PUnit :=
  forIn (List.range' k n) PUnit.unit (childrenLoop children i j)

theorem children_ok {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (nodes : Buffer) (i j k : Idx) (n : Nat) (hi : i.val < 561)
    (children : Nodes) (hc : Valid children) (hj : j.val < children.length/4)
    (hlen : children.length ≤ 64) (hk : k.val+n = 4)
    (h : Ready nodes children (4*j.val))
    (record : Recorded r e xs b.sink) :
    ∃ t : Builder Evaluation, ∃ cs : List Command,
      b.quad_loop0_loop0_loop0 eval nodes j i k = ok t ∧
      t.next = b.next ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (part children i.val j.val k.val n).run (planned b.next xs) =
        (PUnit.unit,planned t.next (cs.foldl emit xs)) := by
  induction n generalizing b k xs with
  | zero =>
    have ge : ¬k < 4#usize := by change ¬k.val < 4; omega
    refine ⟨b,[],?_,rfl,rfl,rfl,record,?_⟩
    · rw [Builder.quad_loop0_loop0_loop0,ite_eq_right ge]
    · simp only [part,List.range'_zero,List.forIn_nil,PlanCost.ret]; rfl
  | succ n ih =>
    have lt : k < 4#usize := by change k.val < 4; omega
    obtain ⟨a,m,x,ha,hm,hx,hv⟩ := get nodes children j k hj hlen lt h
    obtain ⟨u,as',hu,un,uk,ua,ur,up⟩ := effect_ok b i j k hi lt children hc x hv record
    obtain ⟨k',kstep,kv⟩ := inc k (by omega)
    obtain ⟨t,bs,ht,tn,tk,ta,tr,tp⟩ := ih u k' (by omega) ur
    refine ⟨t,as' ++ bs,?_,tn.trans un,tk.trans uk,?_,?_,?_⟩
    · rw [Builder.quad_loop0_loop0_loop0,ite_eq_left lt]
      simp only [ha,hm,hx,bind_ok]
      change Std.bind (effect b i k x) _ = _
      rw [hu,bind_ok,kstep,bind_ok]; exact ht
    · rw [PathStep.run_append,ua,bind_ok]; exact ta
    · rw [List.foldl_append];exact tr
    · rw [List.foldl_append,part,List.range'_succ,List.forIn_cons,PlanCost.bind,up]
      rw [kv] at tp
      exact tp

theorem children_all {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (nodes : Buffer) (i j : Idx) (hi : i.val < 561)
    (children : Nodes) (hc : Valid children) (hj : j.val < children.length/4)
    (hlen : children.length ≤ 64) (h : Ready nodes children (4*j.val))
    (record : Recorded r e xs b.sink) :
    ∃ t : Builder Evaluation, ∃ cs : List Command,
      b.quad_loop0_loop0_loop0 eval nodes j i 0#usize = ok t ∧
      t.next = b.next ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (forIn [:4] PUnit.unit (childrenLoop children i.val j.val)).run (planned b.next xs) =
        (PUnit.unit,planned t.next (cs.foldl emit xs)) := by
  rw [_root_.Std.Legacy.Range.forIn_eq_forIn_range']
  exact children_ok b nodes i j 0#usize 4 hi children hc hj hlen rfl h record
end
end QuadStep
