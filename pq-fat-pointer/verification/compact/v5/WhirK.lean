module
public import WhirNorm
public import RustField.Unit

/-! Base words for the delayed weight evaluator. Use the low limb of the
    verified extension multiplier, with exact agreement to kmul and
    preservation of the embedded base-word invariant. -/
@[expose] public section
namespace Compact.Portable.WhirGlue
open Aeneas Aeneas.Std ScalarBridge FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1500000
noncomputable section

def word (x : U64) : E := ⟨x,0#u64,0#u64⟩
def product (x y : U64) : U64 := (times (word x) (word y)).c0
def square (x : U64) : U64 := product x x
def power (n : Nat) : U64 := ⟨BitVec.ofNat 64 (2^n)⟩

theorem word_eq (x : U64) : scalar (word x) = x.val := WhirFold.low x

theorem word_inj {x y : U64} (eq : word x = word y) : x = y :=
  congrArg RustField.field.E.c0 eq

theorem word_sum (x y : U64) : word (x ^^^ y) = plus (word x) (word y) := by
  apply scalar_inj
  rw [plus_eq,word_eq,word_eq,word_eq,val_xor]

private theorem left_zero (x : U64) : kmul 0 x.val = 0 :=
  (kmul_comm 0#u64 x).trans (kmul_zero x)

private theorem both_zero : kmul 0 0 = 0 := kmul_zero 0#u64

theorem word_one : word 1#u64 = one := rfl

theorem word_product (x y : U64) : word (product x y) = times (word x) (word y) := by
  apply extE
  · rfl
  · simp only [times_c1,word,show (0#u64).val = 0 by rfl,kmul_zero,
      left_zero, both_zero, Nat.zero_xor]
  · simp only [times_c2,word,show (0#u64).val = 0 by rfl,kmul_zero,
      left_zero, both_zero, Nat.zero_xor]

theorem product_base (x y : U64) : (product x y).val = kmul x.val y.val := by
  simp only [product,times_c0,word,show (0#u64).val = 0 by rfl,both_zero,Nat.xor_zero]

theorem product_eq (x y : U64) : (product x y).val = mul x.val y.val := by
  rw [←word_eq (product x y),word_product,times_scalar,word_eq,word_eq]

theorem square_eq (x : U64) : (square x).val = mul x.val x.val := product_eq x x

theorem power_eq (i : Nat) (small : i < 64) : (power i).val = 2^i := by
  change (BitVec.ofNat 64 (2^i)).toNat = 2^i
  rw [BitVec.toNat_ofNat,Nat.mod_eq_of_lt (Nat.pow_lt_pow_right (by decide) small)]

theorem product_one (x : U64) : product x 1#u64 = x := by
  apply word_inj
  rw [word_product,word_one,times_one]

theorem square_product (x y : U64) : square (product x y) = product (square x) (square y) := by
  apply word_inj
  simp only [square,word_product,times_assoc]
  rw [←times_assoc (word y) (word x),times_comm (word y) (word x),times_assoc]

theorem product_assoc (x y z : U64) : product (product x y) z = product x (product y z) := by
  apply word_inj
  simp only [word_product,times_assoc]

def advance (x root : U64) : U64 := square x ^^^ product root x

theorem advance_eq (x root : U64) : (advance x root).val = mul x.val (x.val ^^^ root.val) := by
  rw [←word_eq (advance x root),advance,word_sum,square,word_product,word_product,
    times_comm (word root),← times_plus,times_scalar,plus_eq,word_eq,word_eq]

end
end Compact.Portable.WhirGlue
