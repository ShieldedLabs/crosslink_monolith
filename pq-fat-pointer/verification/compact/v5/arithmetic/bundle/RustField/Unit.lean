module
public import RustField.Assoc
@[expose] public section
namespace ScalarBridge
open Aeneas Aeneas.Std FlatProtocol.Algebra RustField

theorem kmul_zero (x : U64) : kmul x.val 0 = 0 := by
  change kmul x.val (0#u64 : U64).val = _
  rw [← base_correct, product_zero]
  decide +kernel

theorem kmul_one (x : U64) : kmul x.val 1 = x.val := by
  have low (n : Nat) : cl x.val 1 (n + 1) = x.val := by
    induction n with
    | zero => simp [cl]
    | succ n ih =>
      have h : Nat.testBit 1 (n + 1) = false :=
        Nat.testBit_lt_two_pow (lt_of_lt_of_le (by decide : 1 < 2^1)
          (Nat.pow_le_pow_right (by decide) (by omega)))
      rw [cl, h, ih]
      simp
  change kmul x.val (1#u64 : U64).val = _
  rw [← base_correct]
  change (reduceBits (product x 1#u64).bv).toNat = _
  rw [product_eq, show (1#u64 : U64).val = 1 by rfl, low 63]
  exact red_low x.val x.bv.isLt

theorem times_one (a : E) : times a one = a := by
  apply extE <;>
    simp only [times_c0, times_c1, times_c2, one, show (0#u64 : U64).val = 0 by rfl,
      show (1#u64 : U64).val = 1 by rfl, kmul_zero, kmul_one, Nat.xor_zero, Nat.zero_xor]

theorem one_times (a : E) : times one a = a := by rw [times_comm, times_one]

theorem scalar_inj (a b : E) (h : scalar a = scalar b) : a = b := by
  rw [← ofScalar_scalar a, ← ofScalar_scalar b, h]

theorem plus_zero (a : E) : plus a zero = a := by
  apply scalar_inj
  simp only [plus_eq, zero_scalar, Nat.xor_zero]

theorem plus_comm (a b : E) : plus a b = plus b a := by
  apply scalar_inj
  rw [plus_eq, plus_eq, Nat.xor_comm]

theorem plus_assoc (a b c : E) : plus (plus a b) c = plus a (plus b c) := by
  apply scalar_inj
  simp only [plus_eq, Nat.xor_assoc]

theorem plus_self (a : E) : plus a a = zero := by
  apply scalar_inj
  rw [plus_eq, Nat.xor_self, zero_scalar]

theorem mul_comm_bounded (x y : Nat) (hx : x < 2^192) (hy : y < 2^192) :
    FlatProtocol.Algebra.mul x y = FlatProtocol.Algebra.mul y x := by
  have h := congrArg scalar (times_comm (ofScalar x) (ofScalar y))
  simpa only [times_scalar, scalar_ofScalar _ hx, scalar_ofScalar _ hy] using h

theorem mul_assoc_bounded (x y z : Nat) (hx : x < 2^192) (hy : y < 2^192) (hz : z < 2^192) :
    FlatProtocol.Algebra.mul (FlatProtocol.Algebra.mul x y) z = FlatProtocol.Algebra.mul x (FlatProtocol.Algebra.mul y z) := by
  have h := congrArg scalar (times_assoc (ofScalar x) (ofScalar y) (ofScalar z))
  simpa only [times_scalar, scalar_ofScalar _ hx, scalar_ofScalar _ hy, scalar_ofScalar _ hz] using h

theorem mul_xor_bounded (x y z : Nat) (hx : x < 2^192) (hy : y < 2^192) (hz : z < 2^192) :
    FlatProtocol.Algebra.mul x (y ^^^ z) = (FlatProtocol.Algebra.mul x y ^^^ FlatProtocol.Algebra.mul x z) := by
  have h := congrArg scalar (times_plus (ofScalar x) (ofScalar y) (ofScalar z))
  simpa only [times_scalar, plus_eq, scalar_ofScalar _ hx, scalar_ofScalar _ hy, scalar_ofScalar _ hz] using h

end ScalarBridge
