module
public import QuadStep.Base
@[expose] public section
namespace QuadStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

def effect (b : Builder Evaluation) (i k : Idx) (x : Option Idx) :
    Result (Builder Evaluation) :=
  match x with
  | none => ok b
  | some prev => do
    let m ← 2#usize * k
    let n ← 4#usize + m
    let t ← eval.copy b.sink i n prev 2#usize
    ok { b with sink := t }

theorem effect_ok {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (i j k : Idx) (hi : i.val < 561) (hk : k.val < 4)
    (children : Nodes) (hc : Valid children)
    (x : Option Idx) (hx : x.map (fun y => y.val) = read children (4*j.val+k.val))
    (record : Recorded r e xs b.sink) :
    ∃ t : Builder Evaluation, ∃ cs : List Command,
      effect b i k x = ok t ∧ t.next = b.next ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (childrenLoop children i.val j.val k.val PUnit.unit).run (planned b.next xs) =
        (.yield PUnit.unit,planned t.next (cs.foldl emit xs)) := by
  unfold read at hx
  cases x with
  | none =>
    refine ⟨b,[],rfl,rfl,rfl,rfl,record,?_⟩
    rw [childrenLoop,←hx];rfl
  | some prev =>
    have hp : prev.val < 561 := hc _ prev.val hx.symm
    have bm : (2#usize : Idx).val*k.val ≤ UScalar.max .Usize := by scalar_tac
    obtain ⟨m,hm,vm⟩ := RustYmm.of_spec (UScalar.mul_spec bm)
    change m.val = 2*k.val at vm
    have ba : (4#usize : Idx).val+m.val ≤ UScalar.max .Usize := by scalar_tac
    obtain ⟨n,hn,vn⟩ := RustYmm.of_spec (UScalar.add_spec ba)
    change n.val = 4+m.val at vn
    rw [vm] at vn
    have hbound : n.val+2 ≤ 18 := by omega
    obtain ⟨s,hs,hr⟩ := copy_ok record i n prev 2#usize hi hp (by decide) hbound
    let cmd := Command.copy i n prev 2#usize hi hp (by decide) hbound
    refine ⟨{b with sink := s},[cmd],?_,rfl,rfl,?_,hr,?_⟩
    · simp only [effect,hm,hn,bind_ok,eval,hs]
    · rw [run]
      change Std.bind (apply_copy b.sink i n prev 2#usize) _ = _
      rw [hs,bind_ok,run]
    · rw [childrenLoop,←hx]
      simp only [Option.map_some,PlanCost.bind,PlanCost.ret,←vn,
        PathStep.copied _ _ _ _ hi hp hbound]
      rfl

theorem inc (i : Idx) (hi : i.val ≤ 64) :
    ∃ t, i + 1#usize = ok t ∧ t.val = i.val + 1 := by
  have b : i.val+(1#usize : Idx).val ≤ UScalar.max .Usize := by scalar_tac
  exact RustYmm.of_spec (UScalar.add_spec b)

theorem get (nodes : Buffer) (children : Nodes) (j k : Idx)
    (hj : j.val < children.length/4) (hlen : children.length ≤ 64)
    (hk : k.val < 4) (h : Ready nodes children (4*j.val)) :
    ∃ a m x, 4#usize * j = ok a ∧ a+k = ok m ∧ Slice.index_usize nodes m = ok x ∧
      x.map (fun y => y.val) = read children (4*j.val+k.val) := by
  have bm : (4#usize : Idx).val*j.val ≤ UScalar.max .Usize := by scalar_tac
  obtain ⟨a,ha,va⟩ := RustYmm.of_spec (UScalar.mul_spec bm)
  change a.val = 4*j.val at va
  have ba : a.val+k.val ≤ UScalar.max .Usize := by scalar_tac
  obtain ⟨m,hm,vm⟩ := RustYmm.of_spec (UScalar.add_spec ba)
  rw [va] at vm
  obtain ⟨him,hr⟩ := h m.val (by omega) (by omega)
  obtain ⟨x,hx,hxe⟩ := RustYmm.of_spec (Slice.index_usize_spec nodes m him)
  refine ⟨a,m,x,ha,hm,hx,?_⟩
  rw [hxe,←vm]
  exact hr
end
end QuadStep
