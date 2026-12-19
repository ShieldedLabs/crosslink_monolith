module

public import LinkSumcheck
public import PackedIO
public import Mathlib.Logic.Equiv.Fin.Basic

@[expose] public section

/-! Algebra for packed differences and the factored selector in
native-blake3/src/sumcheck.rs. The first two rounds use the bits of a
histogram key as binary products. For the next two, each key represents
two four-bit patterns, and each table entry holds the product of their
multilinear evaluations. Rounds five and six group weighted evaluations
of one factor by each byte of the other. The Rust tests check the
machine-word layout against a direct evaluator. -/
namespace FatPointer.Buckets
open LinkSumcheck
variable {K I : Type} [Field K] [Fintype I]

/-- Keys here are written most significant bit first. At each step of
`bit_sums` the upper half contributes the next answer. The two halves
then collapse into a histogram indexed by the remaining bits. -/
def bitSums : (n : ℕ) → ((Fin n → Bool) → K) → Fin n → K
  | 0, _, i => Fin.elim0 i
  | n + 1, h, i => Fin.cases
      (∑ j : Fin n → Bool, h (Fin.cases true j))
      (bitSums n fun j => h (Fin.cases false j) + h (Fin.cases true j)) i

theorem bitSums_eq (w : I → K) (n : ℕ) (key : I → Fin n → Bool) (i : Fin n) :
    bitSums n (fun k => ∑ j, if key j = k then w j else 0) i =
      ∑ j, if key j i then w j else 0 := by
  induction n with
  | zero => exact Fin.elim0 i
  | succ n ih =>
    let tail (j : I) (k : Fin n) := key j k.succ
    have split (j : I) (b : Bool) (k : Fin n → Bool) :
        key j = Fin.cases b k ↔ key j 0 = b ∧ tail j = k := by
      constructor
      · intro h
        simp [tail, h]
      · rintro ⟨h0, ht⟩
        funext r
        cases r using Fin.cases with
        | zero => simpa using h0
        | succ s => simpa [tail] using congrFun ht s
    cases i using Fin.cases with
    | zero =>
      simp only [bitSums, Fin.cases_zero, split]
      rw [Finset.sum_comm]
      apply Finset.sum_congr rfl
      intro j _
      cases key j 0 <;> simp
    | succ i =>
      have merge (k : Fin n → Bool) :
          (∑ j, if key j = Fin.cases false k then w j else 0) +
          (∑ j, if key j = Fin.cases true k then w j else 0) =
          ∑ j, if tail j = k then w j else 0 := by
        rw [← Finset.sum_add_distrib]
        apply Finset.sum_congr rfl
        intro j _
        cases h : key j 0 <;> simp [split, h]
      simp only [bitSums, Fin.cases_succ, merge]
      exact ih tail i

def histogram (w : I → K) (key : I → Fin 256) (j : Fin 256) : K :=
  ∑ i, if key i = j then w i else 0

def lookup (w : I → K) (key : I → Fin 256) (table : Fin 256 → K) : K :=
  ∑ j, histogram w key j * table j

/-- Weight accumulation followed by a table dot product is exact,
including repeated keys and arbitrary weights. -/
theorem lookup_eq (w : I → K) (key : I → Fin 256) (table : Fin 256 → K) :
    lookup w key table = ∑ i, w i * table (key i) := by
  simp only [lookup, histogram, Finset.sum_mul, ite_mul, zero_mul]
  rw [Finset.sum_comm]
  simp

/-- Multiply each weight by the first input, then group the resulting
values by each byte of the second input. The sum of the table dot
products equals the direct weighted product, including repeated keys. -/
theorem weighted_bytes {n : ℕ} (w x : I → K)
    (key : Fin n → I → Fin 256) (table : Fin n → Fin 256 → K) :
    (∑ j, lookup (fun i => w i * x i) (key j) (table j)) =
      ∑ i, w i * (x i * ∑ j, table j (key j i)) := by
  simp only [lookup_eq]
  rw [Finset.sum_comm]
  apply Finset.sum_congr rfl
  intro i _
  rw [← Finset.mul_sum, mul_assoc]

