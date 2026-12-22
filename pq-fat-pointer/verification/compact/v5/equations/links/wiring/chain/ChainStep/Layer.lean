module
public import ChainStep.Combine
public import QuadStep.Addresses
public import PathStep.Addresses
@[expose] public section
namespace ChainStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

def hint (hints : FlatSpec.Bytes) (l : Nat) := (hints.drop (32+16*l)).take 16

theorem layer_run (key hints : FlatSpec.Bytes) (height l node tree : Nat) (p : Algebra.Plan) :
    (layer key hints (height,l) (node,tree)).run p =
      let leaf := tree % 2^height
      let rem := tree >>> height
      let u := (Algebra.fix node 14 2 (hint hints l)).run p
      let v := (combine key (9*2^54+l*2^44+rem*2^22+leaf*256)
        (10*2^54+l*2^42+rem*2^20+leaf*64) (11*2^54+l*2^40+rem*2^18)
        leaf height (FlatProtocol.low 16 (hint hints l))).run u.2
      (.yield (v.1,rem),v.2) := by
  simp only [layer,hint,combine,PlanCost.bind,PlanCost.ret]

theorem layer_tail {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (base qbase tbase leaf : U64) (height : U32) (ds : Digits)
    (key hints : FlatSpec.Bytes) (l node tree : Nat) (p : Algebra.Plan)
    (hk : matchesKey b.key key) (hl : l < 3)
    (hr : tree >>> height.val < 2^22) (hh : height.val ≤ 14)
    (baseEq : base.val = (9 <<< 54 ||| l <<< 44 ||| (tree >>> height.val) <<< 22 ||| leaf.val <<< 8))
    (qEq : qbase.val = (10 <<< 54 ||| l <<< 42 ||| (tree >>> height.val) <<< 20 ||| leaf.val <<< 6))
    (tEq : tbase.val = (11 <<< 54 ||| l <<< 40 ||| (tree >>> height.val) <<< 18))
    (leafEq : leaf.val = tree % 2^height.val)
    (hd : digits ds = FatPointer.Wots.digits (FlatProtocol.low 16 (hint hints l)))
    (front : (Algebra.fix node 14 2 (hint hints l)).run p = ((),planned b.next xs))
    (hn : b.next.val+110+height.val ≤ 561)
    (record : Recorded r e xs b.sink) :
    ∃ i t cs,
      upper b ds base qbase tbase leaf height = ok (i,t) ∧ i.val < 561 ∧
      t.next.val = b.next.val + 110 + height.val ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (layer key hints (height.val,l) (node,tree)).run p =
        (.yield (i.val,tree >>> height.val),planned t.next (cs.foldl emit xs)) := by
  have hf : leaf.val < 2^14 := by
    rw [leafEq]
    exact lt_of_lt_of_le (Nat.mod_lt _ (Nat.two_pow_pos _))
      (Nat.pow_le_pow_right (by decide) hh)
  obtain ⟨a,ha,_⟩ := base_address _ _ _ hl hr hf
  obtain ⟨q,hq,_⟩ := QuadStep.tree_base _ _ _ hl hr hf
  obtain ⟨z,hz,_⟩ := PathStep.tree_base _ _ hl hr
  rw [a] at baseEq
  rw [q] at qEq
  rw [z] at tEq
  obtain ⟨i,t,cs,ht,hi,tn,tk,ta,tr,tp⟩ :=
    upper_correct b base qbase tbase leaf height ds _ key hk (by rw [baseEq];exact ha)
      (by rw [qEq];exact hq) (by rw [tEq];exact hz) hf (by omega) hd hn record
  refine ⟨i,t,cs,ht,hi,tn,tk,ta,tr,?_⟩
  rw [baseEq,qEq,tEq,leafEq] at tp
  simp only [layer_run,front,tp]
end
end ChainStep
