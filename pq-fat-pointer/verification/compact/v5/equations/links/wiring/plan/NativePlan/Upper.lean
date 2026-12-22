module
public import NativePlan.Fixed
@[expose] public section
namespace NativePlan
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 400000

def unrank (x : Nat) : ChainStep.Digits :=
  Std.Array.from ((FatPointer.Wots.digits x).map byte)
    (by rw [List.length_map,(FatPointer.Wots.digits_cost x).1];rfl)

theorem digits (x : Nat) : ChainStep.digits (unrank x) = FatPointer.Wots.digits x := by
  rw [ChainStep.digits,unrank,Std.Array.from_val,List.map_map]
  refine (List.map_congr_left (g := id) ?_).trans (by simp)
  exact fun v hv => byte_eq _ (ChainStep.digit_bound _ v hv)

def chainBuilder (u : Machine) : ChainStep.Builder Evaluation := ⟨u.sink,u.key,u.next⟩

def upper (ds : ChainStep.Digits) (l rem leaf height : Nat) : Flow Nat := fun b => do
  let t ← ChainStep.upper (chainBuilder b) ds
    (word (9 <<< 54 ||| l <<< 44 ||| rem <<< 22 ||| leaf <<< 8))
    (word (10 <<< 54 ||| l <<< 42 ||| rem <<< 20 ||| leaf <<< 6))
    (word (11 <<< 54 ||| l <<< 40 ||| rem <<< 18))
    (word leaf) (PathStep.number height)
  ok (t.1.val, PathStep.pass t.2)

theorem upper_ok {k : Key} {key : FlatSpec.Bytes} {n : Nat}
    (hk : matchesKey k key) (l rem leaf height x : Nat) (ds : ChainStep.Digits)
    (hl : l < 3) (hr : rem < 2^22) (hf : leaf < 2^14) (hh : height < 16)
    (hd : ChainStep.digits ds = FatPointer.Wots.digits x)
    (hn : n+110+height ≤ 561) :
    Align (upper ds l rem leaf height)
      (ChainStep.combine key (9*2^54+l*2^44+rem*2^22+leaf*256)
        (10*2^54+l*2^42+rem*2^20+leaf*64) (11*2^54+l*2^40+rem*2^18) leaf height x)
      k k n (n+110+height) (fun i => i < 561) := by
  intro r e xs b bk bn record
  obtain ⟨ba,ha,bv⟩ := ChainStep.base_address l rem leaf hl hr hf
  obtain ⟨qa,hq,qv⟩ := QuadStep.tree_base l rem leaf hl hr hf
  obtain ⟨ta,ht,tv⟩ := PathStep.tree_base l rem hl hr
  have he := PathStep.number_eq height hh
  have fe := word_eq leaf (by omega)
  have be := word_eq _ bv
  have qe := word_eq _ qv
  have te := word_eq _ tv
  obtain ⟨i,t,cs,hu,hi,tn,tk,ua,ur,up⟩ :=
    ChainStep.upper_correct (chainBuilder b)
      (word (9*2^54+l*2^44+rem*2^22+leaf*256))
      (word (10*2^54+l*2^42+rem*2^20+leaf*64))
      (word (11*2^54+l*2^40+rem*2^18)) (word leaf) (PathStep.number height) ds x key
      (by change matchesKey b.key key;rw [bk];exact hk)
      (by rw [be];exact ha) (by rw [qe];exact hq) (by rw [te];exact ht)
      (by rw [fe];exact hf) (by rw [he];exact hh) hd
      (by rw [he];change b.next.val+110+height ≤ 561;omega) record
  rw [be,qe,te,fe,he] at up
  refine ⟨i.val,PathStep.pass t,cs,?_,hi,?_,tk.trans bk,ua,ur,up⟩
  · simp only [upper,StateT.run,ba,qa,ta,hu,bind_ok]
  · simp only [PathStep.pass,tn,chainBuilder,bn,he]
end
end NativePlan
