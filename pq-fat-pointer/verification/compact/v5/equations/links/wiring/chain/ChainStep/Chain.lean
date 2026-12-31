module
public import ChainStep.Inner
@[expose] public section
namespace ChainStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

theorem start (ds : Digits) (c : Idx) (hc : c.val < 64)
    (d : Nat) (rest : List Nat) (hd : (digits ds).drop c.val = d :: rest)
    (h : d ≤ 4) :
    ∃ digit j, Std.Array.index_usize ds c = ok digit ∧
      4#u64 - core.convert.num.FromU64U8.from digit = ok j ∧ j.val = 4-d := by
  have hi : c.val < ds.val.length := by rw [ds.property];exact hc
  obtain ⟨v,hv,rfl⟩ := RustYmm.of_spec (Std.Array.index_usize_spec ds c hi)
  have e : ((digits ds).drop c.val)[0]? = some d := by rw [hd];rfl
  rw [digits,List.getElem?_drop,Nat.add_zero,List.getElem?_map,List.getElem?_eq_getElem hi] at e
  have eq : (core.convert.num.FromU64U8.from ds.val[c.val]).val = d := by
    change (ds.val[c.val].bv.setWidth 64).toNat = _
    have hh : ds.val[c.val].val = d := Option.some.inj e
    rw [BitVec.toNat_setWidth,UScalar.bv_toNat,hh,Nat.mod_eq_of_lt (by omega)]
  have hsub : (core.convert.num.FromU64U8.from ds.val[c.val]).val ≤ (4#u64:U64).val :=
    eq.symm ▸ h
  obtain ⟨j,hj,jv,_⟩ := RustYmm.of_spec (UScalar.sub_spec hsub)
  refine ⟨_,j,hv,hj,?_⟩
  rw [eq] at jv
  exact jv

theorem chain_ok {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (base : U64) (c : Idx) (hs : Heads) (ds : Digits)
    (key : FlatSpec.Bytes) (hk : matchesKey b.key key)
    (align : 256 ∣ base.val) (hc : c.val < 64)
    (d : Nat) (rest : List Nat) (hd : (digits ds).drop c.val = d :: rest)
    (h : d ≤ 4) (hn : b.next.val+d ≤ 561)
    (ps qs : Nodes) (hp : ps.length = c.val)
    (hh : decode hs = ps.reverse ++ none::qs)
    (record : Recorded r e xs b.sink) :
    ∃ digit j t buf cs y,
      Std.Array.index_usize ds c = ok digit ∧
      4#u64 - core.convert.num.FromU64U8.from digit = ok j ∧
      b.chains_loop0_loop0 eval base hs c j = ok (t,buf) ∧
      t.next.val = b.next.val + d ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (chain key base.val (d,c.val) ps).run (planned b.next xs) =
        (.yield (y::ps),planned t.next (cs.foldl emit xs)) ∧
      good y ∧ decode buf = (y::ps).reverse ++ qs := by
  obtain ⟨v,j,hv,hj,jv⟩ := start ds c hc d rest hd h
  obtain ⟨t,buf,cs,y,ht,tn,tk,ta,tr,tp,yg,yo⟩ :=
    steps b base j c hs key hk align hc d (by omega) hn ps.reverse qs none
      (by simp [good]) (by simpa) hh record
  refine ⟨v,j,t,buf,cs,y,hv,hj,ht,tn,tk,ta,tr,?_,yg,?_⟩
  · rw [jv] at tp
    simp only [chain,PlanCost.bind,PlanCost.ret,
      _root_.Std.Legacy.Range.forIn_eq_forIn_range',_root_.Std.Legacy.Range.size]
    simp only [Nat.add_one_sub_one,Nat.div_one,show 4-(4-d) = d by omega,tp]
  · simpa using yo
end
end ChainStep
