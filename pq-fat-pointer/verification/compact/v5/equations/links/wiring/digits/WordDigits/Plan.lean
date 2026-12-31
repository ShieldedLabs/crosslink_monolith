module
public import WordDigits.Pair
@[expose] public section
namespace WordDigits
open Aeneas Aeneas.Std Result ScalarBridge RustEval FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 600000

def recovered (p : RustPaths.Path) := PathReader.recover (PathVector.project p)
def Valid (p : RustPaths.Path) :=
  PathVector.project p = PathReader.decode (recovered p).1 (recovered p).2

theorem admitted (ctx : RustInstance.Instance) (i : Input)
    (h : NativeInstance.Matches ctx i) :
    ∀ p ∈ ctx.paths.val, Valid p := by
  have eq : PathVector.view ctx.paths = (PathVector.view ctx.paths).map
      (fun x => PathReader.decode (PathReader.recover x).1 (PathReader.recover x).2) := by
    rw [show (PathVector.view ctx.paths).map _ =
      ((PathVector.view ctx.paths).map PathReader.recover).map
      (fun z => PathReader.decode z.1 z.2) from by rw [List.map_map];rfl]
    rw [h.ordered,h.paths,PathReader.expected]
  rw [PathVector.view,List.map_map] at eq
  exact List.map_inj_left.mp eq

def nativeDigit (p : RustPaths.Path) (l : Nat) : NativePlan.Flow Slots := fun b => do
  if h : l < 3 then
    let m := message p ⟨l,h⟩
    let ds ← pair (firstWord m) (lastWord m)
    ok (ds,b)
  else fail .panic

theorem nativeDigit_ok (p : RustPaths.Path) (h : Valid p) (l : Nat) (hl : l < 3) :
    nativeDigit p l = pure (NativePlan.unrank (low 16 (ChainStep.hint (recovered p).2 l))) := by
  funext b
  have eq := message_pair p _ _ h ⟨l,hl⟩
  simp only [nativeDigit,dite_eq_left hl,eq,bind_ok];rfl

def ascent (p : RustPaths.Path) (x s : Nat × Nat) :
    NativePlan.Flow (ForInStep (Nat × Nat)) := do
  let bytes := ChainStep.hint (recovered p).2 x.2
  NativePlan.fixes s.1 14 2 bytes
  let ds ← nativeDigit p x.2
  let rem := s.2 >>> x.1
  let node ← NativePlan.upper ds x.2 rem (s.2 % 2^x.1) x.1
  return .yield (node,rem)

theorem ascent_ok (p : RustPaths.Path) (h : Valid p) (x : Nat × Nat) (hx : x.2 < 3) :
    ascent p x = NativePlan.ascent (recovered p).2 x := by
  funext s
  simp only [ascent,NativePlan.ascent,nativeDigit_ok p h _ hx,pure_bind]

theorem rises_ok (p : RustPaths.Path) (h : Valid p) (node tree : Nat) :
    forIn [8,8,14].zipIdx (node,tree) (ascent p) =
      NativePlan.rises (recovered p).2 node tree := by
  have same (xs : List (Nat × Nat)) (s : Nat × Nat) (hx : ∀ x ∈ xs,x.2 < 3) :
      forIn xs s (ascent p) = forIn xs s (NativePlan.ascent (recovered p).2) := by
    induction xs generalizing s with
    | nil => simp
    | cons x xs ih =>
      have hi := ih (hx := fun y hy => hx y (by simp [hy]))
      rw [List.forIn_cons,List.forIn_cons,ascent_ok p h x (hx x (by simp))]
      congr 1
      funext v;cases v
      · rfl
      · exact hi _
  exact same _ _ (by simp [List.zipIdx_cons])

def script (p : RustPaths.Path) : NativePlan.Flow Unit := do
  let pk := (recovered p).1
  let hints := (recovered p).2
  NativePlan.front (NativePlan.keyOf pk) pk hints
  let packed := low 32 hints
  let ht := packed >>> 176 % 2^30
  let roots ← NativePlan.forest packed ht
  let node ← NativePlan.crown ht roots
  let s ← forIn [8,8,14].zipIdx (node,ht) (ascent p)
  NativePlan.fixes s.1 14 2 (pk.drop 32)

theorem script_ok (p : RustPaths.Path) (h : Valid p) :
    script p = NativePlan.script (recovered p).1 (recovered p).2 := by
  simp only [script,NativePlan.script,rises_ok p h]
end
end WordDigits
