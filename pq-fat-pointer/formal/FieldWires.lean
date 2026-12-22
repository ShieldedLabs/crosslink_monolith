module

public import HashLayers

@[expose] public section

/-! Derive a matrix of field coefficients from the Boolean BLAKE3
    schedule. Each coordinate of the matrix is evaluated by a basis input.
    The actual prover uses a reverse pass instead of building this matrix. -/
namespace FatPointer.HashRounds.FieldWires
open Blake3

abbrev Bits := BitIndex → Bool

def add (a b : Bits) : Bits := fun i => a i ^^ b i

def readBit (a : Bits) (i : ℕ) := if h : i < 11904 then a ⟨i, h⟩ else false

def word (a : Bits) (w : ℕ) : Word :=
  (BitVec.ofBoolListLE (List.ofFn fun j : Fin 32 => readBit a (32 * w + j.val))).cast
    (by simp)

theorem word_bit (a : Bits) (w j : ℕ) (h : j < 32) :
    (word a w).getLsbD j = readBit a (32 * w + j) := by
  rw [word, BitVec.getLsbD_cast, BitVec.getLsbD_ofBoolListLE, List.getD_eq_getElem?_getD,
    List.getElem?_ofFn, dite_eq_left h]
  rfl

theorem word_xor (a b : Bits) (w : ℕ) :
    word (add a b) w = word a w ^^^ word b w := by
  apply BitVec.eq_of_getLsbD_eq
  intro j h
  simp only [BitVec.getLsbD_xor, word_bit _ _ _ h]
  unfold readBit
  split <;> rfl

def region (a : Bits) (start len : ℕ) : Vector Word len :=
  Vector.ofFn fun j => word a (start + j.val)

theorem region_xor (a b : Bits) (i n : ℕ) :
    region (add a b) i n = xorVec (region a i n) (region b i n) := by
  apply Vector.ext
  intro j h
  simp [region, xorVec, word_at, word_xor]

def block (a : Bits) : Block := ⟨region a 0 8, region a 8 16, region a 24 4⟩

def output (a : Bits) : Digest := region a 28 8

def carryTape (a : Bits) := List.ofFn fun j : Fin 336 => word a (36 + j.val)

theorem zip_words {n : ℕ} (a b : Fin n → Word) :
    List.ofFn (fun i => a i ^^^ b i) = List.zipWith (· ^^^ ·) (List.ofFn a) (List.ofFn b) := by
  apply List.ext_getElem
  · simp
  · intro i h h'
    simp

theorem carries_xor (a b : Bits) :
    carryTape (add a b) = List.zipWith (· ^^^ ·) (carryTape a) (carryTape b) := by
  unfold carryTape
  rw [← zip_words]
  exact congrArg List.ofFn (funext fun _ => word_xor ..)

def iv : Vector Word 4 := #v[0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a]

def ivFor (v : Bool) : Vector Word 4 :=
  if v then iv else Vector.replicate 4 0

theorem iv_xor (u v : Bool) : ivFor (u ^^ v) = xorVec (ivFor u) (ivFor v) := by
  apply Vector.ext
  intro j h
  cases u <;> cases v <;> simp [ivFor, xorVec, word_at]

def state (a : Bits) (v : Bool) : State :=
  (block a).key ++ ivFor v ++ (block a).control

theorem state_xor (a b : Bits) (u v : Bool) :
    state (add a b) (u ^^ v) = xorVec (state a u) (state b v) := by
  simp only [state, block, region_xor, iv_xor, xor_append]

def raw (a : Bits) (v : Bool) :=
  (schedule (rounds 7 (block a).message) (state a v)).wires (carryTape a) (output a)

theorem raw_active (a : Bits) : raw a true = wires (block a) (carryTape a) (output a) := rfl

theorem raw_length (a : Bits) (v : Bool) : (raw a v).length = 344 := by
  have len : (carryTape a).length = 336 := by unfold carryTape; rw [List.length_ofFn]
  have h : 3 * (rounds 7 (block a).message).length = 336 := by rw [rounds_length]
  exact (Program.wires_length (schedule _ (state a v)) _ (output a)
    (len.trans h.symm)).trans (congrArg (· + 8) h)

