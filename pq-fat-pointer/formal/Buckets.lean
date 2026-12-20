module

public import LinkSumcheck
public import PackedIO
public import Mathlib.Logic.Equiv.Fin.Basic

@[expose] public section

/-! Algebra for packed differences and the factored selector in
native-blake3/src/sumcheck.rs. The histogram path uses the bits of a
key as binary products for the first two rounds. For the next two, each key represents
two four-bit patterns, and each table entry holds the product of their
multilinear evaluations. The column path combines all four rounds using
nine weighted products per pair of nibbles. Rounds five and six group weighted evaluations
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

/-- The packed circuit computes binary products of two differences.
Taking another difference in each input gives the mixed product. -/
def delta (x : BitVec 64) (s : ℕ) := x ^^^ (x >>> s)

theorem product_bit (x y : BitVec 64) (s j : ℕ) :
    ((delta x s) &&& (delta y s)).getLsbD j =
    ((x.getLsbD j ^^ x.getLsbD (s+j)) && (y.getLsbD j ^^ y.getLsbD (s+j))) := by
  simp only [delta, BitVec.getLsbD_and, BitVec.getLsbD_xor, BitVec.getLsbD_ushiftRight]

/-- Interleave adjacent and diagonal products, then insert one mixed
bit in each of the two keys produced per byte. -/
def weave (a d : BitVec 64) : BitVec 64 :=
  (a &&& 0x5555555555555555#64) |||
  ((d &&& 0x1111111111111111#64) <<< 1) |||
  ((d &&& 0x2222222222222222#64) <<< 2)

def separate (z m : BitVec 64) : BitVec 64 × BitVec 64 :=
  ((z &&& 0x0f0f0f0f0f0f0f0f#64) ||| ((m &&& 0x0101010101010101#64) <<< 4),
   ((z >>> 4) &&& 0x0f0f0f0f0f0f0f0f#64) ||| (m &&& 0x1010101010101010#64))

theorem woven (a d : BitVec 64) :
    ∀ i : Fin 16, let j := 4*i.val
    (weave a d).getLsbD j = a.getLsbD j ∧
    (weave a d).getLsbD (j+1) = d.getLsbD j ∧
    (weave a d).getLsbD (j+2) = a.getLsbD (j+2) ∧
    (weave a d).getLsbD (j+3) = d.getLsbD (j+1) := by
  simp +decide [Fin.forall_fin_succ, weave, BitVec.getLsbD_shiftLeft]

theorem split_bits (z m : BitVec 64) :
    ∀ i : Fin 8, let j := 8*i.val
    (∀ k : Fin 4, (separate z m).1.getLsbD (j+k.val) = z.getLsbD (j+k.val) ∧
        (separate z m).2.getLsbD (j+k.val) = z.getLsbD (j+4+k.val)) ∧
    (separate z m).1.getLsbD (j+4) = m.getLsbD j ∧
    (separate z m).2.getLsbD (j+4) = m.getLsbD (j+4) := by
  simp +decide [Fin.forall_fin_succ, separate, BitVec.getLsbD_shiftLeft,
    BitVec.getLsbD_ushiftRight]

/-- On ARM64 the eight bytes of weave are used in place. Gather the
sixteen remaining products into two byte keys, one for each half. -/
def mixedOctets (m : BitVec 64) : BitVec 64 :=
  let pairs := (m &&& 0x0101010101010101#64) ||| ((m &&& 0x1010101010101010#64) >>> 3)
  let quads := (pairs ||| (pairs >>> 6)) &&& 0x000f000f000f000f#64
  quads ||| (quads >>> 12)

theorem mixed_octets (m : BitVec 64) :
    ∀ h : Fin 2, ∀ i : Fin 8, (mixedOctets m).getLsbD (32*h.val + i.val) =
      m.getLsbD (32*h.val + 4*i.val) := by
  simp +decide [Fin.forall_fin_succ, mixedOctets, BitVec.getLsbD_ushiftRight]

def histogram {n : ℕ} (w : I → K) (key : I → Fin n) (j : Fin n) : K :=
  ∑ i, if key i = j then w i else 0

def lookup {n : ℕ} (w : I → K) (key : I → Fin n) (table : Fin n → K) : K :=
  ∑ j, histogram w key j * table j

/-- Weight accumulation followed by a table dot product is exact,
including repeated keys and arbitrary weights. -/
theorem lookup_eq {n : ℕ} (w : I → K) (key : I → Fin n) (table : Fin n → K) :
    lookup w key table = ∑ i, w i * table (key i) := by
  simp only [lookup, histogram, Finset.sum_mul, ite_mul, zero_mul]
  rw [Finset.sum_comm]
  simp

/-- Nonzero nibble factors use the lower triangle, including its
diagonal. Every pair with a zero factor shares the unused index zero. -/
def triangularIndex (l h : ℕ) : ℕ := h * (h - 1) / 2 + l

def productIndex (x y : Fin 16) : ℕ :=
  if min x.val y.val = 0 then 0
  else triangularIndex (min x.val y.val) (max x.val y.val)

theorem product_bound : ∀ x y : Fin 16, productIndex x y ≤ 120 := by decide

def productKey (x y : Fin 16) : Fin 128 :=
  ⟨productIndex x y, Nat.lt_of_le_of_lt (product_bound x y) (by decide)⟩

theorem key_symm (x y : Fin 16) : productKey x y = productKey y x := by
  ext
  simp [productKey, productIndex, Nat.min_comm x.val, Nat.max_comm x.val]

private theorem triangle_row (l h : Fin 16) (pos : 0 < l) (le : l ≤ h) :
    (productKey l h).val = triangularIndex l.val h.val := by
  have hl : 0 < l.val := pos
  have hh : l.val ≤ h.val := le
  simp [productKey, productIndex, min_eq_left hh, max_eq_right hh, Nat.ne_of_gt hl]

private theorem triangle_lt (a b c d : Fin 16) (ha : 0 < a) (hab : a ≤ b)
    (hc : 0 < c) (hcd : c ≤ d) (hbd : b < d) : productKey a b < productKey c d := by
  have upper : ∀ x y : Fin 16, x < y →
      triangularIndex x.val x.val ≤ y.val * (y.val - 1) / 2 := by decide
  have h := upper b d hbd
  change (productKey a b).val < (productKey c d).val
  rw [triangle_row a b ha hab, triangle_row c d hc hcd]
  unfold triangularIndex at *
  omega

/-- The Rust table initialization makes exactly one write for each
nonzero unordered pair. No two different sorted pairs share a slot. -/
theorem distinct_products (a b c d : Fin 16) (ha : 0 < a) (hab : a ≤ b)
    (hc : 0 < c) (hcd : c ≤ d) (e : productKey a b = productKey c d) : a = c ∧ b = d := by
  rcases lt_trichotomy b d with h | h | h
  · exact False.elim ((triangle_lt a b c d ha hab hc hcd h).ne e)
  · subst d
    have v := congrArg Fin.val e
    rw [triangle_row a b ha hab, triangle_row c b hc hcd] at v
    unfold triangularIndex at v
    exact ⟨Fin.ext (Nat.add_left_cancel v), rfl⟩
  · exact False.elim ((triangle_lt c d a b hc hcd ha hab h).ne e.symm)

/-- Model writing each sorted, nonzero product into a zero table. -/
def productTable (v : Fin 16 → K) (k : Fin 128) : K :=
  ∑ h : Fin 16, ∑ l : Fin 16,
    if 0 < l ∧ l ≤ h ∧ productKey l h = k then v l * v h else 0

private theorem sorted_product (v : Fin 16 → K) (zero : v 0 = 0)
    (x y : Fin 16) (le : x ≤ y) :
    productTable v (productKey x y) = v x * v y := by
  by_cases e : x = 0
  · subst x
    have none (l h : Fin 16) : ¬ (0 < l ∧ l ≤ h ∧ productKey l h = productKey 0 y) := by
      rintro ⟨hl, hh, eq⟩
      have key0 : (productKey 0 y).val = 0 := by simp [productKey, productIndex]
      have he := congrArg Fin.val eq
      rw [triangle_row l h hl hh, key0] at he
      unfold triangularIndex at he
      omega
    simp [productTable, none, zero]
  · have pos : 0 < x := by omega
    have slot (l h : Fin 16) : (0 < l ∧ l ≤ h ∧ productKey l h = productKey x y) ↔
        h = y ∧ l = x := by
      constructor
      · rintro ⟨hl, hh, eq⟩
        exact (distinct_products l h x y hl hh pos le eq).symm
      · rintro ⟨rfl, rfl⟩
        exact ⟨pos, le, rfl⟩
    simp only [productTable, slot, ite_and]
    simp

theorem nibble_lookup (v : Fin 16 → K) (zero : v 0 = 0) (w : I → K)
    (x y : I → Fin 16) :
    lookup w (fun i => productKey (x i) (y i)) (productTable v) =
      ∑ i, w i * (v (x i) * v (y i)) := by
  rw [lookup_eq]
  apply Finset.sum_congr rfl
  intro i _
  rcases le_total (x i) (y i) with h | h
  · rw [sorted_product v zero _ _ h]
  · rw [key_symm, sorted_product v zero _ _ h, mul_comm (v (y i))]

/-- The ARM64 histogram uses the byte itself as its index. -/
def directKey (x y : Fin 16) : Fin 256 := ⟨x.val + 16 * y.val, by omega⟩

/-- Fill both orders of a sorted product, leaving all zero factors at zero. -/
def directTable (v : Fin 16 → K) (k : Fin 256) : K :=
  let x : Fin 16 := ⟨k.val % 16, by omega⟩
  let y : Fin 16 := ⟨k.val / 16, by omega⟩
  if x = 0 ∨ y = 0 then 0 else v (min x y) * v (max x y)

theorem direct_product (v : Fin 16 → K) (zero : v 0 = 0) (x y : Fin 16) :
    directTable v (directKey x y) = v x * v y := by
  have lo : (⟨(directKey x y).val % 16, by omega⟩ : Fin 16) = x := by
    apply Fin.ext
    simp only [directKey]
    omega
  have hi : (⟨(directKey x y).val / 16, by omega⟩ : Fin 16) = y := by
    apply Fin.ext
    simp only [directKey]
    omega
  simp only [directTable, lo, hi]
  split
  · rename_i e
    rcases e with rfl | rfl <;> simp [zero]
  · rcases le_total x y with le | le
    · rw [min_eq_left le, max_eq_right le]
    · rw [min_eq_right le, max_eq_left le, mul_comm]

/-- Both layouts give the same sum for arbitrary weights and repeated keys. -/
theorem direct_eq_compact (v : Fin 16 → K) (zero : v 0 = 0) (w : I → K)
    (x y : I → Fin 16) :
    lookup w (fun i => directKey (x i) (y i)) (directTable v) =
      lookup w (fun i => productKey (x i) (y i)) (productTable v) := by
  rw [nibble_lookup v zero, lookup_eq]
  simp only [direct_product v zero]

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

/-- Reading bytes 0,1 and 4,5 from one difference gives the two
independent 16-call lookups used by paired_products. -/
theorem paired_offsets (x : BitVec 64) (side j : Fin 2) :
    ((x ^^^ (x >>> 16)).extractLsb' (8 * (4 * side.val + j.val)) 8).toFin =
      deltaByte (32 * side.val) x j := by
  unfold deltaByte
  congr 1
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  simp only [BitVec.getLsbD_extractLsb', BitVec.getLsbD_ushiftRight,
    hi, decide_true, Bool.true_and]
  rw [show 8 * (4 * side.val + j.val) + i = 32 * side.val + (8 * j.val + i) from by omega]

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

/-- Each input consists of one or two 64-bit words per gate. Transpose
the XOR differences into byte columns, at byte offset 8*k+b. -/
abbrev Tile (n : ℕ) := Fin n → Fin 64 → BitVec 64

def column {n : ℕ} (lo hi : Tile n) (j : Fin (n * 8)) (gate : Fin 64) : Fin 256 :=
  let (k, b) := finProdFinEquiv.symm j
  ((lo k gate ^^^ hi k gate).extractLsb' (8 * b.val) 8).toFin

def directWords {n : ℕ} (u : Fin (n * 8) → Fin 8 → K) (lo hi : Tile n) (gate : Fin 64) : K :=
  ∑ k, ∑ b, ∑ i : Fin 8,
    if (lo k gate).getLsbD (8 * b.val + i.val) ^^ (hi k gate).getLsbD (8 * b.val + i.val)
    then u (finProdFinEquiv (k, b)) i else 0

/-- BitFold's contract is the weighted sum of the set bits in each
column. This equation checks the layout at its call site. -/
theorem gate_columns {n : ℕ} (u : Fin (n * 8) → Fin 8 → K) (lo hi : Tile n) (gate : Fin 64) :
    (∑ j, byteTable u j (column lo hi j gate)) = directWords u lo hi gate := by
  rw [← Equiv.sum_comp finProdFinEquiv, Fintype.sum_prod_type]
  simp only [column, byteTable, directWords, Equiv.symm_apply_apply,
    BitVec.ofFin_toFin, BitVec.getLsbD_extractLsb', BitVec.getLsbD_xor, Fin.isLt,
    decide_true, Bool.true_and]

/-- Groups of four products cover every gate in a 64-gate tile once. -/
theorem gate_tile {n : ℕ} (u : Fin (n * 8) → Fin 8 → K) (w : Fin 64 → K)
    (a b x y : Tile n) :
    (∑ i : Fin 16, ∑ j : Fin 4,
      let g := finProdFinEquiv (i, j)
      ((∑ k, byteTable u k (column a b k g)) *
       (∑ k, byteTable u k (column x y k g))) * w g) =
    ∑ g, w g * (directWords u a b g * directWords u x y g) := by
  let order : Fin 16 × Fin 4 ≃ Fin 64 := finProdFinEquiv
  conv_rhs => rw [← Equiv.sum_comp order, Fintype.sum_prod_type]
  simp only [gate_columns, order]
  apply Finset.sum_congr rfl
  intro i _
  apply Finset.sum_congr rfl
  intro j _
  exact mul_comm _ _

/-- The block API uses at least 513 active calls. The packed workspace
holds enough bytes for every 256-call field row including its selector. -/
theorem packed_capacity (active : ℕ) (h : 513 ≤ active) :
    ((active + 255) / 256) * (11905 * 24) ≤ ((active + 63) / 64) * (10752 * 16) := by
  omega

/-- Switching one round earlier fits the same buffer, even when the
last field row has only one packed plane of active calls. -/
theorem packed_capacity_arm64 (active : ℕ) (h : 513 ≤ active) :
    ((active + 127) / 128) * (11905 * 24) ≤ ((active + 63) / 64) * (10752 * 16) := by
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

/-- Pack two differences of adjacent nibbles and both halves of a
byte difference into each 16-bit group. The fifth input is their XOR. -/
def columnInputs (x : BitVec 64) : BitVec 64 × BitVec 64 :=
  let a := delta x 4
  ((delta x 8 &&& 0x00ff00ff00ff00ff#64) |||
   ((a &&& 0x000f000f000f000f#64) <<< 8) |||
   ((a &&& 0x0f000f000f000f00#64) <<< 4), delta a 8)

theorem column_inputs (x : BitVec 64) :
    ∀ i : Fin 4, ∀ k : Fin 4, let j := 16*i.val + k.val
    (columnInputs x).1.getLsbD j = (delta x 8).getLsbD j ∧
    (columnInputs x).1.getLsbD (j+4) = (delta x 8).getLsbD (j+4) ∧
    (columnInputs x).1.getLsbD (j+8) = (delta x 4).getLsbD j ∧
    (columnInputs x).1.getLsbD (j+12) = (delta x 4).getLsbD (j+8) ∧
    (columnInputs x).2.getLsbD j =
      ((delta x 8).getLsbD j ^^ (delta x 8).getLsbD (j+4)) := by
  simp +decide [Fin.forall_fin_succ, columnInputs, delta, BitVec.getLsbD_shiftLeft,
    BitVec.getLsbD_ushiftRight, Bool.xor_left_comm, Bool.xor_comm]

/-- In each 16-bit group of the fourth word, the low two bits of
each nibble hold the separate mixed products. The upper two bits
give eight products for the fifth input. -/
def combineColumn (m n s p : BitVec 64) : BitVec 64 :=
  (m &&& 0x1111111111111111#64) |||
  ((n &&& 0x1111111111111111#64) <<< 1) |||
  ((s &&& 0x0003000300030003#64) <<< 2) |||
  ((s &&& 0x000c000c000c000c#64) <<< 4) |||
  ((p &&& 0x0003000300030003#64) <<< 10) |||
  ((p &&& 0x000c000c000c000c#64) <<< 12)

theorem combine_column (m n s p : BitVec 64) :
    ∀ i : Fin 4, ∀ k : Fin 4, let j := 16*i.val
      let col := combineColumn m n s p
      let slot := 4*(k.val / 2) + 2 + k.val % 2
      col.getLsbD (j+4*k.val) = m.getLsbD (j+4*k.val) ∧
      col.getLsbD (j+4*k.val+1) = n.getLsbD (j+4*k.val) ∧
      col.getLsbD (j+slot) = s.getLsbD (j+k.val) ∧
      col.getLsbD (j+8+slot) = p.getLsbD (j+k.val) := by
  simp +decide [Fin.forall_fin_succ, combineColumn, BitVec.getLsbD_shiftLeft]

/-- One bit per group remains. These are the four outputs of bitSums
on the histogram indexed by this key. -/
def tailKey (m : BitVec 64) : BitVec 64 :=
  let bits := m &&& 0x0001000100010001#64
  ((bits * 0x0001000200040008#64) >>> 48) &&& 15#64

private def sparse (a b c d : Bool) : BitVec 64 :=
  (BitVec.ofBool a).setWidth 64 |||
  ((BitVec.ofBool b).setWidth 64 <<< 16) |||
  ((BitVec.ofBool c).setWidth 64 <<< 32) |||
  ((BitVec.ofBool d).setWidth 64 <<< 48)

private theorem sparse_mask (m : BitVec 64) :
    m &&& 0x0001000100010001#64 =
      sparse (m.getLsbD 0) (m.getLsbD 16) (m.getLsbD 32) (m.getLsbD 48) := by
  have h : ∀ i : Fin 64, (m &&& 0x0001000100010001#64).getLsbD i.val =
      (sparse (m.getLsbD 0) (m.getLsbD 16) (m.getLsbD 32) (m.getLsbD 48)).getLsbD i.val := by
    simp +decide [Fin.forall_fin_succ, sparse, BitVec.getLsbD_ofBool]
  exact BitVec.eq_of_getLsbD_eq (fun i hi => h ⟨i,hi⟩)

theorem tail_key (m : BitVec 64) :
    ∀ i : Fin 4, (tailKey m).getLsbD i.val = m.getLsbD (16*i.val) := by
  simp only [Fin.forall_fin_succ, tailKey, sparse_mask, Fin.val_zero, Fin.val_succ,
    Fin.forall_fin_zero, and_true, Nat.reduceAdd, Nat.reduceMul]
  cases m.getLsbD 0 <;> cases m.getLsbD 16 <;> cases m.getLsbD 32 <;> cases m.getLsbD 48 <;>
    decide

def interpolate (lo hi mix t : K) : K := lo + t * (lo + hi + (1+t) * mix)

def project (a b : I → K) (t : K) : I → K := fun i => a i + t * (a i + b i)

def weighted (w a x : I → K) : K := ∑ i, w i * (a i * x i)

theorem interpolate_weighted (two : (1 : K)+1 = 0) (a b x y w : I → K) (t : K) :
    interpolate (weighted w a x) (weighted w b y) (weighted w (a+b) (x+y)) t =
      weighted w (project a b t) (project x y t) := by
  exact combine_products two a b x y w t

/-- The nine column sums in a nibble can all be formed before either
challenge. Evaluating them in transcript order is the direct dot product
of the two multilinear evaluations, for arbitrary gate weights. -/
theorem nine_columns (two : (1 : K)+1 = 0)
    (a b c d x y z u w : I → K) (r t : K) :
    interpolate
      (interpolate (weighted w a x) (weighted w b y) (weighted w (a+b) (x+y)) r)
      (interpolate (weighted w c z) (weighted w d u) (weighted w (c+d) (z+u)) r)
      (interpolate (weighted w (a+c) (x+z)) (weighted w (b+d) (y+u))
        (weighted w ((a+c)+(b+d)) ((x+z)+(y+u))) r) t =
      weighted w (project (project a b r) (project c d r) t)
        (project (project x y r) (project z u r) t) := by
  have linear (i j k l : I → K) :
      project (i+k) (j+l) r = project i j r + project k l r := by
    funext m
    simp only [project, Pi.add_apply]
    ring
  rw [interpolate_weighted two, interpolate_weighted two, interpolate_weighted two,
      linear, linear, interpolate_weighted two]

/-- The two diagonal products and the XOR product share three
positions of a five-bit key with both adjacent-pair products. -/
theorem binary_round (two : (1 : K)+1 = 0) (a b x y w : I → K)
    (key : I → Fin 5 → Bool) (lo hi mix : Fin 5)
    (low : ∀ i, (if key i lo then (1 : K) else 0) = a i * x i)
    (high : ∀ i, (if key i hi then (1 : K) else 0) = b i * y i)
    (mixed : ∀ i, (if key i mix then (1 : K) else 0) = (a i+b i) * (x i+y i)) (t : K) :
    let s := bitSums 5 (fun k => ∑ j, if key j = k then w j else 0)
    s lo + t*(s lo + s hi + (1+t)*s mix) =
      ∑ i, w i * ((a i+t*(a i+b i))*(x i+t*(x i+y i))) := by
  have select (bit : Fin 5) :
      bitSums 5 (fun k => ∑ j, if key j = k then w j else 0) bit =
        ∑ i, w i * (if key i bit then 1 else 0) := by
    rw [bitSums_eq]
    simp [mul_ite]
  simp only [select, low, high, mixed]
  exact combine_products two a b x y w t

/-- The three lookup keys denote the low nibble, high nibble and
their bitwise XOR in both operands. In the binary field the third
evaluation is the sum of the other two for each operand. -/
theorem byte_round {n : ℕ} (two : (1 : K)+1 = 0)
    (a b x y w : I → K) (lo hi mix : I → Fin n) (table : Fin n → K)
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
