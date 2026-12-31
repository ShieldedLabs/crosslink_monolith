module
public import DigestWindow.Fixed
@[expose] public section
namespace DigestWindow
open Aeneas Aeneas.Std Result ScalarBridge RustEval FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

def front (p : RustPaths.Path) : NativePlan.Flow Unit := do
  let msg ← NativePlan.call 0 48
  fill msg 4 (PathWords.limbs p.pk)
  NativePlan.withKey (key p) do
    let salt ← NativePlan.call (1 <<< 54) 32
    let inner ← NativePlan.call 0 32
    NativePlan.copy4 inner 0 salt
    NativePlan.copy4 inner 4 msg
    let digest ← NativePlan.call (2 <<< 54) 32
    NativePlan.copy4 digest 4 inner
    fill digest 14 (PathWords.limbs p.digest)

theorem front_eq (p : RustPaths.Path) (h : WordDigits.Valid p) :
    front p = NativePlan.front (NativePlan.keyOf (WordDigits.recovered p).1)
      (WordDigits.recovered p).1 (WordDigits.recovered p).2 := by
  simp only [front,pk_eq p h,key_eq p h,digest_eq p h,fill_eq,NativePlan.front]

theorem message_eq (p : RustPaths.Path) (h : WordDigits.Valid p) (l : Fin 3) :
    PathWords.limbs (WordDigits.message p l) =
      words 2 (ChainStep.hint (WordDigits.recovered p).2 l.val) := by
  rw [WordDigits.message_word p _ _ h,words]
  simp only [List.ofFn_succ,List.ofFn_zero,ChainStep.hint,low,List.drop_take,
    List.take_take,List.drop_drop]
  rfl

def ascent (p : RustPaths.Path) (x s : Nat × Nat) :
    NativePlan.Flow (ForInStep (Nat × Nat)) := do
  if h : x.2 < 3 then
    fill s.1 14 (PathWords.limbs (WordDigits.message p ⟨x.2,h⟩))
    let ds ← WordDigits.nativeDigit p x.2
    let rem := s.2 >>> x.1
    let node ← NativePlan.upper ds x.2 rem (s.2 % 2^x.1) x.1
    return .yield (node,rem)
  else
    fun _ => fail .panic

theorem ascent_ok (p : RustPaths.Path) (h : WordDigits.Valid p) (x : Nat × Nat) (hx : x.2 < 3) :
    ascent p x = WordDigits.ascent p x := by
  funext s
  simp only [ascent,WordDigits.ascent,dite_eq_left hx,message_eq p h,fill_eq]

theorem rises_ok (p : RustPaths.Path) (h : WordDigits.Valid p) (node tree : Nat) :
    forIn [8,8,14].zipIdx (node,tree) (ascent p) =
      forIn [8,8,14].zipIdx (node,tree) (WordDigits.ascent p) := by
  have same (xs : List (Nat × Nat)) (s : Nat × Nat) (hx : ∀ x ∈ xs,x.2 < 3) :
      forIn xs s (ascent p) = forIn xs s (WordDigits.ascent p) := by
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

def signature (p : RustPaths.Path) : NativePlan.Flow Unit := do
  front p
  let ht ← load (tree (path p))
  let roots ← forest (path p) ht
  let node ← NativePlan.crown ht roots
  let s ← forIn [8,8,14].zipIdx (node,ht) (ascent p)
  fill s.1 14 ((PathWords.limbs p.pk).drop 4)

theorem signature_eq (p : RustPaths.Path) (h : WordDigits.Valid p) :
    signature p = WordDigits.script p := by
  rw [←script_ok p h]
  simp only [signature,script,rises_ok p h,last_eq p h,fill_eq,front_eq p h]
end
end DigestWindow