theorem raw_xor (a b : Bits) (u v : Bool) :
    raw (add a b) (u ^^ v) = List.zipWith xorWire (raw a u) (raw b v) := by
  have h := ((rounds_plans 7 (block a).message (block b).message).schedule_rel
    (state a u) (state b v)).wires (carryTape a) (carryTape b) (output a) (output b)
  have msg : (block (add a b)).message = xorVec (block a).message (block b).message :=
    region_xor a b 8 16
  have out : output (add a b) = xorVec (output a) (output b) := region_xor a b 28 8
  unfold raw
  rw [state_xor, carries_xor, msg, out]
  exact h.symm

theorem wire_xor (a b : Bits) (u v : Bool) (i : Fin 344) :
    wireAt (raw (add a b) (u ^^ v)) i =
      xorWire (wireAt (raw a u) i) (wireAt (raw b v) i) := by
  have hi (x : Bits) (z : Bool) : i.val < (raw x z).length := by rw [raw_length]; exact i.isLt
  rw [raw_xor]
  simp only [wireAt, List.getElem?_zipWith, List.getElem?_eq_getElem (hi a u),
    List.getElem?_eq_getElem (hi b v)]
  rfl

def empty : Bits := fun _ => false
def unit (j : BitIndex) : Bits := fun k => decide (j = k)
def restrict (s : Finset BitIndex) (a : Bits) : Bits :=
  fun k => if k ∈ s then a k else false

def Linear (f : Bits → Bool → Bool) : Prop :=
  ∀ a b u v, f (add a b) (u ^^ v) = (f a u ^^ f b v)

theorem Linear.zero {f : Bits → Bool → Bool} (h : Linear f) : f empty false = false := by
  have eq := h empty empty false false
  rw [show add empty empty = empty from rfl] at eq
  simpa using eq

theorem add_restrict (s : Finset BitIndex) (a : Bits) (i : BitIndex) (hi : i ∉ s) :
    restrict (insert i s) a = add (restrict s a) (if a i then unit i else empty) := by
  funext j
  by_cases e : i = j
  · subst j
    cases h : a i <;> simp [restrict, add, unit, empty, h, hi]
  · cases h : a i <;> simp [restrict, add, unit, empty, e, Ne.symm e]

variable {K : Type} [Field K]

def basis (f : Bits → Bool → Bool) : Form K :=
  ⟨fun j => embed (f (unit j) false), embed (f empty true)⟩

def inject (a : Bits) : BitIndex → K := fun i => embed (a i)

theorem embed_add (two : (1 : K) + 1 = 0) (x y : Bool) :
    embed (x ^^ y) = (embed x : K) + embed y := by
  cases x <;> cases y <;> simp [embed, two]

theorem expand (two : (1 : K) + 1 = 0) (f : Bits → Bool → Bool) (lin : Linear f)
    (a : Bits) (s : Finset BitIndex) :
    embed (f (restrict s a) false) = ∑ i ∈ s, (basis f).coeff i * (inject a i : K) := by
  induction s using Finset.induction_on with
  | empty =>
    have e : restrict ∅ a = empty := by funext i; simp [restrict, empty]
    rw [e, lin.zero, Finset.sum_empty]
    rfl
  | @insert i s hi ih =>
    rw [add_restrict s a i hi, Finset.sum_insert hi]
    rw [show false = (false ^^ false) from rfl, lin, embed_add two, ih, add_comm]
    cases e : a i <;> simp [e, inject, basis, lin.zero, embed]

theorem basis_value (two : (1 : K) + 1 = 0) (f : Bits → Bool → Bool) (lin : Linear f)
    (a : Bits) (v : Bool) :
    (basis f).value (inject a) (embed v) = (embed (f a v) : K) := by
  have e : restrict Finset.univ a = a := by funext i; simp [restrict]
  have h : add a empty = a := by funext i; simp [add, empty]
  have w := lin a empty false v
  rw [h, Bool.false_xor] at w
  rw [Form.value, ← expand two f lin, e, w, embed_add two]
  cases v <;> simp [basis, lin.zero, embed]

def select (g : Gate) (p : Wire → Word) (a : Bits) (v : Bool) :=
  (p (wireAt (raw a v) g.1)).getLsbD g.2

