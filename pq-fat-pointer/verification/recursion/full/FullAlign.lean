module
public import Wiring

/-!
The alignment map in `engine/src/flat/full/align.rs`. The three input limbs
are ordered from low to high. A table lookup denotes the sum of the basis
weights selected by that byte. This is the mathematical BitFold contract.
-/
@[expose] public section
namespace Compact.Align

structure Row where
  x : UInt64
  y : UInt64
  z : UInt64

/-- The scalar reference visits each set bit of each limb. -/
def Row.bit (e : Row) (i : ℕ) : Bool :=
  if i < 64 then e.x.toNat.testBit i
  else if i < 128 then e.y.toNat.testBit (i - 64)
  else e.z.toNat.testBit (i - 128)

/-- The low two limbs are combined before conversion to 16 bytes. -/
def Row.head (e : Row) : ℕ := e.x.toNat ||| (e.y.toNat <<< 64)

theorem head_fits (e : Row) : e.head < 2 ^ 128 := by
  have hx := e.x.toNat_lt
  have hy := e.y.toNat_lt
  apply Nat.or_lt_two_pow
  · omega
  · rw [Nat.shiftLeft_eq]
    omega

theorem head_bit (e : Row) {i : ℕ} (hi : i < 128) :
    e.head.testBit i = e.bit i := by
  rw [Row.head, Nat.testBit_or, Nat.testBit_shiftLeft, Row.bit]
  by_cases h : i < 64
  · simp [h, show ¬ i ≥ 64 by omega]
  · have zero : e.x.toNat.testBit i = false :=
      Nat.testBit_lt_two_pow (lt_of_lt_of_le e.x.toNat_lt
        (Nat.pow_le_pow_right (by decide) (by omega)))
    simp [zero, h, hi, show i ≥ 64 by omega]

def byte (v j : ℕ) : UInt8 := UInt8.ofNat (v >>> (8 * j))

