module
public import RustSignature.Upper
public import RustSignature.Forest
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 700000


variable {A : Type}
theorem pair_exec (i : Idx) (a b : U64) (t : State) (k : Unit → State → Result A) :
    exec (DigestWindow.fill i.val 14 [a.val,b.val]) t k =
      (do let u ← eval.fix t.sink i 14#usize a
          let v ← eval.fix u i 15#usize b
          k () {t with sink := v}) := by
  have i14 : NativePlan.idx 14 = 14#usize := idx_val 14#usize
  have i15 : NativePlan.idx 15 = 15#usize := idx_val 15#usize
  rw [whole,show [a.val,b.val].length = 2 by rfl,split]
  have first : NativePlan.word ([a.val,b.val][0]?.getD 0) = a := word_val _
  have second : NativePlan.word ([a.val,b.val][1]?.getD 0) = b := word_val _
  simp only [first,Nat.add_zero,i14,split,second,show 14+1=15 by rfl,i15,empty]

theorem digit (p : RustPaths.Path) (l : Nat) (h : l < 3) (b : State)
    (k : ChainStep.Digits → State → Result A) :
    exec (WordDigits.nativeDigit p l) b k =
      (do let ds ← WordDigits.pair (WordDigits.firstWord (WordDigits.message p ⟨l,h⟩))
            (WordDigits.lastWord (WordDigits.message p ⟨l,h⟩))
          k ds b) := by
  simp only [exec,WordDigits.nativeDigit,StateT.run,dite_eq_left h,Std.bind_assoc,bind_ok];rfl

theorem read_message (p : RustPaths.Path) (i : Idx) (hi : i.val < 3) :
    Std.Array.index_usize p.messages i = ok (WordDigits.message p ⟨i.val,hi⟩) :=
  RustEval.ix _ _ hi

theorem read_a (m : WordDigits.Message) :
    Std.Array.index_usize m 0#usize = ok (WordDigits.firstWord m) := RustEval.ix _ _ (by decide)
theorem read_b (m : WordDigits.Message) :
    Std.Array.index_usize m 1#usize = ok (WordDigits.lastWord m) := RustEval.ix _ _ (by decide)

abbrev Heights := Vec 3#usize U32

inductive Climb (hs : Heights) : Nat → List (Nat × Nat) → Prop where
  | done : Climb hs 3 []
  | step {i : Nat} {xs : List (Nat × Nat)} (u : U32) (hi : i < 3)
      (he : RustEval.get hs ⟨i,hi⟩ = u) (hu : u.val < 16) (tail : Climb hs (i+1) xs) :
      Climb hs i ((u.val,i)::xs)

def heights : Heights := Std.Array.make 3#usize [8#u32,8#u32,14#u32]

theorem climb : Climb heights 0 [8,8,14].zipIdx := by
  exact .step 8#u32 (by decide) rfl (by decide)
    (.step 8#u32 (by decide) rfl (by decide)
      (.step 14#u32 (by decide) rfl (by decide) .done))
end
end RustSignature
