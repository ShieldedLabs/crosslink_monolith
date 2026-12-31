module
public import Wiring

/-!
REC-11. Signer extension operands in the full two-child prover. A template
and a row assignment belong to a single child. Only the differences in
the quadratic coefficients may use translated operands. Terminal values
must still use the original columns.
-/

@[expose] public section
namespace Compact.Translation

abbrev Row := Fin 1024
variable {F : Type} [Field F] {n m : ℕ}

def digit (b : Bool) : F := if b then 1 else 0

/-- The low coefficient of the binary field basis, read from limb zero. -/
structure Basis (F : Type) [Field F] where
  low : F → Bool
  twice : ∀ x : F, x + x = 0
  unit : ∀ b, low (digit b) = b
  plus : ∀ x y, low (x + y) = Bool.xor (low x) (low y)

theorem xor_digit (b : Basis F) (x y : Bool) :
    digit (Bool.xor x y) = (digit x : F) + digit y := by
  cases x <;> cases y <;> simp [digit, b.twice]

/-- A symbolic tape ID, never the assignment's temporary numeric ID. -/
inductive Node
  | lit (b : Bool)
  | port (i : ℕ)
  | aux
  | add (x y : ℕ)
  | other

structure Template where
  node : ℕ → Node
  single : ℕ → ℕ → ℕ → Prop

inductive Key
  | direct (id : ℕ)
  | sum (x y : ℕ)

def key (t : Template) (x : ℕ) : Key :=
  match t.node x with
  | .add i j => .sum i j
  | _ => .direct x

def head (p : ℕ) : Option (ℕ × ℕ) :=
  if 60 ≤ p ∧ p < 68 then some (200, p - 60)
  else if 70 ≤ p ∧ p < 78 then some (318, p - 70)
  else if 80 ≤ p ∧ p < 88 then some (436, p - 80)
  else none

def counter (r : Row) (off j : ℕ) : Bool :=
  decide ((((r.val * 561 + off) % 128) / 2 ^ j) % 2 = 1)

/-- Exact hypotheses on the uncompressed assignment. No restriction
is placed on a path, high head, terminal or factor port. Only individual
equations can supply a checked product. -/
structure Assignment (t : Template) (F : Type) [Field F] where
  v : ℕ → Row → F
  literal : ∀ x d, t.node x = .lit d → ∀ r, v x r = digit d
  link : ∀ x p, t.node x = .port p → 16 ≤ p → p < 60 → ∃ k, ∀ r, v x r = k
  count : ∀ x p off j, t.node x = .port p → head p = some (off, j) →
    ∀ r, v x r = digit (counter r off j)
  add : ∀ x y z, t.node z = .add x y → ∀ r, v z r = v x r + v y r
  product : ∀ x y z, t.single x y z → ∀ r, v x r * v y r = v z r

variable {t : Template}

def keyValue (a : Assignment t F) (r : Row) : Key → F
  | .direct x => a.v x r
  | .sum x y => a.v x r + a.v y r

theorem key_value (a : Assignment t F) (r : Row) (x : ℕ) :
    keyValue a r (key t x) = a.v x r := by
  unfold key
  cases h : t.node x <;> try rfl
  exact (a.add _ _ _ h r).symm

theorem identity (a : Assignment t F) (r : Row) {x y : ℕ} (h : key t x = key t y) :
    a.v x r = a.v y r := by
  rw [← key_value a r x, h, key_value]

/-- Derivation rules for exact bits. A term of a grouped dot cannot
supply a single-gate premise. In particular, translated bits are never
treated as exact factors of a Boolean product. -/
inductive Exact (t : Template) : ℕ → Prop
  | literal {x d} : t.node x = .lit d → Exact t x
  | counterBit {x p off j} : t.node x = .port p → head p = some (off, j) → Exact t x
  | diagonal {x} : t.node x = .aux → t.single x x x → Exact t x
  | add {x y z} : t.node z = .add x y → Exact t x → Exact t y → Exact t z
  | product {x y z} : t.node z = .aux → t.single x y z → Exact t x → Exact t y → Exact t z

