module
public import RustField.Unit
public import RustSquare.Funs
@[expose] public section

namespace RustSquare
open Aeneas Aeneas.Std Result ScalarBridge

/-- Source bit reaching the output of a spreading pass, with gaps of width s. -/
def route (s i : Nat) : Option Nat :=
  if i % (2*s) < s then some (i / (2*s) * s + i % s) else none

def read (x : BitVec 64) : Option Nat → Bool
  | none => false
  | some i => x.getLsbD i

def Routed (x : BitVec 64) (s : Nat) (y : BitVec 128) : Prop :=
  ∀ i, i < 128 → y.getLsbD i = read x (route s i)

def step (s m : Nat) (x : BitVec 128) : BitVec 128 := (x ||| (x <<< s)) &&& BitVec.ofNat 128 m

/-- A finite table of exact bit positions. Each retained position is
fed by one previous position, or is a zero in both sources. -/
def Check (s m : Nat) : Prop := ∀ i : Fin 128,
  (if m.testBit i.val then
    (route (2*s) i.val = route s i.val ∧ (if s ≤ i.val then route (2*s) (i.val-s) else none) = none) ∨
    (route (2*s) i.val = none ∧ (if s ≤ i.val then route (2*s) (i.val-s) else none) = route s i.val)
  else route s i.val = none)

theorem route_step (x : BitVec 64) (y : BitVec 128) (s m : Nat) (h : Check s m)
    (hy : Routed x (2*s) y) : Routed x s (step s m y) := by
  intro i hi
  have hs : (y <<< s).getLsbD i =
      read x (if s ≤ i then route (2*s) (i-s) else none) := by
    rw [BitVec.getLsbD_shiftLeft, hy _ (by omega)]
    split
    · rename_i hsi
      simp [hi, show ¬i < s by omega]
    · rename_i hsi
      simp [hsi, read]
  rw [step, BitVec.getLsbD_and, BitVec.getLsbD_or, hy i hi, hs, BitVec.getLsbD_ofNat,
    decide_eq_true hi, Bool.true_and]
  specialize h ⟨i, hi⟩
  dsimp only at h
  split at h
  · rename_i hb
    rw [hb, Bool.and_true]
    rcases h with ⟨h₁,h₂⟩ | ⟨h₁,h₂⟩ <;> rw [h₁,h₂] <;> simp [read]
  · rename_i hb
    simp [hb, h, read]

theorem initial (x : BitVec 64) : Routed x 64 (x.setWidth 128) := by
  intro i hi
  rw [BitVec.getLsbD_setWidth, decide_eq_true hi, Bool.true_and]
  unfold route
  simp only [show 2*64 = 128 by rfl, Nat.mod_eq_of_lt hi, Nat.div_eq_of_lt hi,
    Nat.zero_mul, Nat.zero_add]
  split
  · rename_i h
    rw [Nat.mod_eq_of_lt h]
    rfl
  · exact Nat.testBit_lt_two_pow
      (x.isLt.trans_le (Nat.pow_le_pow_right (by decide) (by omega)))

def spreadBits (x : BitVec 64) : BitVec 128 :=
  let y := step 32 79228162495817593524129366015 (x.setWidth 128)
  let y := step 16 5192217631581220737344928932233215 y
  let y := step 8 1324055902416102970674609367438786815 y
  let y := step 4 20016609818878733144904388672456953615 y
  let y := step 2 68056473384187692692674921486353642291 y
  step 1 113427455640312821154458202477256070485 y

set_option maxHeartbeats 1800000 in
theorem spread_routed (x : BitVec 64) : Routed x 1 (spreadBits x) := by
  unfold spreadBits
  repeat' apply route_step
  all_goals first | exact initial x | unfold Check; decide +kernel

theorem spread_ok (x : U64) : field.spread x = ok (⟨spreadBits x.bv⟩ : U128) := by
  have sh32 (a : U128) : a <<< 32#i32 = ok (⟨a.bv <<< 32⟩ : U128) := rfl
  have sh16 (a : U128) : a <<< 16#i32 = ok (⟨a.bv <<< 16⟩ : U128) := rfl
  have sh8 (a : U128) : a <<< 8#i32 = ok (⟨a.bv <<< 8⟩ : U128) := rfl
  have sh4 (a : U128) : a <<< 4#i32 = ok (⟨a.bv <<< 4⟩ : U128) := rfl
  have sh2 (a : U128) : a <<< 2#i32 = ok (⟨a.bv <<< 2⟩ : U128) := rfl
  have sh1 (a : U128) : a <<< 1#i32 = ok (⟨a.bv <<< 1⟩ : U128) := rfl
  simp only [field.spread, lift, bind_ok, sh32, sh16, sh8, sh4, sh2, sh1]
  rfl

end RustSquare
