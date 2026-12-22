module
public import QuadStep.Parent
@[expose] public section
namespace QuadStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 1200000

def Full (ps : Nodes) := none ∉ ps

theorem parents_ok {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (nodes : Buffer) (j n : Idx) (children ps : Nodes) (m : Nat)
    (base l : U64) (shift : U32) (key : FlatSpec.Bytes)
    (hk : matchesKey b.key key) (hn : b.next.val + m ≤ 561)
    (align : 2^(shift.val+2) ∣ base.val) (hs : shift.val ≤ 4) (hl : l.val < 4)
    (hc : Valid children) (hj : j.val + m = children.length/4) (hc' : n.val = children.length)
    (hlen : children.length ≤ 64) (hj2 : children.length/4 ≤ 2^shift.val)
    (h : Ready nodes children (4*j.val)) (record : Recorded r e xs b.sink)
    (hp : j.val = ps.length) (hp' : Valid ps.reverse) (hpf : Full ps)
    (ho : Ready nodes ps.reverse 0) :
    ∃ t buf cs out,
      b.quad_loop0_loop0 eval nodes base shift n l j = ok (t,buf) ∧
      t.next.val = b.next.val + m ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (forIn (List.range' j.val m) ps (parent key base.val shift.val l.val children)).run
        (planned b.next xs) = (out,planned t.next (cs.foldl emit xs)) ∧
      out.length = children.length/4 ∧ Valid out.reverse ∧ Full out ∧
      Ready buf out.reverse 0 := by
  induction m generalizing b nodes j ps xs with
  | zero =>
    obtain ⟨d,hd,dv⟩ := UScalar.div_spec n (by decide : (4#usize : Idx).val ≠ 0)
    change d.val = n.val/4 at dv
    have ge : ¬j < d := by rw [UScalar.lt_equiv]; omega
    refine ⟨b,nodes,[],ps,?_,rfl,rfl,rfl,record,?_,by omega,hp',hpf,ho⟩
    · rw [Builder.quad_loop0_loop0,hd,bind_ok,ite_eq_right ge]
    · simp only [List.range'_zero,List.forIn_nil,PlanCost.ret];rfl
  | succ m ih =>
    obtain ⟨d,hd,dv⟩ := UScalar.div_spec n (by decide : (4#usize : Idx).val ≠ 0)
    change d.val = n.val/4 at dv
    have lt : j < d := by rw [UScalar.lt_equiv]; omega
    have bn : b.next.val < 561 := by omega
    obtain ⟨bits,u,v,as',hb,hu,hv,vn,vk,va,vr,vp⟩ := parent_ok b nodes j children ps base l
      shift key hk bn align hs hl hc (by omega) hlen hj2 h record
    obtain ⟨hi,_⟩ := h (4*j.val) (by omega) (by omega)
    have hit : j.val < nodes.val.length := by omega
    obtain ⟨buf,hbuf,rfl⟩ := RustYmm.of_spec
      (Slice.update_spec nodes j (some b.next) hit)
    obtain ⟨j',jstep,jv⟩ := inc j (by omega)
    have keyOk : matchesKey v.key key := vk.symm ▸ hk
    have h' := keep nodes j (some b.next) children h
    rw [← jv] at h'
    have hpf' : Full (some b.next.val :: ps) := by simpa [Full] using hpf
    obtain ⟨t,z,bs,ys,ht,tn,tk,ta,tr,tp,ty,yg,yf,yo⟩ :=
      ih v _ j' (some b.next.val :: ps) keyOk (by omega) (by omega) h' vr
        (by rw [List.length_cons];omega) (push_valid b.next bn ps hp') hpf'
        (push nodes j b.next ps ho hp hit)
    refine ⟨t,z,as'++bs,ys,?_,by omega,tk.trans vk,?_,?_,?_,ty,yg,yf,yo⟩
    · unfold addr at hu
      rw [Builder.quad_loop0_loop0,hd,bind_ok,ite_eq_left lt]
      simp only [hb,lift,bind_ok,hu,jstep]
      change Std.bind (u.quad_loop0_loop0_loop0 eval nodes j b.next 0#usize) _ = _
      rw [hv,bind_ok,hbuf,bind_ok]; exact ht
    · rw [PathStep.run_append,va,bind_ok]; exact ta
    · rw [List.foldl_append];exact tr
    · rw [List.foldl_append,List.range'_succ,List.forIn_cons,PlanCost.bind,vp]
      rw [jv] at tp
      exact tp
end
end QuadStep
