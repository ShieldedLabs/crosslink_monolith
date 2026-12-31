/-!
# GF(2^64) as the NTT kernel uses it

`ntt.metal` multiplies by a twiddle through nibble tables. This file states the
shift-and-add product that `crosslink_metal::ntt::reference::mul` computes, the
kernel's table build and lookup (`ntt_body`, `ntt_mul`), and proves they agree for
every twiddle and every operand. Nothing here says the product is a field product.
-/

namespace MetalNtt

abbrev W := BitVec 64

theorem takeThen {α : Sort u} {c : Prop} [Decidable c] {a b : α} (h : c) : (if c then a else b) = a := by
  simp [h]

theorem takeElse {α : Sort u} {c : Prop} [Decidable c] {a b : α} (h : ¬c) : (if c then a else b) = b := by
  simp [h]

/-- `t = (t << 1) ^ ((t >> 63) ? NTT_POLY : 0)`, ntt.metal line 67 and ntt.rs `reference::mul`. -/
def xtime (t : W) : W := (t <<< 1) ^^^ (if t.msb then 0x1B#64 else 0#64)

/-- `base[j]` of the kernel: `t * x^j`. -/
def base (t : W) : Nat → W
  | 0 => t
  | j + 1 => xtime (base t j)

def pick (c : Bool) (x : W) : W := if c then x else 0#64

/-- The low `n` terms of the shift-and-add product. -/
def mulBits (t v : W) : Nat → W
  | 0 => 0#64
  | n + 1 => mulBits t v n ^^^ pick (v.getLsbD n) (base t n)

/-- `reference::mul(t, v)`: the sum of `t * x^j` over the set bits `j` of `v`. -/
def mul (v t : W) : W := mulBits t v 64

/-- `tables[q*256 + k*16 + n]` as the kernel's second loop fills it (ntt.metal lines 71-80). -/
def entry (t : W) (k n : Nat) : W :=
  pick (n.testBit 0) (base t (4 * k)) ^^^ pick (n.testBit 1) (base t (4 * k + 1)) ^^^
  pick (n.testBit 2) (base t (4 * k + 2)) ^^^ pick (n.testBit 3) (base t (4 * k + 3))

/-- `(v >> (4 * k)) & 15`, the index `ntt_mul` uses. -/
def nibble (v : W) (k : Nat) : Nat := ((v >>> (4 * k)) &&& 15#64).toNat

/-- The first `n` lookups of `ntt_mul`. -/
def lookups (t v : W) : Nat → W
  | 0 => 0#64
  | k + 1 => lookups t v k ^^^ entry t k (nibble v k)

/-- `ntt_mul(v, T)` with `T` the tables of `t`. -/
def tableMul (v t : W) : W := lookups t v 16

theorem nibble_lt (v : W) (k : Nat) : nibble v k < 16 := by
  unfold nibble
  have h : ((v >>> (4 * k)) &&& 15#64).toNat ≤ (15#64).toNat := by
    rw [BitVec.toNat_and]; exact Nat.and_le_right
  have : (15#64).toNat = 15 := by decide
  omega

theorem nibble_bit (v : W) (k i : Nat) (h : i < 4) :
    (nibble v k).testBit i = v.getLsbD (4 * k + i) := by
  unfold nibble
  have e : ((v >>> (4 * k)) &&& 15#64).toNat.testBit i = ((v >>> (4 * k)) &&& 15#64).getLsbD i := rfl
  rw [e, BitVec.getLsbD_and, BitVec.getLsbD_ushiftRight]
  have m : (15#64).getLsbD i = true := by
    have : i = 0 ∨ i = 1 ∨ i = 2 ∨ i = 3 := by omega
    rcases this with rfl | rfl | rfl | rfl <;> decide
  rw [m, Bool.and_true]

theorem lookups_eq (t v : W) (k : Nat) : lookups t v k = mulBits t v (4 * k) := by
  induction k with
  | zero => rfl
  | succ k ih =>
    have e : 4 * (k + 1) = 4 * k + 3 + 1 := by omega
    rw [lookups, ih, e, mulBits, mulBits, mulBits, mulBits, entry,
      nibble_bit v k 0 (by omega), nibble_bit v k 1 (by omega),
      nibble_bit v k 2 (by omega), nibble_bit v k 3 (by omega)]
    simp only [Nat.add_zero, BitVec.xor_assoc]

/-- Sixteen table lookups give the shift-and-add product, for every operand and twiddle. -/
theorem tableMul_eq (v t : W) : tableMul v t = mul v t := lookups_eq t v 16

end MetalNtt
