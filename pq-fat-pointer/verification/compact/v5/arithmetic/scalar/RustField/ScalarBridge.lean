module
public import FlatProtocol
public import RustField.Base
@[expose] public section

namespace ScalarBridge
open Aeneas Aeneas.Std Result RustField
open FlatProtocol FlatProtocol.Algebra
abbrev E := RustField.field.E

def scalar (a : E) : Scalar := a.c0.val ^^^ (a.c1.val <<< 64) ^^^ (a.c2.val <<< 128)

private theorem high (x : U64) {i : ℕ} (h : 64 ≤ i) : x.val.testBit i = false :=
  Nat.testBit_lt_two_pow (lt_of_lt_of_le x.bv.isLt (Nat.pow_le_pow_right (by decide) h))

theorem limb0 (a : E) : limb (scalar a) 0 = a.c0.val := by
  apply Nat.eq_of_testBit_eq
  intro i
  simp only [limb, scalar, Nat.testBit_mod_two_pow, Nat.testBit_shiftRight,
    Nat.testBit_xor, Nat.testBit_shiftLeft, Nat.mul_zero, Nat.zero_add]
  by_cases h : i < 64
  · simp [h, show ¬i ≥ 64 by omega, show ¬i ≥ 128 by omega]
  · simp [h, high a.c0 (by omega : 64 ≤ i)]

theorem limb1 (a : E) : limb (scalar a) 1 = a.c1.val := by
  apply Nat.eq_of_testBit_eq
  intro i
  simp only [limb, scalar, Nat.testBit_mod_two_pow, Nat.testBit_shiftRight,
    Nat.testBit_xor, Nat.testBit_shiftLeft, Nat.mul_one]
  by_cases h : i < 64
  · simp [h, show ¬64+i ≥ 128 by omega, high a.c0 (by omega : 64 ≤ 64+i)]
  · simp [h, high a.c1 (by omega : 64 ≤ i)]

theorem limb2 (a : E) : limb (scalar a) 2 = a.c2.val := by
  apply Nat.eq_of_testBit_eq
  intro i
  simp only [limb, scalar, Nat.testBit_mod_two_pow, Nat.testBit_shiftRight,
    Nat.testBit_xor, Nat.testBit_shiftLeft, show 64*2=128 by rfl]
  by_cases h : i < 64
  · simp [h, high a.c0 (by omega : 64 ≤ 128+i),
      high a.c1 (by omega : 64 ≤ 128+i-64)]
  · simp [h, high a.c2 (by omega : 64 ≤ i)]

def plus (a b : E) : E := ⟨a.c0 ^^^ b.c0, a.c1 ^^^ b.c1, a.c2 ^^^ b.c2⟩

theorem add_ok (a b : E) : RustField.add a b = ok (plus a b) := by
  simp only [RustField.add, field.E.Insts.CoreOpsArithAddEE.add, field.E.new, lift, bind_ok, plus]

theorem val_xor (a b : U64) : (a ^^^ b).val = (a.val ^^^ b.val) := rfl

theorem plus_eq (a b : E) : scalar (plus a b) = (scalar a ^^^ scalar b) := by
  simp only [scalar, plus, val_xor, Nat.shiftLeft_xor_distrib]
  exact (show ∀ a b c d e f : ℕ, ((a ^^^ b) ^^^ (c ^^^ d) ^^^ (e ^^^ f)) =
      ((a ^^^ c ^^^ e) ^^^ (b ^^^ d ^^^ f)) from by intros; ac_rfl) _ _ _ _ _ _

theorem add_correct (a b : E) :
    ∃ r, RustField.add a b = ok r ∧ scalar r = (scalar a ^^^ scalar b) :=
  ⟨plus a b, add_ok a b, plus_eq a b⟩

theorem sum_eq (xs : List E) (acc : E) :
    scalar (xs.foldl plus acc) = (xs.map scalar).foldl (· ^^^ ·) (scalar acc) := by
  induction xs generalizing acc with
  | nil => rfl
  | cons x xs ih => rw [List.foldl_cons, ih, plus_eq, List.map_cons, List.foldl_cons]

theorem sum_correct (xs : List E) :
    scalar (xs.foldl plus ⟨0#u64, 0#u64, 0#u64⟩) = Algebra.sum (xs.map scalar) := by
  rw [sum_eq]
  rfl

/-- A finite sequence of the extracted additions, in the order of Sum::sum. -/
theorem sum_extracted (xs : List E) :
    ∃ r, xs.foldlM RustField.add ⟨0#u64, 0#u64, 0#u64⟩ = ok r ∧
      scalar r = Algebra.sum (xs.map scalar) := by
  refine ⟨_, ?_, sum_correct xs⟩
  generalize (⟨0#u64, 0#u64, 0#u64⟩ : E) = acc
  induction xs generalizing acc with
  | nil => rfl
  | cons x xs ih =>
    rw [List.foldlM_cons, List.foldl_cons, add_ok]
    exact (Aeneas.Std.bind_ok _ _).trans (ih _)

theorem scalar_lt (a : E) : scalar a < 2^192 := by
  have h0 : a.c0.val < 2^64 := a.c0.bv.isLt
  have h1 : a.c1.val < 2^64 := a.c1.bv.isLt
  have h2 : a.c2.val < 2^64 := a.c2.bv.isLt
  unfold scalar
  rw [Nat.shiftLeft_eq, Nat.shiftLeft_eq]
  exact Nat.xor_lt_two_pow (Nat.xor_lt_two_pow (by omega) (by omega)) (by omega)

def ofScalar (v : Scalar) : E :=
  ⟨⟨BitVec.ofNat 64 v⟩, ⟨BitVec.ofNat 64 (v >>> 64)⟩, ⟨BitVec.ofNat 64 (v >>> 128)⟩⟩

theorem ofScalar_scalar (a : E) : ofScalar (scalar a) = a := by
  cases a with
  | mk x y z =>
    unfold ofScalar
    rw [field.E.mk.injEq]
    refine ⟨?_, ?_, ?_⟩
    · exact UScalar.eq_of_val_eq (limb0 ⟨x,y,z⟩)
    · exact UScalar.eq_of_val_eq (limb1 ⟨x,y,z⟩)
    · exact UScalar.eq_of_val_eq (limb2 ⟨x,y,z⟩)

theorem scalar_ofScalar (v : Scalar) (hv : v < 2^192) : scalar (ofScalar v) = v := by
  have word (x : ℕ) : (⟨BitVec.ofNat 64 x⟩ : U64).val = x % 2^64 := BitVec.toNat_ofNat ..
  simp only [scalar, ofScalar, word]
  apply Nat.eq_of_testBit_eq
  intro i
  simp only [Nat.testBit_xor, Nat.testBit_shiftLeft, Nat.testBit_mod_two_pow, Nat.testBit_shiftRight]
  by_cases h : i < 64
  · simp [h, show ¬i ≥ 64 by omega, show ¬i ≥ 128 by omega]
  by_cases g : i < 128
  · simp [h, show i ≥ 64 by omega, show ¬i ≥ 128 by omega, show i-64 < 64 by omega,
      show 64 + (i-64) = i by omega]
  have vanish : ¬i-64 < 64 := by omega
  by_cases k : i < 192
  · simp [h, vanish, show i ≥ 128 by omega, show i-128 < 64 by omega,
      show 128 + (i-128) = i by omega]
  · have off := Nat.testBit_lt_two_pow (lt_of_lt_of_le hv
      (Nat.pow_le_pow_right (by decide) (by omega : 192 ≤ i)))
    simp [h, vanish, show ¬i-128 < 64 by omega, off]
end ScalarBridge
