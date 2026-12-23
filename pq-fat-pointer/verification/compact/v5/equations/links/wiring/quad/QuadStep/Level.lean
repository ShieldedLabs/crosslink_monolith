module
public import QuadStep.Parents
@[expose] public section
namespace QuadStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

theorem level_ok {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (nodes : Buffer) (n : Idx) (children : Nodes)
    (base l : U64) (shift : U32) (key : FlatSpec.Bytes)
    (hk : matchesKey b.key key) (hn : b.next.val + children.length/4 ≤ 561)
    (align : 2^(shift.val+2) ∣ base.val) (hs : shift.val ≤ 4) (hl : l.val < 4)
    (hc : Valid children) (hc' : n.val = children.length)
    (hlen : children.length ≤ 64) (hj2 : children.length/4 ≤ 2^shift.val)
    (h : Ready nodes children 0) (record : Recorded r e xs b.sink) :
    ∃ t buf cs out,
      b.quad_loop0_loop0 eval nodes base shift n l 0#usize = ok (t,buf) ∧
      t.next.val = b.next.val + children.length/4 ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (level key base.val shift.val l.val children).run
        (planned b.next xs) = (.yield out,planned t.next (cs.foldl emit xs)) ∧
      out.length = children.length/4 ∧ Valid out ∧ Full out ∧
      Ready buf out 0 := by
  have empty : Valid [].reverse := by
    intro i v hv
    simp [read] at hv
  have vac : Ready nodes [].reverse 0 := by intro i _ hi; simp at hi
  obtain ⟨t,buf,cs,out,ht,tn,tk,ta,tr,tp,ty,yg,yf,yo⟩ := parents_ok b nodes 0#usize n
    children [] (children.length/4) base l shift key hk hn align hs hl hc (Nat.zero_add _)
    hc' hlen hj2 h record rfl empty (by simp [Full]) vac
  refine ⟨t,buf,cs,out.reverse,ht,tn,tk,ta,tr,?_,by simpa using ty,yg,?_,yo⟩
  · simp only [show (0#usize : Idx).val = 0 by rfl] at tp
    simp [level,_root_.Std.Legacy.Range.forIn_eq_forIn_range',
      _root_.Std.Legacy.Range.size,tp]
    rfl
  · simpa [Full] using yf

theorem quarter (n : Nat) : 4^(n+1)/4 = 4^n := by
  rw [Nat.pow_succ,Nat.mul_div_cancel _ (by decide)]

theorem levels_ok {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (nodes : Buffer) (n : Idx) (children : Nodes) (d : Nat)
    (base l : U64) (shift : U32) (key : FlatSpec.Bytes)
    (hk : matchesKey b.key key) (hn : b.next.val + cost children.length d ≤ 561)
    (align : 2^(shift.val+2) ∣ base.val) (hs : shift.val ≤ 4) (hl : l.val+d ≤ 4)
    (hc : Valid children) (hc' : n.val = children.length) (hd : children.length = 4^d)
    (hen : children.length ≤ 64) (hj : children.length/4 ≤ 2^shift.val)
    (h : Ready nodes children 0) (record : Recorded r e xs b.sink) :
    ∃ t buf cs out,
      b.quad_loop0 eval nodes base shift n l = ok (t,buf) ∧
      t.next.val = b.next.val + cost children.length d ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (forIn (List.range' l.val d) children (level key base.val shift.val)).run
        (planned b.next xs) = (out,planned t.next (cs.foldl emit xs)) ∧
      out.length = 1 ∧ Valid out ∧ (0 < d ∨ Full children → Full out) ∧
      Ready buf out 0 := by
  induction d generalizing b nodes n children l xs with
  | zero =>
    have ge : ¬n > 1#usize := by change ¬n.val > 1;rw [hc',hd];decide
    refine ⟨b,nodes,[],children,?_,rfl,rfl,rfl,record,?_,hd,hc,by simp,h⟩
    · rw [Builder.quad_loop0,ite_eq_right ge]
    · simp only [List.range'_zero,List.forIn_nil,PlanCost.ret];rfl
  | succ d ih =>
    rw [cost] at hn
    obtain ⟨u,buf,as',ps,hu,un,uk,ua,ur,up,uy,ug,uf,uo⟩ := level_ok b nodes n children
      base l shift key hk (by omega) align hs (by omega) hc hc' hen hj h record
    obtain ⟨n',hn',nv⟩ := UScalar.div_spec n (by decide : (4#usize : Idx).val ≠ 0)
    change n'.val = n.val/4 at nv
    have bnd : l.val+(1#u64 : U64).val ≤ UScalar.max .U64 := by scalar_tac
    obtain ⟨l',hl',lv⟩ := RustYmm.of_spec (UScalar.add_spec bnd)
    change l'.val = l.val+1 at lv
    have keyOk : matchesKey u.key key := uk.symm ▸ hk
    have hd' : ps.length = 4^d := by rw [uy,hd,quarter]
    obtain ⟨t,z,bs,ys,ht,tn,tk,ta,tr,tp,ty,yg,yf,yo⟩ := ih u buf n' ps l' keyOk
      (by rw [uy,un];omega) (by omega) ug (by omega) hd' (by omega) (by omega) uo ur
    refine ⟨t,z,as'++bs,ys,?_,?_,tk.trans uk,?_,?_,?_,ty,yg,fun _ => yf (.inr uf),yo⟩
    · have lt : n > 1#usize := by
        change n.val > 1
        rw [hc',hd,Nat.pow_succ]
        have := Nat.pow_pos (by decide : 0 < 4) (n := d)
        omega
      rw [Builder.quad_loop0,ite_eq_left lt,hu,bind_ok]
      change Std.bind (n / 4#usize) _ = _
      rw [hn',bind_ok,hl',bind_ok]
      exact ht
    · rw [tn,uy,un,cost,Nat.add_assoc]
    · rw [PathStep.run_append,ua,bind_ok];exact ta
    · rw [List.foldl_append];exact tr
    · rw [List.foldl_append,List.range'_succ,List.forIn_cons,PlanCost.bind,up]
      rw [lv] at tp
      exact tp
end
end QuadStep