inductive Small (t : Template) : ℕ → Prop
  | bit {x} : Exact t x → Small t x
  | common {x p} : t.node x = .port p → 16 ≤ p → p < 60 → Small t x
  | add {x y z} : t.node z = .add x y → Small t x → Small t y → Small t z

theorem exact_value (b : Basis F) (a : Assignment t F) {x : ℕ} (h : Exact t x) (r : Row) :
    ∃ d, a.v x r = digit d := by
  induction h with
  | literal h => exact ⟨_, a.literal _ _ h r⟩
  | counterBit h p => exact ⟨_, a.count _ _ _ _ h p r⟩
  | @diagonal x _ gate =>
    by_cases z : a.v x r = 0
    · exact ⟨false, z⟩
    · refine ⟨true, ?_⟩
      change a.v x r = 1
      exact mul_left_cancel₀ z ((a.product _ _ _ gate r).trans (mul_one _).symm)
  | add h _ _ ix iy =>
    obtain ⟨u, hu⟩ := ix
    obtain ⟨v, hv⟩ := iy
    exact ⟨Bool.xor u v, by rw [a.add _ _ _ h, hu, hv, xor_digit b]⟩
  | product _ h _ _ ix iy =>
    obtain ⟨u, hu⟩ := ix
    obtain ⟨v, hv⟩ := iy
    refine ⟨u && v, ?_⟩
    rw [← a.product _ _ _ h, hu, hv]
    cases u <;> cases v <;> simp [digit]

theorem small_value (b : Basis F) (a : Assignment t F) {x : ℕ} (h : Small t x) :
    ∃ k, ∀ r, ∃ d, a.v x r = k + digit d := by
  induction h with
  | bit h =>
    refine ⟨0, fun r => ?_⟩
    simpa only [zero_add] using exact_value b a h r
  | common h lo hi =>
    obtain ⟨k, same⟩ := a.link _ _ h lo hi
    exact ⟨k, fun r => ⟨false, by simp [digit, same]⟩⟩
  | add h _ _ ix iy =>
    obtain ⟨k, hk⟩ := ix
    obtain ⟨l, hl⟩ := iy
    refine ⟨k + l, fun r => ?_⟩
    obtain ⟨u, hu⟩ := hk r
    obtain ⟨v, hv⟩ := hl r
    refine ⟨Bool.xor u v, ?_⟩
    rw [a.add _ _ _ h, hu, hv, xor_digit b]
    ac_rfl

/-- n ordered operands, m retained slots. The layout certificate checks
only the symbolic representative key and the syntactic classification.
Unused or duplicated slots can accommodate odd-pair padding. -/
structure Layout (t : Template) (n m : ℕ) where
  input : Fin n → ℕ
  slot : Fin n → Fin m
  pick : Fin m → Fin n
  short : Fin m → Bool
  same : ∀ i, key t (input (pick (slot i))) = key t (input i)
  tagged : ∀ j, short j = true → Small t (input (pick j))

def encode (b : Basis F) (short : Bool) (x : F) : F :=
  if short then digit (b.low x) else x

def stored (b : Basis F) (a : Assignment t F) (l : Layout t n m) (j : Fin m) (r : Row) :=
  encode b (l.short j) (a.v (l.input (l.pick j)) r)

/-- Sharing plus low-bit encoding removes one row-independent offset.
A physical slot may stand for arbitrarily many logical occurrences. -/
theorem offset (b : Basis F) (a : Assignment t F) (l : Layout t n m) (i : Fin n) :
    ∃ c, ∀ r, a.v (l.input i) r = stored b a l (l.slot i) r + c := by
  have agree (r : Row) := identity a r (l.same i)
  by_cases hs : l.short (l.slot i) = true
  · obtain ⟨k, hk⟩ := small_value b a (l.tagged _ hs)
    refine ⟨k + digit (b.low k), fun r => ?_⟩
    obtain ⟨d, hd⟩ := hk r
    rw [← agree r]
    simp only [stored, encode, hs, ite_true, hd, b.plus, b.unit, xor_digit b]
    calc
      _ = k + digit d + (digit (b.low k) + digit (b.low k)) := by rw [b.twice, add_zero]
      _ = _ := by ac_rfl
  · exact ⟨0, fun r => by simp [stored, encode, hs, agree]⟩