theorem byte_bit (v j : ℕ) {k : ℕ} (hk : k < 8) :
    (byte v j).toNat.testBit k = v.testBit (8 * j + k) := by
  rw [byte, UInt8.toNat_ofNat', Nat.testBit_mod_two_pow, Nat.testBit_shiftRight]
  simp [hk]

variable {F : Type} [CommSemiring F]

/-- State the little-endian byte-table operation independently of a backend. -/
def foldBytes (n v : ℕ) (b : ℕ → F) : F :=
  ∑ j ∈ Finset.range n, ∑ k ∈ Finset.range 8,
    if (byte v j).toNat.testBit k then b (8 * j + k) else 0

theorem fold_bits (n v : ℕ) (b : ℕ → F) :
    foldBytes n v b = ∑ i ∈ Finset.range (8 * n), if v.testBit i then b i else 0 := by
  unfold foldBytes
  induction n with
  | zero => simp
  | succ n ih =>
    rw [Finset.sum_range_succ, ih, Nat.mul_succ, Finset.sum_range_add]
    congr 1
    refine Finset.sum_congr rfl fun k hk => ?_
    rw [byte_bit v n (Finset.mem_range.mp hk)]

def phi (e : Row) (basis : ℕ → F) : F :=
  ∑ i ∈ Finset.range 192, if e.bit i then basis i else 0

def packed (e : Row) (basis : ℕ → F) (mix : F) : F :=
  foldBytes 16 e.head (fun i => mix * basis i) +
    foldBytes 8 e.z.toNat (fun i => mix * basis (128 + i))

/-- All 192 coordinates, including the three limb boundaries, for arbitrary
basis elements and mixing scalar. No nonzero or independence premise. -/
theorem mixed_eq (e : Row) (basis : ℕ → F) (mix : F) :
    packed e basis mix = mix * phi e basis := by
  rw [packed, fold_bits, fold_bits, phi, Finset.mul_sum, show 192 = 128 + 64 from rfl,
    Finset.sum_range_add]
  congr 1
  · refine Finset.sum_congr rfl fun i hi => ?_
    rw [head_bit e (Finset.mem_range.mp hi)]
    simp [mul_ite]
  · refine Finset.sum_congr rfl fun i _ => ?_
    simp [Row.bit, show ¬ 128 + i < 64 by omega, show ¬ 128 + i < 128 by omega, mul_ite]

/-- Consecutive blocks clipped to the number of real entries. -/
def block (width n j : ℕ) :=
  (List.range (min width (n - j * width))).map fun i => j * width + i

def blocks (width n : ℕ) :=
  (List.range ((n + width - 1) / width)).map (block width n)

theorem block_prefix (width n count : ℕ) :
    ((List.range count).map (block width n)).flatten = List.range (min n (count * width)) := by
  induction count with
  | zero => simp
  | succ k ih =>
    rw [List.range_succ, List.map_append, List.flatten_append, ih, Nat.succ_mul]
    simp only [List.map_singleton, List.flatten_singleton, block]
    by_cases h : k * width ≤ n
    · rw [min_eq_right h, show min n (k * width + width) =
        k * width + min width (n - k * width) by omega, List.range_add]
    · simp [min_eq_left (show n ≤ k * width by omega), Nat.sub_eq_zero_of_le (show n ≤ k * width by omega),
        min_eq_left (show n ≤ k * width + width by omega)]

theorem coverage {width : ℕ} (hw : 0 < width) (n : ℕ) :
    (blocks width n).flatten = List.range n := by
  rw [blocks, block_prefix, min_eq_left]
  have := Nat.div_add_mod' (n + width - 1) width
  have := Nat.mod_lt (n + width - 1) hw
  omega

/-- For one bit position, the worker fold adds one indexed contribution
per word. Each worker may execute in any order, including the short tail. -/
def contribution (words : ℕ → UInt64) (weights : ℕ → F) (j : Fin 64) (i : ℕ) : F :=
  if (words i).toNat.testBit j.val then weights i else 0

def workers (order : List (List ℕ)) (f : ℕ → F) :=
  (order.map fun chunk => (chunk.map f).sum).sum

theorem slices (n : ℕ) (words : ℕ → UInt64) (weights : ℕ → F) (j : Fin 64)
    {order : List (List ℕ)} (h : order.Perm (blocks 2048 n)) :
    workers order (contribution words weights j) =
      ((List.range n).map (contribution words weights j)).sum := by
  have p : order.flatten.Perm (List.range n) := by
    simpa only [coverage (by decide : 0 < 2048)] using h.flatten
  have eq := (p.map (contribution words weights j)).sum_eq
  rw [List.map_flatten, List.sum_flatten, List.map_map] at eq
  exact eq

def serialSlices (n : ℕ) (words : ℕ → UInt64) (weights : ℕ → F) (j : Fin 64) : F :=
  ((List.range n).map (contribution words weights j)).sum

def sliceOutput (n : ℕ) (words : ℕ → UInt64) (weights : ℕ → F) (order : List (List ℕ)) :
    Fin 64 → F :=
  if n ≤ 2048 then serialSlices n words weights
  else fun j => workers order (contribution words weights j)

/-- The short branch does not schedule workers. The long branch reduces
the same 64 outputs in any worker order, provided each block ran once. -/
theorem slice_output (n : ℕ) (words : ℕ → UInt64) (weights : ℕ → F)
    {order : List (List ℕ)} (h : 2048 < n → order.Perm (blocks 2048 n)) :
    sliceOutput n words weights order = serialSlices n words weights := by
  unfold sliceOutput
  split
  · rfl
  · next hn => exact funext fun j => slices n words weights j (h (by omega))

/-- A write contains the word index, then the two coefficients forwarded
to the full word and its low part respectively. -/
abbrev Write (F : Type) := ℕ × F × F

def direct (n : ℕ) (encode : F → Row) (eq basis : ℕ → F) (mix z : F) : List (Write F) :=
  (List.range n).map fun i => (i, mix * phi (encode (eq i)) basis, (mix * z) * eq i)

def emit (n : ℕ) (encode : F → Row) (eq basis : ℕ → F) (mix z : F) : List (Write F) :=
  if n < 1024 then direct n encode eq basis mix z else
  (blocks 64 n).flatten.map fun i => (i, packed (encode (eq i)) basis mix, (mix * z) * eq i)

/-- Same order, same weights and no padded writes, even for a partial batch. -/
theorem emitted (n : ℕ) (encode : F → Row) (eq basis : ℕ → F) (mix z : F) :
    emit n encode eq basis mix z = direct n encode eq basis mix z := by
  unfold emit
  split
  · rfl
  · simp only [coverage (by decide : 0 < 64), mixed_eq, direct]

theorem forward {A : Type} (step : A → Write F → A) (state : A)
    (n : ℕ) (encode : F → Row) (eq basis : ℕ → F) (mix z : F) :
    (emit n encode eq basis mix z).foldl step state =
      (direct n encode eq basis mix z).foldl step state := by
  rw [emitted]

end Compact.Align