/-- Byte j of the XOR of two adjacent n-byte runs in a packed word,
with byte zero at the least significant end. -/
def deltaByte {n : ℕ} (shift : ℕ) (x : BitVec 64) (j : Fin n) : Fin 256 :=
  (((x ^^^ (x >>> (8 * n))) >>> shift).extractLsb' (8 * j.val) 8).toFin

def byteTable {n : ℕ} (u : Fin n → Fin 8 → K) (j : Fin n) (k : Fin 256) : K :=
  ∑ i, if (BitVec.ofFin (w := 8) k).getLsbD i.val then u j i else 0

/-- Reference evaluation with one comparison per pair of source bits. -/
def directDelta {n : ℕ} (u : Fin n → Fin 8 → K) (shift : ℕ) (x : BitVec 64) : K :=
  ∑ j : Fin n, ∑ i : Fin 8,
    if x.getLsbD (shift + 8 * j.val + i.val) ^^ x.getLsbD (8 * n + shift + 8 * j.val + i.val)
    then u j i else 0

theorem byte_sum {n : ℕ} (u : Fin n → Fin 8 → K) (shift : ℕ) (x : BitVec 64) :
    (∑ j, byteTable u j (deltaByte shift x j)) = directDelta u shift x := by
  simp only [byteTable, deltaByte, directDelta, BitVec.ofFin_toFin,
    BitVec.getLsbD_extractLsb', BitVec.getLsbD_ushiftRight, BitVec.getLsbD_xor,
    Fin.isLt, decide_true, Bool.true_and, Nat.add_assoc]

/-- Both lookups in packed_products, from the two source words to the
weighted product sum. The 16-call case uses n=2 at shifts 0 and 32.
The 32-call case uses n=4 at shift 0. -/
theorem packed_products {n : ℕ} (u : Fin n → Fin 8 → K) (shift : ℕ)
    (w : I → K) (x y : I → BitVec 64) :
    (∑ j, lookup (fun i => w i * ∑ k, byteTable u k (deltaByte shift (x i) k))
      (fun i => deltaByte shift (y i) j) (byteTable u j)) =
    ∑ i, w i * (directDelta u shift (x i) * directDelta u shift (y i)) := by
  simp only [byte_sum]
  exact weighted_bytes w (fun i => directDelta u shift (x i))
    (fun j i => deltaByte shift (y i) j) (byteTable u) |>.trans (by simp only [byte_sum])

/-- The block API uses at least 513 active calls. The packed workspace
holds enough bytes for every 256-call field row including its selector. -/
theorem packed_capacity (active : ℕ) (h : 513 ≤ active) :
    ((active + 255) / 256) * (11905 * 24) ≤ ((active + 63) / 64) * (10752 * 16) := by
  omega

/-- Both scans can compute the three sums without knowing the next
challenge. Interpolating after the challenge gives the same product
as folding each gate's two inputs first. -/
theorem combine_products (two : (1 : K)+1 = 0) (a b x y w : I → K) (t : K) :
    let l := ∑ i, w i * (a i * x i)
    let h := ∑ i, w i * (b i * y i)
    let m := ∑ i, w i * ((a i + b i) * (x i + y i))
    l + t*(l + h + (1+t)*m) =
      ∑ i, w i * ((a i+t*(a i+b i))*(x i+t*(x i+y i))) := by
  simp only [Finset.mul_sum, ← Finset.sum_add_distrib]
  apply Finset.sum_congr rfl
  intro i _
  rw [← fold_product two]
  unfold step
  ring

/-- Round one uses three bit positions of a six-bit histogram key.
The premises describe the two diagonal products and the XOR product
for one of the two adjacent groups of four calls. -/
theorem binary_round (two : (1 : K)+1 = 0) (a b x y w : I → K)
    (key : I → Fin 6 → Bool) (lo hi mix : Fin 6)
    (low : ∀ i, (if key i lo then (1 : K) else 0) = a i * x i)
    (high : ∀ i, (if key i hi then (1 : K) else 0) = b i * y i)
    (mixed : ∀ i, (if key i mix then (1 : K) else 0) = (a i+b i) * (x i+y i)) (t : K) :
    let s := bitSums 6 (fun k => ∑ j, if key j = k then w j else 0)
    s lo + t*(s lo + s hi + (1+t)*s mix) =
      ∑ i, w i * ((a i+t*(a i+b i))*(x i+t*(x i+y i))) := by
  have select (bit : Fin 6) :
      bitSums 6 (fun k => ∑ j, if key j = k then w j else 0) bit =
        ∑ i, w i * (if key i bit then 1 else 0) := by
    rw [bitSums_eq]
    simp [mul_ite]
  simp only [select, low, high, mixed]
  exact combine_products two a b x y w t

/-- The three lookup keys denote the low nibble, high nibble and
their bitwise XOR in both operands. In the binary field the third
evaluation is the sum of the other two for each operand. -/
theorem byte_round (two : (1 : K)+1 = 0)
    (a b x y w : I → K) (lo hi mix : I → Fin 256) (table : Fin 256 → K)
    (low : ∀ i, table (lo i) = a i * x i)
    (high : ∀ i, table (hi i) = b i * y i)
    (mixed : ∀ i, table (mix i) = (a i+b i) * (x i+y i)) (t : K) :
    let l := lookup w lo table
    let h := lookup w hi table
    let m := lookup w mix table
    l + t*(l + h + (1+t)*m) =
      ∑ i, w i * ((a i+t*(a i+b i))*(x i+t*(x i+y i))) := by
  simp only [lookup_eq, low, high, mixed]
  exact combine_products two a b x y w t

/-- Each of the three coefficient sums can use one low-coordinate
table per tile. The flattened index is the low position plus the tile
number times the tile size. This includes the one-tile case. -/
theorem factored_coefficient {b g : ℕ} (low : Fin b → K) (high : List K)
    (v : Fin (g * 2^b) → K) :
    (∑ i : Fin g, Wiring.eqWeight high i.val *
      ∑ j : Fin (2^b), Wiring.eqWeight (List.ofFn low) j.val *
        v (finProdFinEquiv (i, j))) =
    ∑ k, Wiring.eqWeight (List.ofFn low ++ high) k.val * v k := by
  rw [← Equiv.sum_comp finProdFinEquiv, Fintype.sum_prod_type]
  apply Finset.sum_congr rfl
  intro i _
  rw [Finset.mul_sum]
  apply Finset.sum_congr rfl
  intro j _
  have index : (finProdFinEquiv (i, j)).val = i.val * 2^b + j.val := by
    rw [finProdFinEquiv_apply_val, Nat.mul_comm, Nat.add_comm]
  rw [index, PackedIO.offset, mul_assoc]

/-- Hoisting the polar factor out of the per-pair fold preserves
the evaluation of the quadratic, including the zero first row. -/
theorem fold_value (a b d t : K) :
    a + t * (a + b) + t * (1 + t) * d = a + t * (a + b + (1 + t) * d) := by
  ring

end FatPointer.Buckets
