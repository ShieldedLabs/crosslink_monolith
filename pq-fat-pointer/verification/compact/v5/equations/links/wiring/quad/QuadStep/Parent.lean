module
public import QuadStep.Children
@[expose] public section
namespace QuadStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

def addr (base bits : U64) (j : Idx) := base ||| bits ||| UScalar.cast .U64 j

theorem counter (base l : U64) (j : Idx) (shift : U32)
    (align : 2^(shift.val+2) ∣ base.val) (hs : shift.val ≤ 4) (hl : l.val < 4)
    (hj : j.val < 2^shift.val) :
    ∃ bits, l <<< shift = ok bits ∧
      (addr base bits j).val = base.val + l.val * 2^shift.val + j.val := by
  obtain ⟨bits,hb,bv,_⟩ := RustYmm.of_spec (UScalar.ShiftLeft_spec l shift _
    (by change shift.val < 64;omega) rfl)
  have lt : l.val * 2^shift.val < 2^(shift.val+2) := by
    rw [Nat.pow_add,Nat.mul_comm]
    exact Nat.mul_lt_mul_of_pos_left hl (Nat.two_pow_pos _)
  have bound : l.val * 2^shift.val < 2^64 :=
    lt_trans lt (Nat.pow_lt_pow_right (by decide) (by omega))
  have jsmall : j.val < 2^64 := lt_trans hj (Nat.pow_lt_pow_right (by decide) (by omega))
  rw [Nat.shiftLeft_eq,show UScalar.size .U64 = 2^64 by scalar_tac,Nat.mod_eq_of_lt bound] at bv
  refine ⟨bits,hb,?_⟩
  have b1 : 2^shift.val ∣ base.val := dvd_trans (by rw [Nat.pow_add];exact dvd_mul_right _ _) align
  have b2 := Nat.dvd_add b1 (dvd_mul_left (2^shift.val) l.val)
  rw [addr,UScalar.val_or,UScalar.val_or,bv,PathStep.high_low _ _ _ align lt,
    UScalar.cast_val_mod_pow_of_inBounds_eq _ _ (by scalar_tac),PathStep.high_low _ _ _ b2 hj]

theorem parent_ok {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (nodes : Buffer) (j : Idx) (children ps : Nodes)
    (base l : U64) (shift : U32) (key : FlatSpec.Bytes)
    (hk : matchesKey b.key key) (hn : b.next.val < 561)
    (align : 2^(shift.val+2) ∣ base.val) (hs : shift.val ≤ 4) (hl : l.val < 4)
    (hc : Valid children) (hj : j.val < children.length/4)
    (hlen : children.length ≤ 64) (hj2 : children.length/4 ≤ 2^shift.val)
    (h : Ready nodes children (4*j.val)) (record : Recorded r e xs b.sink) :
    ∃ bits u t, ∃ cs : List Command,
      l <<< shift = ok bits ∧
      b.call eval (addr base bits j) 64#usize = ok (b.next,u) ∧
      u.quad_loop0_loop0_loop0 eval nodes j b.next 0#usize = ok t ∧
      t.next.val = b.next.val + 1 ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (parent key base.val shift.val l.val children j.val ps).run (planned b.next xs) =
        (.yield (some b.next.val::ps),planned t.next (cs.foldl emit xs)) := by
  obtain ⟨bits,hbits,bv⟩ := counter base l j shift align hs hl (lt_of_lt_of_le hj hj2)
  obtain ⟨u,as',hu,un,uk,ua,ur,up⟩ := call_correct (pass b) (addr base bits j)
    64#usize key hk hn (by decide) record
  obtain ⟨t,bs,ht,tn,tk,ta,tr,tp⟩ :=
    children_all (back u) nodes b.next j hn children hc hj hlen h ur
  refine ⟨bits,back u,t,as' ++ bs,hbits,?_,ht,?_,tk.trans uk,?_,?_,?_⟩
  · rw [call_eq,hu,bind_ok]; rfl
  · rw [tn]; exact un
  · change run b.sink as' = _ at ua
    rw [PathStep.run_append,ua,bind_ok];exact ta
  · rw [List.foldl_append]; exact tr
  · simp only [pass,bv,show (64#usize : Idx).val = 64 by rfl] at up
    simp only [back] at tp
    simp only [parent,PlanCost.bind,up,tp,PlanCost.ret,List.foldl_append]
end
end QuadStep
