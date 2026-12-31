module
public import NativePlan.Upper
@[expose] public section
namespace NativePlan
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 400000

def ascent (hints : FlatSpec.Bytes) (x : Nat × Nat) (s : Nat × Nat) :
    Flow (ForInStep (Nat × Nat)) := do
  let data := ChainStep.hint hints x.2
  fixes s.1 14 2 data
  let ds := unrank (low 16 data)
  let rem := s.2 >>> x.1
  let node ← upper ds x.2 rem (s.2 % 2^x.1) x.1
  return .yield (node,rem)

theorem split_layer (key hints : FlatSpec.Bytes) (height l node tree : Nat) :
    layer key hints (height,l) (node,tree) = (do
      let data := ChainStep.hint hints l
      Algebra.fix node 14 2 data
      let leaf := tree % 2^height
      let rem := tree >>> height
      let result ← ChainStep.combine key (9*2^54+l*2^44+rem*2^22+leaf*256)
        (10*2^54+l*2^42+rem*2^20+leaf*64) (11*2^54+l*2^40+rem*2^18)
        leaf height (low 16 data)
      return .yield (result,rem)) := by
  funext p
  exact ChainStep.layer_run key hints height l node tree p

theorem ascent_ok {k : Key} {key : FlatSpec.Bytes} {n : Nat}
    (hk : matchesKey k key) (hints : FlatSpec.Bytes)
    (height l node tree : Nat)
    (hl : l < 3) (hr : tree >>> height < 2^22) (hh : height ≤ 14)
    (hi : node < 561) (hn : n+110+height ≤ 561) :
    Align (ascent hints (height,l) (node,tree))
      (layer key hints (height,l) (node,tree)) k k n (n+110+height)
      (fun z => ∃ v, z = .yield v ∧ v.1 < 561 ∧ v.2 = tree >>> height) := by
  have hf : tree % 2^height < 2^14 :=
    lt_of_lt_of_le (Nat.mod_lt _ (Nat.two_pow_pos _))
      (Nat.pow_le_pow_right (by decide) hh)
  simp only [ascent,split_layer]
  apply seq (fixes_ok node 14 2 (ChainStep.hint hints l) hi (by decide))
  intro _ _
  apply seq (upper_ok hk _ _ _ height (low 16 (ChainStep.hint hints l)) _ hl hr hf
    (by omega) (digits _) hn)
  intro i h
  exact unit _ ⟨_,rfl,h,rfl⟩

def rises (hints : FlatSpec.Bytes) (node tree : Nat) : Flow (Nat × Nat) :=
  forIn [8,8,14].zipIdx (node,tree) (ascent hints)

theorem rises_ok {k : Key} {key : FlatSpec.Bytes} (hk : matchesKey k key)
    (hints : FlatSpec.Bytes) (node tree : Nat) (hi : node < 561) (ht : tree < 2^30) :
    Align (rises hints node tree) (forIn [8,8,14].zipIdx (node,tree) (layer key hints))
      k k 201 561 (fun s => s.1 < 561) := by
  simp only [rises,List.zipIdx_cons,List.zipIdx_nil]
  apply seq_yield _ _ (ascent_ok hk hints 8 0 node tree (by decide)
    (by rw [Nat.shiftRight_eq_div_pow];omega) (by decide) hi
    (by decide : 201+110+8 ≤ 561))
  rintro ⟨i,s⟩ ⟨hi,rfl⟩
  apply seq_yield _ _ (ascent_ok hk hints 8 1 i (tree >>> 8) (by decide)
    (by simp only [Nat.shiftRight_eq_div_pow];omega) (by decide) hi
    (by decide : 319+110+8 ≤ 561))
  rintro ⟨j,s⟩ ⟨hj,rfl⟩
  apply seq_yield _ _ (ascent_ok hk hints 14 2 j ((tree >>> 8) >>> 8) (by decide)
    (by simp only [Nat.shiftRight_eq_div_pow];omega) (by decide) hj
    (by decide : 437+110+14 ≤ 561))
  rintro v ⟨hv,_⟩
  rw [List.forIn_nil,List.forIn_nil]
  exact unit v (p := fun x => x.1 < 561) hv
end
end NativePlan