def fold (z x y : F) := x + z * (x + y)

theorem cancel (b : Basis F) (x y c : F) : x + c + (y + c) = x + y := by
  rw [add_add_add_comm, b.twice, add_zero]

theorem fold_offset (b : Basis F) (z x y c : F) :
    fold z (x + c) (y + c) = fold z x y + c := by
  unfold fold
  rw [cancel b]
  ac_rfl

/-- Leaves are actual signer rows. There is no zero-padding constructor. -/
inductive Tree (F : Type)
  | row (r : Row)
  | branch (challenge : F) (lo hi : Tree F)

def read (v : Row → F) : Tree F → F
  | .row r => v r
  | .branch z x y => fold z (read v x) (read v y)

theorem propagate (b : Basis F) {u v : Row → F} {c : F}
    (h : ∀ r, u r = v r + c) (p : Tree F) : read u p = read v p + c := by
  induction p with
  | row r => exact h r
  | branch z x y hx hy => rw [read, read, hx, hy, fold_offset b]

def dense (a : Assignment t F) (l : Layout t n m) (p q : Tree F) (i : Fin n) :=
  read (a.v (l.input i)) p + read (a.v (l.input i)) q

def reduced (b : Basis F) (a : Assignment t F) (l : Layout t n m)
    (p q : Tree F) (i : Fin n) :=
  read (stored b a l (l.slot i)) p + read (stored b a l (l.slot i)) q

theorem difference (b : Basis F) (a : Assignment t F) (l : Layout t n m)
    (p q : Tree F) (i : Fin n) :
    reduced b a l p q i = dense a l p q i := by
  obtain ⟨_, h⟩ := offset b a l i
  unfold dense reduced
  rw [propagate b h p, propagate b h q, cancel b]

/-- A wrapping negative selects a whole limb, not only its low bit. -/
def limb (bit : Bool) (x : UInt64) : UInt64 :=
  x &&& (-(if bit then 1 else 0 : UInt64))

theorem limb_mask (bit : Bool) (x : UInt64) : limb bit x = if bit then x else 0 := by
  cases bit <;> simp [limb]

def mask (bit : Bool) (x : F) := if bit then x else 0

theorem mask_eq (bit : Bool) (x : F) : mask bit x = digit bit * x := by
  cases bit <;> simp [mask, digit]

/-- Promotion from two stored bytes only after sampling the first challenge. -/
def promote (z : F) (x y : Bool) := digit x + mask (Bool.xor x y) z

theorem promote_eq (b : Basis F) (z : F) (x y : Bool) :
    promote z x y = fold z (digit x) (digit y) := by
  rw [promote, mask_eq, xor_digit b, fold, mul_comm _ z]

theorem promoted_slot (b : Basis F) (a : Assignment t F) (l : Layout t n m)
    (j : Fin m) (hs : l.short j = true) (x y : Row) (z : F) :
    let value := a.v (l.input (l.pick j))
    promote z (b.low (value x)) (b.low (value y)) =
      read (stored b a l j) (.branch z (.row x) (.row y)) := by
  simp only [read, stored, encode, hs, ite_true, promote_eq b]

/-- One implementation boundary suffices for the low-bit basis, the
mask and the byte-to-field promotion. Multiplication is abstract. -/
structure Words where
  c0 : UInt64
  c1 : UInt64
  c2 : UInt64

def Words.xor (x y : Words) : Words :=
  ⟨x.c0 ^^^ y.c0, x.c1 ^^^ y.c1, x.c2 ^^^ y.c2⟩

structure Representation (F : Type) [Field F] where
  words : F → Words
  faithful : Function.Injective words
  zero : words 0 = ⟨0, 0, 0⟩
  one : words 1 = ⟨1, 0, 0⟩
  add : ∀ x y, words (x + y) = (words x).xor (words y)

