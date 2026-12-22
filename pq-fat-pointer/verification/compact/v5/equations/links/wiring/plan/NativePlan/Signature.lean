module
public import NativePlan.Crown
public import NativePlan.Front
public import NativePlan.Layer
@[expose] public section
namespace NativePlan
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

def keyOf (bs : FlatSpec.Bytes) : Key :=
  Std.Array.from (List.ofFn (fun j : Fin 4 => word (low 8 (bs.drop (8*j.val)))))
    (by rw [List.length_ofFn];rfl)

theorem key_ok (bs : FlatSpec.Bytes) : matchesKey (keyOf bs) bs := by
  intro j
  simp only [RustEval.get,keyOf,Std.Array.from_val,List.getElem_ofFn]
  exact word_eq _ (low_bound _)

def script (pk hints : FlatSpec.Bytes) : Flow Unit := do
  front (keyOf pk) pk hints
  let packed := low 32 hints
  let ht := packed >>> 176 % 2^30
  let roots ← forest packed ht
  let node ← crown ht roots
  let s ← rises hints node ht
  fixes s.1 14 2 (pk.drop 32)

theorem split_signature (id pk hints : FlatSpec.Bytes) :
    Algebra.signature id pk hints = (do
      specFront id pk hints
      let packed := low 32 hints
      let ht := packed >>> 176 % 2^30
      let roots ← forIn [:16] [] (fors pk packed ht)
      let node ← Algebra.quad pk roots.reverse (7*2^54+ht*16) 2 2
      let s ← forIn [8,8,14].zipIdx (node,ht) (layer pk hints)
      Algebra.fix s.1 14 2 (pk.drop 32)) := by
  rw [signature_eq]
  simp only [specFront,bind_assoc]

theorem signature_ok (id pk hints : FlatSpec.Bytes) :
    Align (script pk hints) (Algebra.signature id pk hints)
      (keyOf id) (keyOf pk) 0 561 (fun _ => True) := by
  have ht := Nat.mod_lt ((low 32 hints) >>> 176) (Nat.two_pow_pos 30)
  simp only [script,split_signature]
  apply seq (front_ok (key_ok id) (key_ok pk) hints)
  intro _ _
  apply seq (roots_ok (key_ok pk) (low 32 hints) _ ht)
  rintro roots ⟨hv,hl⟩
  apply seq (crown_ok (key_ok pk) _ ht roots hv hl)
  intro node hi
  apply seq (rises_ok (key_ok pk) hints node _ hi ht)
  intro s hs
  exact fixes_ok s.1 14 2 (pk.drop 32) hs (by decide)
end
end NativePlan