theorem select_linear (g : Gate) (p : Wire → Word)
    (h : ∀ u v, p (xorWire u v) = p u ^^^ p v) : Linear (select g p) := by
  intro a b u v
  simp only [select, wire_xor, h, BitVec.getLsbD_xor]

def matrix (K : Type) [Field K] (g : Gate) : Triple (Form K) :=
  ⟨basis (select g Wire.x), basis (select g Wire.y), basis (select g Wire.z)⟩

/-- All 33,024 coordinates are evaluations of a single matrix, even for
    incorrect inputs, outputs, carries or a disabled IV. -/
theorem matrix_value (two : (1 : K) + 1 = 0) (a : Bits) (v : Bool) :
    evaluate (matrix K) (inject a) (embed v) = load (raw a v) := by
  funext g
  have hx := basis_value two (select g Wire.x) (select_linear g _ (by intros; rfl)) a v
  have hy := basis_value two (select g Wire.y) (select_linear g _ (by intros; rfl)) a v
  have hz := basis_value two (select g Wire.z) (select_linear g _ (by intros; rfl)) a v
  have eq := congr (congrArg₂ Triple.mk hx hy) hz
  exact eq

theorem matrix_zero :
    evaluate (matrix K) (inject empty) 0 = (fun _ => ⟨0, 0, 0⟩) := by
  funext g
  simp [evaluate, Form.value, inject, empty, embed]

/-- The only per-row condition is word-level compression on active
    calls and zero witness bits on padding. -/
def correct (a : Bits) (active : Prop) :=
  (active → valid (block a) (carryTape a) (output a)) ∧ (¬ active → a = empty)

theorem row_ok (two : (1 : K) + 1 = 0) (a : Bits) (active : Prop) [Decidable active]
    (ok : correct a active) :
    initial (evaluate (matrix K) (inject a) (if active then 1 else 0)) := by
  by_cases h : active
  · rw [ite_eq_left h]
    right
    refine ⟨block a, carryTape a, output a, ok.1 h, ?_⟩
    rw [← raw_active]
    exact matrix_value two a true
  · rw [ite_eq_right h, ok.2 h]
    exact Or.inl matrix_zero

variable {d : ℕ}

def table (a : Fin (2^d) → Bits) (calls : ℕ) : Table K d :=
  fun i => evaluate (matrix K) (inject (a i)) (if i.val < calls then 1 else 0)

def powers (ρ : K) (g : Gate) := ρ^(finProdFinEquiv g).val

/-- No wire-map hypothesis is required. Decode the witness bits in slot
    order and use the matrix derived from the compression schedule. -/
theorem complete (two : (1 : K) + 1 = 0) (calls : ℕ) (cap : calls ≤ 2^d)
    (a : Fin (2^d) → Bits) (ok : ∀ i, correct (a i) (i.val < calls))
    (ρ : K) (s t : Fin d → K) (g : Fin 14 → K) (mem : Fin 4 → K) (gen b : K) (r : Fin 8 → K) :
    let x := foldBits (d := d) (fun i => inject (a i)) t
    let v := activeWeight (List.ofFn t) calls
    let u := Layer.last (Layer.gates (powers ρ) (evaluate (matrix K) x v)) g 0
    let p := Layer.gateForm (matrix K) (powers ρ) g b
    let lo := Layer.limb mem gen 0
    let hi := Layer.limb mem gen 1
    let coeffs := Layer.wiring p b lo hi
    ∃ c, reaches (powers ρ) (table a calls) 0 s t 0 c ∧
      Layer.read (Layer.gates (powers ρ) (evaluate (matrix K) x v)) g c = Layer.term u ∧
      Layer.read (Layer.words coeffs x) r
        (Layer.claim v p.iv b u (Layer.dot lo x) (Layer.dot hi x)) =
        Layer.checkSlices coeffs r (Layer.slices x r) := by
  exact Layer.complete two calls cap (table a calls) (fun i => inject (a i))
    (matrix K) (powers ρ) (fun i => row_ok two _ _ (ok i)) (fun _ => rfl) s t g mem gen b r

end FatPointer.HashRounds.FieldWires