def basis (e : Representation F) : Basis F where
  low x := (e.words x).c0.toNat.testBit 0
  twice x := by
    apply e.faithful
    rw [e.add, e.zero]
    simp [Words.xor]
  unit d := by
    cases d
    · rw [show digit false = (0 : F) from rfl, e.zero]
      rfl
    · rw [show digit true = (1 : F) from rfl, e.one]
      rfl
  plus x y := by
    simp only [e.add, Words.xor, UInt64.toNat_xor, Nat.testBit_xor]

def byte (b : Bool) : UInt8 := if b then 1 else 0

theorem byte_ops (u v : Bool) :
    byte u ^^^ byte v = byte (Bool.xor u v) ∧
    byte u &&& byte v = byte (u && v) ∧
    -(byte u).toUInt64 = -(if u then 1 else 0 : UInt64) := by
  cases u <;> cases v <;> exact ⟨rfl, rfl, rfl⟩

theorem low_byte (e : Representation F) (x : F) :
    ((e.words x).c0 &&& 1).toUInt8 = byte ((basis e).low x) := by
  apply UInt8.toNat_inj.mp
  simp only [basis, byte, UInt64.toNat_toUInt8, UInt64.toNat_and, Nat.testBit_zero,
    show (1 : UInt64).toNat = 2 ^ 1 - 1 from rfl, Nat.and_two_pow_sub_one_eq_mod]
  split <;> simp_all

def masked (d : Bool) (x : Words) : Words := ⟨limb d x.c0, limb d x.c1, limb d x.c2⟩

theorem mask_words (e : Representation F) (d : Bool) (z : F) :
    e.words (mask d z) = masked d (e.words z) := by
  cases d <;> simp [mask, masked, limb_mask, e.zero]

def liftBytes (x y : UInt8) (z : Words) : Words :=
  let m := -(x ^^^ y).toUInt64
  ⟨x.toUInt64 ^^^ (z.c0 &&& m), z.c1 &&& m, z.c2 &&& m⟩

theorem promotion_words (e : Representation F) (x y : Bool) (z : F) :
    e.words (promote z x y) = liftBytes (byte x) (byte y) (e.words z) := by
  rw [promote, e.add, mask_words]
  cases x <;> cases y <;> simp only [digit, Bool.false_eq_true, ↓reduceIte, e.zero, e.one,
    Words.xor, liftBytes, show (byte false).toUInt64 = 0 from rfl, UInt64.zero_xor] <;> rfl

inductive Delta (F : Type)
  | wide (x : F)
  | bit (x : Bool)

def value : Delta F → F
  | .wide x => x
  | .bit x => digit x

def first (b : Basis F) (a : Assignment t F) (l : Layout t n m)
    (x y : Row) (i : Fin n) : Delta F :=
  let j := l.slot i
  let v := a.v (l.input (l.pick j))
  if l.short j then .bit (Bool.xor (b.low (v x)) (b.low (v y)))
  else .wide (v x + v y)

theorem first_eq (b : Basis F) (a : Assignment t F) (l : Layout t n m)
    (x y : Row) (i : Fin n) :
    value (first b a l x y i) = dense a l (.row x) (.row y) i := by
  rw [← difference b]
  cases h : l.short (l.slot i) <;>
    simp [first, value, reduced, read, stored, encode, h, xor_digit b]

/-- Products are modeled after reduction. The repeated selector of a
dot is applied once outside the inner loop. A single gate uses its own. -/
def product (dot : Bool) (w : F) (x y : Delta F) : F :=
  let scale := if dot then 1 else w
  match x, y with
  | .wide u, .wide v => u * v * scale
  | .wide u, .bit v => mask v u * scale
  | .bit u, .wide v => mask u v * scale
  | .bit u, .bit v => mask (u && v) scale

theorem product_eq (dot : Bool) (w : F) (x y : Delta F) :
    product dot w x y = value x * value y * (if dot then 1 else w) := by
  cases x with
  | wide u =>
    cases y with
    | wide => rfl
    | bit v => simp only [product, value, mask_eq, mul_comm (digit v) u]
  | bit u =>
    cases y with
    | wide => simp only [product, value, mask_eq]
    | bit v => cases u <;> cases v <;> simp [product, value, digit, mask]

abbrev Gate (n : ℕ) := Fin n × Fin n

