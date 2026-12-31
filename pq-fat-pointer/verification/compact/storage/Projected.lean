module

public import FieldWires

@[expose] public section

/-! Flat v5 retained witness, native-blake3/src/sumcheck/projected.rs.
    One source column has one 64-bit word per plane. Source rows already
    include their supplied carry tape. All calls in a processed group are
    active. Padding occupies whole, separately zeroed output slots. -/
namespace FatPointer.HashRounds.Projected
open Blake3 FieldWires Buckets

abbrev U := BitVec 64
abbrev Column64 := ℕ → U

inductive Round where
  | r4 | r5 | r6 | r7
  deriving DecidableEq, Repr

def width : Round → ℕ
  | .r4 => 16 | .r5 => 32 | .r6 => 64 | .r7 => 128

def span : Round → ℕ
  | .r7 => 4 | _ => 2

def outputs : Round → ℕ
  | .r4 => 4 | .r5 => 2 | _ => 1

def decode : ℕ → Option Round
  | 16 => some .r4 | 32 => some .r5 | 64 => some .r6 | 128 => some .r7 | _ => none

theorem geometry (r : Round) :
    decode (width r) = some r ∧ outputs r = span r * 32 / width r ∧
    2 * width r * outputs r = span r * 64 ∧ width r > 0 ∧ outputs r > 0 := by
  cases r <;> decide

/-- The independent reference works one bit at a time, in call order.
    It does not use either packer, masks, shifts or byte addressing. -/
def source (p : Column64) (t : ℕ) := (p (t / 64)).getLsbD (t % 64)

def first (r : Round) (j i : ℕ) := 2 * width r * j + i

def scalar (r : Round) (p : Column64) (j i : ℕ) :=
  source p (first r j i) ^^ source p (first r j i + width r)

def pack16 (x y : U) :=
  ((x ^^^ (x >>> 16)) &&& (0x0000ffff0000ffff : U)) |||
  ((y ^^^ (y <<< 16)) &&& (0xffff0000ffff0000 : U))

def pack32 (x y : U) :=
  ((x ^^^ (x >>> 32)) &&& (0x00000000ffffffff : U)) |||
  ((y ^^^ (y <<< 32)) &&& (0xffffffff00000000 : U))

/-- Physical storage in round four is a0,b0,a1,b1. The two calls to
    paired_keys take offsets 0 and 4 bytes, first as-is and then after
    shifting right 16. Wide BitFold calls use explicit zero second halves. -/
