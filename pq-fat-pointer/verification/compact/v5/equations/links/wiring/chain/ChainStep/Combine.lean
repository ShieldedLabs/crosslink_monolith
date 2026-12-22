module
public import ChainStep.Correct
@[expose] public section
namespace ChainStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

def toQuad (u : Builder Evaluation) : QuadStep.Builder Evaluation := ⟨u.sink,u.key,u.next⟩
def toPath (u : QuadStep.Builder Evaluation) : PathStep.Builder Evaluation := ⟨u.sink,u.key,u.next⟩

theorem call_number (key : FlatSpec.Bytes) (addr : Nat) (p : Algebra.Plan) :
    ((Algebra.call key addr 32).run p).1 = p.count := by
  cases p
  rw [←RustCall.callWith_eq,RustCall.call_model _ _ _ _ _ _ (by omega) (by omega)]

theorem remaining_bound (key : FlatSpec.Bytes) (prev idx base shift h n : Nat)
    (p : Algebra.Plan) (hn : p.count+n ≤ 561) (hp : prev < 561) :
    ((PathStep.remaining key prev idx base shift h n).run p).1 < 561 := by
  induction n generalizing p prev h with
  | zero => simp [PathStep.remaining];exact hp
  | succ n ih =>
    rw [PathStep.remaining_cons]
    apply ih
    · simp only [PathStep.layer,PlanCost.bind,PlanCost.ret,copied,called _ _ _ (by decide : 32 ≤ 64)]
      omega
    · simp only [PathStep.layer,PlanCost.bind,PlanCost.ret,call_number];omega

theorem path_bound (key : FlatSpec.Bytes) (prev idx base shift n : Nat)
    (p : Algebra.Plan) (hn : p.count+n ≤ 561) (hp : prev < 561) :
    ((Algebra.path key prev idx base shift n).run p).1 < 561 := by
  rw [PathStep.path_eq];exact remaining_bound key _ _ _ _ _ _ p hn hp

def combine (key : FlatSpec.Bytes) (base qbase tbase leaf height x : Nat) :
    Algebra.Build Nat := do
  let heads ← forIn (FatPointer.Wots.digits x).zipIdx [] (chain key base)
  let node ← Algebra.quad key heads.reverse qbase 4 3
  Algebra.path key node leaf tbase 14 height

def upper (b : Builder Evaluation) (ds : Digits) (base qbase tbase leaf : U64) (height : U32) :
    Result (Idx × PathStep.Builder Evaluation) := do
  let r ← root eval b ds base
  let q ← QuadStep.root QuadStep.eval (toQuad r.2) (Std.Array.to_slice r.1) qbase 4#u32
  PathStep.walk (toPath q.2.1) q.1 leaf tbase 14#u32 0 height.val

theorem upper_correct {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (base qbase tbase leaf : U64) (height : U32) (ds : Digits) (x : Nat) (key : FlatSpec.Bytes)
    (hk : matchesKey b.key key) (align : 256 ∣ base.val)
    (qalign : 64 ∣ qbase.val) (talign : 2^18 ∣ tbase.val)
    (hleaf : leaf.val < 2^14) (hh : height.val < 16)
    (hd : digits ds = FatPointer.Wots.digits x) (hn : b.next.val+110+height.val ≤ 561)
    (record : Recorded r e xs b.sink) :
    ∃ i t cs,
      upper b ds base qbase tbase leaf height = ok (i,t) ∧ i.val < 561 ∧
      t.next.val = b.next.val + 110 + height.val ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (combine key base.val qbase.val tbase.val leaf.val height.val x).run
        (planned b.next xs) = (i.val,planned t.next (cs.foldl emit xs)) := by
  obtain ⟨buf,u,as',out,hu,un,uk,ua,ur,up,yg,yo⟩ :=
    chains_correct b base ds x key hk align hd (by omega) record
  have hk1 : matchesKey u.key key := uk.symm ▸ hk
  have hlen : (Std.Array.to_slice buf).val.length = 64 := by
    rw [Std.Array.val_to_slice,buf.property];rfl
  have hcost : cost (Std.Array.to_slice buf).val.length 3 = 21 := by
    rw [hlen];decide
  obtain ⟨q,v,_,bs,hv,qv,vn,vk,va,vr,vp⟩ :=
    QuadStep.quad_correct (toQuad u) _ 3 qbase 4#u32 key hk1
      (by rw [hcost];unfold toQuad;simp only;omega) qalign (by decide)
      (by decide) (by decide) yg hlen (by rw [hlen];decide) ur
  rw [hcost] at vn
  simp only [toQuad,yo,show (4#u32:U32).val = 4 by rfl] at vp vn vk va
  have hk2 : matchesKey v.key key := vk.symm ▸ hk1
  have hsum : v.next.val = b.next.val+110 := by omega
  obtain ⟨i,t,cs,ht,tn,tk,ta,tr,tp⟩ :=
    PathStep.path_correct (toPath v) q leaf tbase 14#u32 height key hk2 talign
      (by decide) hh hleaf (by change v.next.val+height.val ≤ 561;omega) qv vr
  simp only [toPath,show (14#u32:U32).val = 14 by rfl] at tp tn tk ta
  have ilt := path_bound key q.val leaf.val tbase.val 14 height.val
    (planned v.next (bs.foldl emit (as'.foldl emit xs)))
    (by change v.next.val+height.val ≤ 561;omega) qv
  rw [tp] at ilt
  refine ⟨i,t,as' ++ bs ++ cs,?_,ilt,by omega,tk.trans (vk.trans uk),?_,?_,?_⟩
  · simp only [upper,hu,bind_ok,hv,ht]
  · rw [PathStep.run_append,PathStep.run_append,ua,bind_ok,va,bind_ok];exact ta
  · rw [List.foldl_append,List.foldl_append];exact tr
  · simp only [combine,PlanCost.bind,up,vp,List.foldl_append,tp]
end
end ChainStep