inductive Chunk (F : Type) (n : ℕ)
  | single (w : F) (g : Gate n)
  | dot (w : F) (gs : List (Gate n))

/-- This is a list of occurrences, with no quotient by slot or by gate. -/
def flatten : List (Chunk F n) → List (F × Gate n)
  | [] => []
  | .single w g :: xs => (w, g) :: flatten xs
  | .dot w gs :: xs => gs.map (fun g => (w, g)) ++ flatten xs

def scalar (d : Fin n → F) (xs : List (F × Gate n)) : F :=
  (xs.map fun z => d z.2.1 * d z.2.2 * z.1).sum

def grouped (d : Fin n → Delta F) : List (Chunk F n) → F
  | [] => 0
  | .single w g :: xs => product false w (d g.1) (d g.2) + grouped d xs
  | .dot w gs :: xs =>
    (gs.map fun g => product true 1 (d g.1) (d g.2)).sum * w + grouped d xs

private theorem dot_eq (d : Fin n → Delta F) (w : F) (gs : List (Gate n)) :
    (gs.map fun g => product true 1 (d g.1) (d g.2)).sum * w =
      scalar (value ∘ d) (gs.map fun g => (w, g)) := by
  unfold scalar
  induction gs with
  | nil => simp
  | cons g gs ih =>
    rw [List.map_cons, List.sum_cons, add_mul, ih]
    simp only [List.map_cons, List.sum_cons, product_eq, ite_true, mul_one, Function.comp_apply]

theorem all_terms (d : Fin n → Delta F) (xs : List (Chunk F n)) :
    grouped d xs = scalar (value ∘ d) (flatten xs) := by
  induction xs with
  | nil => rfl
  | cons g xs ih =>
    cases g with
    | single w g => simp [grouped, ih, scalar, flatten, product_eq]
    | dot w gs =>
      rw [grouped, dot_eq, ih, flatten]
      simp only [scalar, List.map_append, List.sum_append]

/-- The actual first pair can use bit masks. All later pairs use promoted
field values, including when the current challenge is zero or one. -/
def route (b : Basis F) (a : Assignment t F) (l : Layout t n m)
    (p q : Tree F) (i : Fin n) : Delta F :=
  match p, q with
  | .row x, .row y => first b a l x y i
  | _, _ => .wide (reduced b a l p q i)

theorem route_eq (b : Basis F) (a : Assignment t F) (l : Layout t n m)
    (p q : Tree F) : value ∘ route b a l p q = dense a l p q := by
  funext i
  cases p <;> cases q
  · exact first_eq b a l _ _ i
  all_goals exact difference b a l _ _ i

/-- The separate list accounts for base and binary lifts at their original
weights, after every logical extension gate. -/
theorem quadratic (b : Basis F) (a : Assignment t F) (l : Layout t n m)
    (p q : Tree F) (xs : List (Chunk F n)) (lifts : List F) :
    grouped (route b a l p q) xs + lifts.sum =
      scalar (dense a l p q) (flatten xs) + lifts.sum := by
  rw [all_terms, route_eq]

/-- The environment flag combines the witness, target, SIMD and memory
tier checks. Widths count individual coordinates after pair padding. -/
structure Geometry where
  enabled : Bool
  rows : ℕ
  ports : ℕ
  common : ℕ × ℕ
  counters : List (ℕ × ℕ)
  gates : ℕ
  wide : ℕ
  small : ℕ

def admitted (g : Geometry) : Bool :=
  g.enabled && decide (g.rows = 1024) && decide (g.ports = 91 + 4 * 561) &&
  decide (g.common = (16, 60)) && decide (g.counters = [(60,68), (70,78), (80,88)]) &&
  decide (g.gates ≤ 32767) && decide (g.wide % 2 = 0) && decide (g.small % 2 = 0) &&
  decide (g.wide + g.small ≤ 2 * g.gates) && decide (g.wide < 2 * g.gates)

theorem role_guard (g : Geometry) (h : admitted g = true) :
    g.enabled = true ∧ g.rows = 1024 ∧ g.ports = 2335 ∧ g.common = (16, 60) ∧
    g.counters = [(60,68), (70,78), (80,88)] := by
  simp only [admitted, Bool.and_eq_true, decide_eq_true_eq] at h
  rcases h with ⟨⟨⟨⟨⟨⟨⟨⟨⟨on, r⟩, p⟩, c⟩, d⟩, _⟩, _⟩, _⟩, _⟩, _⟩
  exact ⟨on, r, p, c, d⟩