def packed (r : Round) (p : Column64) (j i : ℕ) : Bool :=
  match r with
  | .r4 => (pack16 (p 0) (p 1) >>> (16 * (j / 2))).getLsbD (32 * (j % 2) + i)
  | .r5 => (pack32 (p 0) (p 1) >>> (32 * j)).getLsbD i
  | .r6 => ((p 0 ^^^ p 1) ^^^ 0#64).getLsbD i
  | .r7 => let k := i / 64
           ((p k ^^^ p (k + 2)) ^^^ 0#64).getLsbD (i % 64)

set_option maxRecDepth 2048 in
private theorem masks16 : ∀ (q : Fin 2) (i : Fin 16),
    let t := 32 * q.val + i.val
    (0x0000ffff0000ffff : U).getLsbD t = true ∧
    (0xffff0000ffff0000 : U).getLsbD t = false ∧
    (0x0000ffff0000ffff : U).getLsbD (16+t) = false ∧
    (0xffff0000ffff0000 : U).getLsbD (16+t) = true := by decide

set_option maxRecDepth 2048 in
private theorem masks32 : ∀ i : Fin 32,
    (0x00000000ffffffff : U).getLsbD i.val = true ∧
    (0xffffffff00000000 : U).getLsbD i.val = false ∧
    (0x00000000ffffffff : U).getLsbD (32+i.val) = false ∧
    (0xffffffff00000000 : U).getLsbD (32+i.val) = true := by decide

theorem bits16 (p : Column64) (s q i : ℕ) (hs : s < 2) (hq : q < 2) (hi : i < 16) :
    (pack16 (p 0) (p 1) >>> (16*s)).getLsbD (32*q+i) =
    ((p s) ^^^ (p s >>> 16)).getLsbD (32*q+i) := by
  obtain ⟨a,b,c,d⟩ := masks16 ⟨q,hq⟩ ⟨i,hi⟩
  have h : 16 + (32*q+i) < 64 := by omega
  rcases (show s = 0 ∨ s = 1 by omega) with rfl | rfl
  · simp only [pack16, Nat.mul_zero, BitVec.getLsbD_ushiftRight, Nat.zero_add,
      BitVec.getLsbD_or, BitVec.getLsbD_and, a, b, Bool.and_true, Bool.and_false, Bool.or_false]
  · simp only [pack16, Nat.mul_one, BitVec.getLsbD_ushiftRight, BitVec.getLsbD_or,
      BitVec.getLsbD_and, c, d, Bool.and_false, Bool.and_true, Bool.false_or,
      BitVec.getLsbD_xor, BitVec.getLsbD_shiftLeft, h, decide_true, Bool.true_and,
      show ¬(16 + (32*q+i) < 16) by omega, decide_false, Bool.not_false, Nat.add_sub_cancel_left]
    exact Bool.xor_comm _ _

theorem bits32 (p : Column64) (s i : ℕ) (hs : s < 2) (hi : i < 32) :
    (pack32 (p 0) (p 1) >>> (32*s)).getLsbD i =
    ((p s) ^^^ (p s >>> 32)).getLsbD i := by
  obtain ⟨a,b,c,d⟩ := masks32 ⟨i,hi⟩
  have h : 32 + i < 64 := by omega
  rcases (show s = 0 ∨ s = 1 by omega) with rfl | rfl
  · simp only [pack32, Nat.mul_zero, BitVec.getLsbD_ushiftRight, Nat.zero_add,
      BitVec.getLsbD_or, BitVec.getLsbD_and, a, b, Bool.and_true, Bool.and_false, Bool.or_false]
  · simp only [pack32, Nat.mul_one, BitVec.getLsbD_ushiftRight, BitVec.getLsbD_or,
      BitVec.getLsbD_and, c, d, Bool.and_false, Bool.and_true, Bool.false_or,
      BitVec.getLsbD_xor, BitVec.getLsbD_shiftLeft, h, decide_true, Bool.true_and,
      show ¬(32+i < 32) by omega, decide_false, Bool.not_false, Nat.add_sub_cancel_left]
    exact Bool.xor_comm _ _

private theorem lane (p : Column64) (t s i : ℕ)
    (h : t / 64 = s ∧ t % 64 = i) : (p s).getLsbD i = source p t := by
  rw [source, h.1, h.2]

/-- The four readers preserve both halves and the destination order. -/
theorem packed_eq (r : Round) (p : Column64) (j i : ℕ)
    (hj : j < outputs r) (hi : i < width r) :
    packed r p j i = scalar r p j i := by
  cases r <;> simp only [outputs, width, packed, scalar, first] at *
  · rw [bits16 p _ _ _ (by omega) (by omega) hi]
    rw [BitVec.getLsbD_xor, BitVec.getLsbD_ushiftRight]
    exact congrArg₂ Bool.xor (lane p _ _ _ (by omega)) (lane p _ _ _ (by omega))
  · rw [bits32 p _ _ hj hi, BitVec.getLsbD_xor, BitVec.getLsbD_ushiftRight]
    exact congrArg₂ Bool.xor (lane p _ _ _ (by omega)) (lane p _ _ _ (by omega))
  · rw [BitVec.xor_zero, BitVec.getLsbD_xor]
    exact congrArg₂ Bool.xor (lane p _ _ _ (by omega)) (lane p _ _ _ (by omega))
  · rw [BitVec.xor_zero, BitVec.getLsbD_xor]
    exact congrArg₂ Bool.xor (lane p _ _ _ (by omega)) (lane p _ _ _ (by omega))

/-- A checker for a single exact group. Wrong widths, extra/missing
    words, invalid destinations and out-of-range lanes are rejected. -/
def checked (reader : Round → Column64 → ℕ → ℕ → Bool)
    (w : ℕ) (words : Array U) (j i : ℕ) : Option Bool :=
  match decode w with
  | none => none
  | some r =>
    if words.size = span r ∧ j < outputs r ∧ i < width r then
      some (reader r (fun k => words[k]?.getD 0) j i)
    else none

theorem checked_eq : checked packed = checked scalar := by
  funext w words j i
  cases hd : decode w with
  | none => simp only [checked, hd]
  | some r =>
    simp only [checked, hd]
    split
    · rename_i h
      exact congrArg some (packed_eq r _ j i h.2.1 h.2.2)
    · rfl

/-- A successful reader never exercises the default for a missing word.
    The two 16-bit slots of plane s select byte offsets 0 and 4. -/
theorem bounds (r : Round) (j i : ℕ) (hj : j < outputs r) (hi : i < width r) :
    first r j i / 64 < span r ∧ (first r j i + width r) / 64 < span r ∧
    (r = .r4 → 16 * (j / 2) < 64 ∧ 32 * (j % 2) + i + 16 * (j / 2) < 64) ∧
    (r = .r5 → 32 * j < 64 ∧ i + 32 * j < 64) ∧
    (r = .r7 → i / 64 < 2 ∧ i / 64 + 2 < 4) := by
  cases r <;> simp [span, first, width, outputs] at * <;> omega

/-- Compare with the byte keys used in Buckets.packed_products.
    The side parameter is the selected source plane. -/
theorem keys16 (p : Column64) (s q b : Fin 2) :
    ((pack16 (p 0) (p 1) >>> (16*s.val)).extractLsb' (8*(4*q.val+b.val)) 8).toFin =
    deltaByte (32*q.val) (p s.val) b := by
  rw [← paired_offsets]
  congr 1
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  simp only [BitVec.getLsbD_extractLsb', hi, decide_true, Bool.true_and]
  rw [show 8*(4*q.val+b.val)+i = 32*q.val + (8*b.val+i) by omega]
  exact bits16 p s.val q.val _ s.isLt q.isLt (by omega)

theorem keys32 (p : Column64) (s : Fin 2) (b : Fin 4) :
    ((pack32 (p 0) (p 1) >>> (32*s.val)).extractLsb' (8*b.val) 8).toFin =
    deltaByte 0 (p s.val) b := by
  unfold deltaByte
  congr 1
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  simp only [BitVec.getLsbD_extractLsb', hi, decide_true, Bool.true_and]
  rw [bits32 p s.val _ s.isLt (by omega)]
  simp

/-- The one-word and two-word BitFold inputs use a zero right operand
    after the difference. This preserves the k,b byte order and gate. -/
theorem wide_keys {n : ℕ} (lo hi : Tile n) (byte : Fin (n * 8)) (g : Fin 64) :
    column (fun k i => lo k i ^^^ hi k i) (fun _ _ => 0) byte g =
    column lo hi byte g := by
  simp [column]

abbrev Cache := BitIndex → Column64

def active (c : Cache) (t : ℕ) : Bits := fun b => source (c b) t

def projected (r : Round) (c : Cache) (j i : ℕ) : Bits := fun b => packed r (c b) j i

theorem inputs (r : Round) (c : Cache) (j i : ℕ)
    (hj : j < outputs r) (hi : i < width r) :
    projected r c j i = FieldWires.add (active c (first r j i))
      (active c (first r j i + width r)) := by
  funext b
  exact packed_eq r (c b) j i hj hi

/-- Every shared affine constant cancels. In particular the IV is
    selected on both input rows and disabled on the projected row.
    Neither carry validity nor an honest-witness premise is needed. -/
theorem cancel (r : Round) (c : Cache) (j i : ℕ)
    (hj : j < outputs r) (hi : i < width r) (f : Bits → Bool → Bool) (lin : Linear f) :
    f (projected r c j i) false =
    (f (active c (first r j i)) true ^^ f (active c (first r j i + width r)) true) := by
  rw [inputs r c j i hj hi]
  exact lin _ _ true true

def operands (g : Gate) (a : Bits) (v : Bool) :=
  (select g Wire.x a v, select g Wire.y a v)

theorem operands_eq (r : Round) (c : Cache) (j i : ℕ)
    (hj : j < outputs r) (hi : i < width r) (g : Gate) :
    operands g (projected r c j i) false =
    let x := operands g (active c (first r j i)) true
    let y := operands g (active c (first r j i + width r)) true
    (x.1 ^^ y.1, x.2 ^^ y.2) := by
  exact Prod.ext
    (cancel r c j i hj hi _ (select_linear g Wire.x (by intros; rfl)))
    (cancel r c j i hj hi _ (select_linear g Wire.y (by intros; rfl)))

variable {K : Type} [Field K]

/-- Use arbitrary (in particular, equality-table) lane weights.
    The two ordinary sides use active IVs and their original offsets. -/
def side (r : Round) (c : Cache) (j offset : ℕ) (u : Fin (width r) → K) : Row K :=
  fun g =>
    let term := fun i : Fin (width r) => load (K := K)
      (raw (active c (first r j i.val + offset)) true) g
    ⟨∑ i, u i * (term i).x, ∑ i, u i * (term i).y, ∑ i, u i * (term i).z⟩

def weighted (r : Round) (c : Cache) (j : ℕ) (u : Fin (width r) → K) (w : Gate → K) : K :=
  ∑ g, if g.1.val < 336 then
    w g * ((∑ i, u i * embed (select g Wire.x (projected r c j i.val) false)) *
           (∑ i, u i * embed (select g Wire.y (projected r c j i.val) false))) else 0

/-- The product is formed after the two weighted sums. The condition
    below retains precisely the 336*32 carry-gate products. -/
theorem curvature_eq (two : (1 : K) + 1 = 0) (r : Round) (c : Cache)
    (j : ℕ) (hj : j < outputs r) (u : Fin (width r) → K) (w : Gate → K) :
    weighted r c j u w =
    HashRounds.curvature w (side r c j 0 u) (side r c j (width r) u) := by
  have eq (g : Gate) (i : Fin (width r)) (p : Wire → Word)
      (h : ∀ a b, p (xorWire a b) = p a ^^^ p b) :
      (embed (select g p (projected r c j i.val) false) : K) =
      embed (select g p (active c (first r j i.val)) true) +
      embed (select g p (active c (first r j i.val + width r)) true) := by
    rw [cancel r c j i.val hj i.isLt _ (select_linear g p h), embed_add two]
  have hx (g : Gate) (i : Fin (width r)) := eq g i Wire.x (by intros; rfl)
  have hy (g : Gate) (i : Fin (width r)) := eq g i Wire.y (by intros; rfl)
  simp only [weighted, hx, hy, mul_add, Finset.sum_add_distrib]
  simp only [HashRounds.curvature, side, load, Nat.add_zero, select, mul_add]

def groups (r : Round) (planes : ℕ) := planes / span r
def live (r : Round) (planes : ℕ) := groups r planes * outputs r

/-- The domain prefix is partitioned by complete groups. Local order
    j is destination order within each group. -/
theorem group_address (r : Round) (planes t i : ℕ)
    (ht : t < live r planes) (hi : i < width r) :
    t / outputs r < groups r planes ∧ t % outputs r < outputs r ∧
    64 * (t / outputs r * span r) + first r (t % outputs r) i = first r t i ∧
    first r t i + width r < 64 * planes := by
  cases r <;> simp only [live, groups, first, span, outputs, width] at * <;> omega

/-- Prefix, slot count, and dense overwrite capacity for 1,024 signatures. -/
theorem flat_shape (r : Round) :
    1024 * 561 = 64 * 8976 ∧ 8976 % span r = 0 ∧
    2 * width r * live r 8976 = 1024 * 561 ∧
    live r 8976 ≤ 2^20 / (2 * width r) ∧
    8976 * 11904 * 8 ≥ (1024 * 561 / 256) * (11904 + 1) * 24 := by
  cases r <;> decide


def window (r : Round) (c : Cache) (group : ℕ) : Cache :=
  fun b k => c b (group * span r + k)

private theorem active_window (r : Round) (c : Cache) (group t : ℕ) :
    active (window r c group) t = active c (64 * (group * span r) + t) := by
  funext b
  unfold active source window
  rw [show (64 * (group * span r) + t) / 64 = group * span r + t / 64 by omega,
      show (64 * (group * span r) + t) % 64 = t % 64 by omega]

theorem side_window (r : Round) (c : Cache) (planes t : ℕ) (ht : t < live r planes)
    (offset : ℕ) (u : Fin (width r) → K) :
    side r (window r c (t / outputs r)) (t % outputs r) offset u = side r c t offset u := by
  have h (i : Fin (width r)) :
      active (window r c (t / outputs r)) (first r (t % outputs r) i.val + offset) =
      active c (first r t i.val + offset) := by
    rw [active_window, ← Nat.add_assoc, (group_address r planes t i.val ht i.isLt).2.2.1]
  funext g
  simp only [side, h]

/-- Output slots use the original order, with a whole-slot zero suffix. -/
def late (r : Round) (c : Cache) (planes t : ℕ) (u : Fin (width r) → K) (w : Gate → K) : K :=
  if t < live r planes then
    weighted r (window r c (t / outputs r)) (t % outputs r) u w
  else 0

def paddedSide (r : Round) (c : Cache) (planes t offset : ℕ)
    (u : Fin (width r) → K) : Row K :=
  if first r t 0 < 64 * planes then side r c t offset u else fun _ => ⟨0,0,0⟩

/-- A live slot contains both complete width-sized halves. There is
    no mixed active and inactive pair at the boundary. -/
theorem complete_groups (r : Round) (planes t : ℕ) (h : planes % span r = 0) :
    (t < live r planes ↔ first r t 0 < 64 * planes) ∧
    (t < live r planes ↔ first r (t+1) 0 ≤ 64 * planes) := by
  cases r <;> simp only [first, width, live, groups, span, outputs] at * <;> omega

theorem late_eq (two : (1 : K) + 1 = 0) (r : Round) (c : Cache) (planes t : ℕ)
    (h : planes % span r = 0) (u : Fin (width r) → K) (w : Gate → K) :
    late r c planes t u w =
    HashRounds.curvature w (paddedSide r c planes t 0 u) (paddedSide r c planes t (width r) u) := by
  by_cases ht : t < live r planes
  · have h' := (complete_groups r planes t h).1.mp ht
    have hj := Nat.mod_lt t (geometry r).2.2.2.2
    rw [late, ite_eq_left ht, curvature_eq two r _ _ hj, side_window r c planes t ht,
      side_window r c planes t ht, paddedSide, paddedSide, ite_eq_left h', ite_eq_left h']
  · have h' := mt (complete_groups r planes t h).1.mpr ht
    simp [late, paddedSide, ht, h', HashRounds.curvature]

/-! Bridge from projected witness bits to whole post-wire registers. -/

/-- A transposed wire output is computed independently at every bit.
    This is the definition of the bit-sliced operation in the model. -/
def word64 (f : Bits → Bool → Bool) (v : Bool) (input : BitIndex → U) : U :=
  (BitVec.ofBoolListLE (List.ofFn fun i : Fin 64 => f (fun b => (input b).getLsbD i.val) v)).cast
    (by simp)

theorem word64_bit (f : Bits → Bool → Bool) (v : Bool) (input : BitIndex → U)
    (i : ℕ) (hi : i < 64) :
    (word64 f v input).getLsbD i = f (fun b => (input b).getLsbD i) v := by
  rw [word64, BitVec.getLsbD_cast, BitVec.getLsbD_ofBoolListLE, List.getD_eq_getElem?_getD,
    List.getElem?_ofFn, dite_eq_left hi]
  rfl

/-- One register per wire, except round seven where the low and
    high 64-bit halves are distinct registers. -/
def register (r : Round) (p : Column64) (k : ℕ) : U :=
  match r with
  | .r4 => pack16 (p 0) (p 1)
  | .r5 => pack32 (p 0) (p 1)
  | .r6 => p 0 ^^^ p 1
  | .r7 => p k ^^^ p (k+2)

def address (r : Round) (j i : ℕ) : ℕ × ℕ :=
  match r with
  | .r4 => (0, 16 * (j / 2) + (32 * (j % 2) + i))
  | .r5 => (0, 32 * j + i)
  | .r6 => (0, i)
  | .r7 => (i / 64, i % 64)

theorem addressed (r : Round) (p : Column64) (j i : ℕ) :
    (register r p (address r j i).1).getLsbD (address r j i).2 = packed r p j i := by
  cases r <;> simp only [register, address, packed, BitVec.getLsbD_ushiftRight, BitVec.xor_zero]

/-- Every used physical bit has exactly one logical (slot,lane).
    This includes the interleaved 16-bit register. -/
theorem coverage (r : Round) (k b : ℕ) (hk : k < span r / 2) (hb : b < 64) :
    ∃! ji : ℕ × ℕ, ji.1 < outputs r ∧ ji.2 < width r ∧ address r ji.1 ji.2 = (k,b) := by
  cases r
  · refine ⟨(2 * ((b % 32) / 16) + b / 32, b % 16), ?_, ?_⟩
    · simp only [outputs, width, address, Prod.mk.injEq, span] at *; omega
    · rintro ⟨j,i⟩ h
      simp only [outputs, width, address, Prod.mk.injEq, span] at *
      omega
  · refine ⟨(b / 32, b % 32), ?_, ?_⟩
    · simp only [outputs, width, address, Prod.mk.injEq, span] at *; omega
    · rintro ⟨j,i⟩ h
      simp only [outputs, width, address, Prod.mk.injEq, span] at *
      omega
  · refine ⟨(0, b), ?_, ?_⟩
    · have hk0 : k = 0 := by
        simp only [span] at hk
        omega
      exact ⟨Nat.zero_lt_one, hb, by rw [hk0]; rfl⟩
    · rintro ⟨j,i⟩ h
      simp only [outputs, width, address, Prod.mk.injEq, span] at *
      omega
  · refine ⟨(0, 64*k+b), ?_, ?_⟩
    · simp only [outputs, width, address, Prod.mk.injEq, span] at *; omega
    · rintro ⟨j,i⟩ h
      simp only [outputs, width, address, Prod.mk.injEq, span] at *
      omega

/-- Original wire columns are evaluated on active calls, before any packing. -/
def wireColumn (c : Cache) (f : Bits → Bool → Bool) : Column64 :=
  fun k => word64 f true (fun b => c b k)

theorem wire_source (c : Cache) (f : Bits → Bool → Bool) (t : ℕ) :
    source (wireColumn c f) t = f (active c t) true := by
  rw [source, wireColumn, word64_bit _ _ _ _ (by omega)]
  rfl

/-- The projected path packs the inputs, then computes the wire with
    a zero IV. Its output register is what the key routines consume. -/
def postWire (r : Round) (c : Cache) (f : Bits → Bool → Bool) (k : ℕ) : U :=
  word64 f false (fun b => register r (c b) k)

theorem postWire_eq (r : Round) (c : Cache) (f : Bits → Bool → Bool) (lin : Linear f)
    (k : ℕ) (hk : k < span r / 2) :
    postWire r c f k = register r (wireColumn c f) k := by
  apply BitVec.eq_of_getLsbD_eq
  intro b hb
  obtain ⟨⟨j,i⟩, ⟨hj,hi,haddr⟩, _⟩ := coverage r k b hk hb
  have atBit (p : Column64) : (register r p k).getLsbD b = packed r p j i := by
    have h := addressed r p j i
    change address r j i = (k,b) at haddr
    rw [haddr] at h
    exact h
  rw [postWire, word64_bit _ _ _ _ hb, atBit]
  have bits : (fun x => (register r (c x) k).getLsbD b) = projected r c j i := by
    funext x
    exact atBit (c x)
  rw [bits, cancel r c j i hj hi f lin, packed_eq r _ j i hj hi, scalar,
    wire_source, wire_source]

/-- Both operands for each retained carry gate, including their complete
    post-wire bit patterns, agree with packing the ordinary wire outputs. -/
theorem registers (r : Round) (c : Cache) (g : Gate) (k : ℕ) (hk : k < span r / 2) :
    (postWire r c (select g Wire.x) k, postWire r c (select g Wire.y) k) =
    (register r (wireColumn c (select g Wire.x)) k,
     register r (wireColumn c (select g Wire.y)) k) := by
  exact Prod.ext
    (postWire_eq r c _ (select_linear g Wire.x (by intros; rfl)) k hk)
    (postWire_eq r c _ (select_linear g Wire.y (by intros; rfl)) k hk)

theorem carry_gate (g : Gate) :
    (finProdFinEquiv g).val = 32 * g.1.val + g.2.val ∧
    ((finProdFinEquiv g).val < 10752 ↔ g.1.val < 336) := by
  rw [finProdFinEquiv_apply_val]
  omega

theorem post16 (c : Cache) (f : Bits → Bool → Bool) (lin : Linear f) (s q b : Fin 2) :
    ((postWire .r4 c f 0 >>> (16*s.val)).extractLsb' (8*(4*q.val+b.val)) 8).toFin =
      deltaByte (32*q.val) (wireColumn c f s.val) b := by
  rw [postWire_eq .r4 c f lin 0 (by decide)]
  exact keys16 (wireColumn c f) s q b

theorem post32 (c : Cache) (f : Bits → Bool → Bool) (lin : Linear f) (s : Fin 2) (b : Fin 4) :
    ((postWire .r5 c f 0 >>> (32*s.val)).extractLsb' (8*b.val) 8).toFin =
      deltaByte 0 (wireColumn c f s.val) b := by
  rw [postWire_eq .r5 c f lin 0 (by decide)]
  exact keys32 (wireColumn c f) s b

/-- For both BitFold widths, replace the post-wire registers followed
    by zeros with the corresponding pair of ordinary active planes. -/
theorem postWide (r : Round) (hr : r = .r6 ∨ r = .r7) (c : Cache)
    (f : Fin 64 → Bits → Bool → Bool) (lin : ∀ g, Linear (f g))
    (byte : Fin (span r / 2 * 8)) (g : Fin 64) :
    column (fun k i => postWire r c (f i) k.val) (fun _ _ => 0) byte g =
    column (fun k i => wireColumn c (f i) k.val)
      (fun k i => wireColumn c (f i) (k.val + span r / 2)) byte g := by
  have eq (k : Fin (span r / 2)) (i : Fin 64) :
      postWire r c (f i) k.val =
      wireColumn c (f i) k.val ^^^ wireColumn c (f i) (k.val + span r / 2) := by
    rw [postWire_eq r c _ (lin i) k.val k.isLt]
    rcases hr with rfl | rfl
    · have hz : k.val = 0 := by have := k.isLt; simp only [span] at this; omega
      rw [hz]
      rfl
    · rfl
  simp only [eq]
  exact wide_keys (fun k i => wireColumn c (f i) k.val)
    (fun k i => wireColumn c (f i) (k.val + span r / 2)) byte g

/-- The portable histogram has three limbs. AVX2 and AArch64 append a
    copy of limb two so the bucket has four limbs. This models only the
    logical word updates, independently of alignment and instructions. -/
abbrev Limbs := Fin 3 → U

def bucket (aligned : Bool) (a : Limbs) : List U :=
  if aligned then [a 0, a 1, a 2, a 2] else [a 0, a 1, a 2]

def accumulate (dst : List U) (a : Limbs) := List.zipWith (· ^^^ ·) dst (bucket true a)

theorem bucket_step (aligned : Bool) (x y : Limbs) :
    accumulate (bucket aligned x) y = bucket aligned (fun i => x i ^^^ y i) := by
  cases aligned <;> rfl

/-- Bucket.value consumes exactly the first three words after every
    update, including repeated keys, regardless of the trailing mirror. -/
theorem bucket_read (aligned : Bool) (x : Limbs) (updates : List Limbs) :
    (updates.foldl accumulate (bucket aligned x)).take 3 =
    bucket false (updates.foldl (fun a b i => a i ^^^ b i) x) := by
  induction updates generalizing x with
  | nil => cases aligned <;> rfl
  | cons a rest ih =>
    rw [List.foldl_cons, List.foldl_cons, bucket_step]
    exact ih _

end FatPointer.HashRounds.Projected
