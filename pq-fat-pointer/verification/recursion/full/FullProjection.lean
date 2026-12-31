module
public import Wiring

/-!
The full parent projection in engine/src/flat/full/proof/early.rs.
The model separates placement, the low selector, bit-matrix parity
and their composition. The bit layout of the Rust and SME
implementations remains a separate proof obligation.
-/
@[expose] public section
namespace Compact.Projection
open FatPointer.Wiring

/-- A plane consists of n groups of four interleaved words. -/
def address (n h j i : ℕ) : ℕ := j + 4 * (i + n * h)

theorem coordinates {n i j : ℕ} (h : ℕ) (hj : j < 4) (hi : i < n) :
    address n h j i % 4 = j ∧
    address n h j i / 4 % n = i ∧
    address n h j i / 4 / n = h := by
  have hn : 0 < n := by omega
  unfold address
  rw [Nat.add_mul_div_left _ _ (by decide : 0 < 4), Nat.div_eq_of_lt hj,
    Nat.zero_add, Nat.add_mul_div_left _ _ hn, Nat.div_eq_of_lt hi]
  simp [Nat.add_mul_mod_self_left, Nat.mod_eq_of_lt hi, Nat.mod_eq_of_lt hj]

variable {K : Type} [CommSemiring K]

/-- The high selector sees the first two coordinates a and b again
after the low subtable has consumed the intervening bits. -/
theorem weight (a b : K) (lo hi : List K) (h j i : ℕ)
    (hj : j < 4) (hi' : i < 2^lo.length) :
    eqWeight ([a,b] ++ (lo ++ hi)) (address (2^lo.length) h j i) =
      eqWeight ([a,b] ++ hi) (4 * h + j) * eqWeight lo i := by
  have c := coordinates h hj hi'
  rw [eqWeight_append, eqWeight_append lo hi, eqWeight_append [a,b] hi]
  simp only [List.length_cons, List.length_nil, show 2^(0+1+1 : ℕ) = (4 : ℕ) by decide]
  rw [c.1, c.2.1, c.2.2, show (4 * h + j) / 4 = h by omega,
    show (4 * h + j) % 4 = j by omega]
  ring

private theorem ranges (n m : ℕ) (f : ℕ → K) :
    ∑ x ∈ Finset.range (n*m), f x =
      ∑ b ∈ Finset.range n, ∑ j ∈ Finset.range m, f (b*m + j) := by
  induction n with
  | zero => simp
  | succ n ih =>
    rw [Nat.succ_mul, Finset.sum_range_add, ih, Finset.sum_range_succ]

/-- A single output bit of a lane. The input is the indicator of the
requested bit in each word. -/
def direct (a b : K) (lo hi : List K) (input : ℕ → K) : K :=
  ∑ x ∈ Finset.range (2^hi.length * (2^lo.length * 4)),
    eqWeight ([a,b] ++ (lo ++ hi)) x * input x

def project (a b : K) (hi : List K) (block : ℕ → ℕ → K) : K :=
  ∑ h ∈ Finset.range (2^hi.length), ∑ j ∈ Finset.range 4,
    eqWeight ([a,b] ++ hi) (4*h+j) * block h j

def inner (lo : List K) (input : ℕ → K) (h j : ℕ) : K :=
  ∑ i ∈ Finset.range (2^lo.length),
    eqWeight lo i * input (address (2^lo.length) h j i)

theorem regroup (a b : K) (lo hi : List K) (input : ℕ → K) :
    direct a b lo hi input = project a b hi (inner lo input) := by
  unfold direct project
  rw [ranges]
  refine Finset.sum_congr rfl ?_
  intro h _
  rw [ranges, Finset.sum_comm]
  refine Finset.sum_congr rfl ?_
  intro j hj
  unfold inner
  rw [Finset.mul_sum]
  refine Finset.sum_congr rfl ?_
  intro i hi'
  rw [show h * (2 ^ lo.length * 4) + (i * 4 + j) = address (2^lo.length) h j i by
        unfold address
        ring,
    weight a b lo hi h j i (Finset.mem_range.mp hj) (Finset.mem_range.mp hi'), mul_assoc]

/-! The XNOR count layout supplies one count for each input bit and
weight coordinate. Model the same integer correction as the u32 path. -/

def val (b : Bool) : ℕ := if b then 1 else 0

def count (n : ℕ) (p : ℕ → Bool) := ∑ i ∈ Finset.range n, val (p i)

theorem count_le (n : ℕ) (p : ℕ → Bool) : count n p ≤ n := by
  unfold count
  induction n with
  | zero => simp
  | succ n ih =>
    rw [Finset.sum_range_succ]
    unfold val at *
    split <;> omega

theorem correction (n : ℕ) (p q : ℕ → Bool) :
    count n (fun i => p i == q i) + count n p + count n q =
      n + 2 * count n (fun i => p i && q i) := by
  unfold count
  induction n with
  | zero => simp
  | succ n ih =>
    simp only [Finset.sum_range_succ] at ih ⊢
    have atBit : val (p n == q n) + val (p n) + val (q n) =
        1 + 2 * val (p n && q n) := by
      cases p n <;> cases q n <;> decide
    omega

def modulus : ℕ := 2^32

def recover (n same keys weights : ℕ) : ℕ :=
  (((same + keys) % modulus + (weights + modulus - n) % modulus) % modulus / 2) % 2

/-- Every group of 32 contributes to all three counts. Both additions
and the subtraction may wrap before the shift and mask. -/
theorem parity (n : ℕ) (limit : n < modulus) (p q : ℕ → Bool) :
    recover n (count n fun i => p i == q i) (count n p) (count n q) =
      count n (fun i => p i && q i) % 2 := by
  have h := correction n p q
  unfold recover modulus at *
  norm_num at *
  omega

private theorem repeated (x : K) (two : x + x = 0) (n : ℕ) :
    n • x = (n % 2) • x := by
  have h : 2 • x = 0 := by simpa only [two_smul] using two
  calc
    n • x = (n % 2 + n / 2 * 2) • x := by rw [Nat.mod_add_div' n 2]
    _ = _ := by rw [add_smul, mul_smul, h, smul_zero, add_zero]

private theorem bitSum (n : ℕ) (p : ℕ → Bool) (x : K) :
    (∑ i ∈ Finset.range n, if p i then x else 0) = count n p • x := by
  unfold count
  rw [Finset.sum_smul]
  refine Finset.sum_congr rfl ?_
  intro i _
  unfold val
  split <;> simp


/-- One bit column of the binary matrix product, in the tile count format. -/
def tile (n : ℕ) (keys weights : ℕ → Bool) : ℕ :=
  recover n (count n fun i => keys i == weights i) (count n keys) (count n weights)

theorem tile_decodes (n : ℕ) (limit : n < modulus) (p q : ℕ → Bool) (x : K)
    (two : x + x = 0) :
    tile n p q • x =
      ∑ i ∈ Finset.range n, if p i && q i then x else 0 := by
  unfold tile
  rw [parity n limit p q, bitSum, repeated x two (count n fun i => p i && q i)]

/-- The actual coordinates are column indices of three 64-bit limbs. -/
def decode (basis : Fin 192 → K) (w : Fin 192 → Bool) : K :=
  ∑ c, if w c then basis c else 0

def matrix (n : ℕ) (p : ℕ → Bool) (basis : Fin 192 → K) (w : ℕ → Fin 192 → Bool) : K :=
  ∑ c, tile n p (fun i => w i c) • basis c

theorem matrix_sum (n : ℕ) (limit : n < modulus) (p : ℕ → Bool)
    (basis : Fin 192 → K) (w : ℕ → Fin 192 → Bool) (two : ∀ x : K, x + x = 0) :
    matrix n p basis w = ∑ i ∈ Finset.range n, if p i then decode basis (w i) else 0 := by
  unfold matrix
  simp_rw [tile_decodes n limit _ _ _ (two _)]
  rw [Finset.sum_comm]
  refine Finset.sum_congr rfl ?_
  intro i _
  cases p i <;> simp [decode]

/-- The same low table is used for all four interleaved sub-blocks. -/
def packed (a b : K) (lo hi : List K) (key : ℕ → Bool)
    (basis : Fin 192 → K) (w : ℕ → Fin 192 → Bool) : K :=
  project a b hi fun h j =>
    matrix (2^lo.length) (fun i => key (address (2^lo.length) h j i)) basis w

theorem full_lane (a b : K) (lo hi : List K) (key : ℕ → Bool)
    (basis : Fin 192 → K) (w : ℕ → Fin 192 → Bool) (two : ∀ x : K, x + x = 0)
    (length : 2^lo.length < modulus)
    (enc : ∀ i < 2^lo.length, decode basis (w i) = eqWeight lo i) :
    packed a b lo hi key basis w =
      direct a b lo hi (fun i => if key i then 1 else 0) := by
  rw [regroup]
  unfold packed project
  refine Finset.sum_congr rfl ?_
  intro h _
  refine Finset.sum_congr rfl ?_
  intro j _
  dsimp only
  rw [matrix_sum _ length _ _ _ two]
  congr 1
  unfold inner
  refine Finset.sum_congr rfl ?_
  intro i hi'
  dsimp only
  rw [enc i (Finset.mem_range.mp hi')]
  split <;> simp

end Compact.Projection