/-- Both the original picks and the concatenated slot indices survive
the u16 conversions. The second list is indexed after subtracting wide. -/
theorem addresses (g : Geometry) (h : admitted g = true)
    (i : Fin (2 * g.gates)) (j : Fin (g.wide + g.small)) :
    (UInt16.ofNat i.val).toNat = i.val ∧ (UInt16.ofNat j.val).toNat = j.val ∧
    (j.val < g.wide ∨ (j.val - g.wide < g.small ∧ g.wide + (j.val - g.wide) = j.val)) := by
  simp only [admitted, Bool.and_eq_true, decide_eq_true_eq] at h
  rw [UInt16.toNat_ofNat', UInt16.toNat_ofNat']
  exact ⟨Nat.mod_eq_of_lt (by omega), Nat.mod_eq_of_lt (by omega), by omega⟩

theorem slot_address (g : Geometry) (h : admitted g = true)
    (l : Layout t (2 * g.gates) (g.wide + g.small))
    (partition : ∀ j, l.short j = true ↔ g.wide ≤ j.val) (i : Fin (2 * g.gates)) :
    let k := UInt16.ofNat (l.slot i).val
    (UInt16.ofNat (l.pick (l.slot i)).val).toNat = (l.pick (l.slot i)).val ∧
    if l.short (l.slot i) then
      k.toNat - g.wide < g.small ∧ g.wide + (k.toNat - g.wide) = (l.slot i).val
    else k.toNat = (l.slot i).val ∧ k.toNat < g.wide := by
  obtain ⟨hp, hj, range⟩ := addresses g h (l.pick (l.slot i)) (l.slot i)
  dsimp only
  rw [hp, hj]
  have part := partition (l.slot i)
  split <;> simp_all
  omega

/-- The dispatch is generic so that the ordinary result is available
even when there is no layout or no full child assignment. -/
def choose {α : Type} (g : Geometry) (candidate : Option α) (ordinary : α) : α :=
  if admitted g then candidate.getD ordinary else ordinary

theorem fallback {α : Type} (g : Geometry) (candidate : Option α) (ordinary : α)
    (h : admitted g = false ∨ candidate = none) : choose g candidate ordinary = ordinary := by
  rcases h with h | h
  · simp [choose, h]
  · simp [choose, h]

theorem partial_rows {α : Type} (g : Geometry) (candidate : Option α) (ordinary : α)
    (h : g.rows ≠ 1024) : choose g candidate ordinary = ordinary := by
  exact fallback _ _ _ (.inl (by simp [admitted, h]))

structure Request (F : Type) (n : ℕ) where
  left : Tree F
  right : Tree F
  chunks : List (Chunk F n)
  lifts : List F

def ordinary (a : Assignment t F) (l : Layout t n m) (r : Request F n) : F :=
  scalar (dense a l r.left r.right) (flatten r.chunks) + r.lifts.sum

def candidate (b : Basis F) (a : Assignment t F) (l : Layout t n m) (r : Request F n) : F :=
  grouped (route b a l r.left r.right) r.chunks + r.lifts.sum

/-- Each next request can depend on all previous transcript messages.
The common transition performs the residual and challenge updates.
No challenges have to be fixed ahead of time. -/
def replay {S : Type} (step : S → F → S) (eval : Request F n → F) (initial : S)
    (queries : List (S → Request F n)) : S :=
  queries.foldl (fun s query => step s (eval (query s))) initial

theorem adaptive {S : Type} (step : S → F → S) (initial : S)
    (queries : List (S → Request F n)) (b : Basis F) (a : Assignment t F)
    (l : Layout t n m) :
    replay step (candidate b a l) initial queries = replay step (ordinary a l) initial queries := by
  have same : candidate b a l = ordinary a l := by
    funext r
    exact quadratic b a l _ _ _ _
  rw [same]

end Compact.Translation
