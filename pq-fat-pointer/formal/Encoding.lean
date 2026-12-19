module
public import Mathlib.Data.Fintype.Basic
@[expose] public section

namespace FatPointer.Encoding
/-!
Wire encoding of the two Keccak inputs in the merge. A cell contains two
64-bit limbs. An extension-field value contains three. This model begins
at the limb boundary. The final lemmas justify the guest’s packing hints under
the tower-field and cell semantics. No hash injectivity is assumed.
-/

abbrev Byte := Fin 256
abbrev Limb := Fin (2^64)
abbrev Cell := Limb × Limb
abbrev Word := Limb × Limb × Limb
abbrev Digest := Cell × Cell

/-- The non-SHA3 NEON implementation of a Keccak lane rotation.
SLI keeps the lowest n bits of the right shift in its destination. -/
theorem shift_insert_rotate (x : BitVec 64) (n : Fin 64) :
    (x <<< n.val) ||| ((x >>> (64 - n.val)) &&& (BitVec.allOnes 64 >>> (64 - n.val))) =
      x.rotateLeft n.val := by
  rw [BitVec.rotateLeft_def, Nat.mod_eq_of_lt n.isLt]
  apply congrArg (fun y => (x <<< n.val) ||| y)
  apply BitVec.eq_of_getLsbD_eq
  intro i _
  simp only [BitVec.getLsbD_and, BitVec.getLsbD_ushiftRight, BitVec.getLsbD_allOnes]
  by_cases h : (64 - n.val) + i < 64
  · simp [h]
  · simp [BitVec.getLsbD_of_ge x _ (Nat.le_of_not_gt h)]

/-- Least significant byte first, with leading high zeros retained. -/
def little : ℕ → ℕ → List Byte
  | 0, _ => []
  | k+1, x => ⟨x % 256, Nat.mod_lt _ (by decide)⟩ :: little k (x / 256)

theorem little_length (k x : ℕ) : (little k x).length = k := by
  induction k generalizing x with
  | zero => rfl
  | succ k ih => simp [little, ih]

theorem little_inj {k x y : ℕ} (hx : x < 256 ^ k) (hy : y < 256 ^ k)
    (he : little k x = little k y) : x = y := by
  induction k generalizing x y with
  | zero => simp only [Nat.pow_zero] at hx hy; omega
  | succ k ih =>
    rw [Nat.pow_succ] at hx hy
    obtain ⟨a,b⟩ := List.cons.inj he
    have low := congrArg Fin.val a
    change x % 256 = y % 256 at low
    have high := ih (x := x / 256) (y := y / 256) (by omega) (by omega) b
    omega

def le64 (x : Limb) := little 8 x.val

theorem le64_inj : Function.Injective le64 := by
  intro x y h
  exact Fin.ext (little_inj (k := 8) (x := x.val) (y := y.val) x.isLt y.isLt h)

theorem uniform_length {A B : Type} {f : A → List B} {k : ℕ}
    (width : ∀ a, (f a).length = k) (xs : List A) :
    (xs.flatMap f).length = xs.length * k := by
  induction xs with
  | nil => simp
  | cons a xs ih => simp only [List.flatMap_cons, List.length_append, width, ih,
                              List.length_cons, Nat.succ_mul, Nat.add_comm]

theorem uniform_inj {A B : Type} {f : A → List B} {k : ℕ}
    (positive : 0 < k) (width : ∀ a, (f a).length = k) (inj : Function.Injective f) :
    Function.Injective (List.flatMap f) := by
  intro xs ys
  induction xs generalizing ys with
  | nil =>
    cases ys with
    | nil => simp
    | cons b ys =>
      intro h
      have := congrArg List.length h
      simp only [List.flatMap_cons, List.length_append, width, List.flatMap_nil, List.length_nil] at this
      omega
  | cons a xs ih =>
    cases ys with
    | nil =>
      intro h
      have := congrArg List.length h
      simp only [List.flatMap_cons, List.length_append, width, List.flatMap_nil, List.length_nil] at this
      omega
    | cons b ys =>
      simp only [List.flatMap_cons]
      intro h
      obtain ⟨he, ht⟩ := List.append_inj h ((width a).trans (width b).symm)
      rw [inj he, ih ht]

def bytes (xs : List Limb) := xs.flatMap le64
theorem bytes_inj : Function.Injective bytes :=
  uniform_inj (k := 8) (by decide) (fun x => little_length 8 x.val) le64_inj

theorem bytes_length (xs : List Limb) : (bytes xs).length = xs.length * 8 :=
  uniform_length (f := le64) (fun x => little_length 8 x.val) xs

def cell (c : Cell) := [c.1, c.2]
def word (w : Word) := [w.1, w.2.1, w.2.2]
def pair (s t : Word) : List Cell := [(s.1, s.2.1), (s.2.2, t.1), (t.2.1, t.2.2)]
def last (s : Word) : List Cell := [(s.1, s.2.1), (s.2.2, 0)]

theorem pair_spec (s t : Word) :
    (pair s t).flatMap cell = word s ++ word t := rfl

def pack : List Word → List Cell
  | [] => []
  | [s] => last s
  | s :: t :: rest => pair s t ++ pack rest

theorem pack_spec (ws : List Word) :
    (pack ws).flatMap cell = ws.flatMap word ++ List.replicate (ws.length % 2) 0 := by
  induction ws using pack.induct with
  | case1 => rfl
  | case2 s => rfl
  | case3 s t rest ih =>
    have h : (rest.length + 1 + 1) % 2 = rest.length % 2 := by omega
    simp only [pack, List.flatMap_append, pair_spec, ih, List.flatMap_cons, List.length_cons, h,
               List.append_assoc]

/-- Native root words, the first lane of the preserved capacity and the
remaining eight lanes, and the committed-length power. -/
structure Header where
  root : Digest
  lane16 : Limb
  tail : Cell × Cell × Cell × Cell
  power : Limb

def headerCells (h : Header) : List Cell :=
  [h.root.1, h.root.2, (h.lane16, 0), h.tail.1, h.tail.2.1, h.tail.2.2.1,
   h.tail.2.2.2, (h.power, 0)]

theorem header_inj : Function.Injective headerCells := by
  rintro ⟨⟨a,b⟩, c, ⟨d,e,f,g⟩, h⟩ ⟨⟨i,j⟩, k, ⟨l,m,n,o⟩, p⟩
  simp [headerCells]
  intros
  simp_all

structure Boundary where
  header : Header
  target : Word
  weight : Word
  point : List Word

def guestCells (b : Boundary) :=
  headerCells b.header ++ pair b.target b.weight ++ pack b.point

def guest (b : Boundary) := bytes ((guestCells b).flatMap cell)

/-- Rust serializes the eight header cells and all full extension-field
words in order, then rounds the byte length up to a multiple of sixteen. -/
def raw (b : Boundary) :=
  (headerCells b.header).flatMap cell ++
    (b.target :: b.weight :: b.point).flatMap word

def native (b : Boundary) :=
  let bs := bytes (raw b)
  bs ++ List.replicate (((bs.length + 15) / 16) * 16 - bs.length) 0

theorem raw_length (b : Boundary) : (raw b).length = 22 + 3 * b.point.length := by
  unfold raw
  rw [List.length_append, uniform_length (f := word) (k := 3) (fun _ => rfl),
      uniform_length (f := cell) (k := 2) (fun _ => rfl)]
  simp only [List.length_cons, show (headerCells b.header).length = 8 by rfl]
  omega

theorem raw_inj : Function.Injective raw := by
  rintro ⟨a,b,c,d⟩ ⟨e,f,g,h⟩ eq
  have injCell : Function.Injective cell := by
    rintro ⟨x,y⟩ ⟨z,w⟩; simp [cell]
  have injWord : Function.Injective word := by
    rintro ⟨x,y,z⟩ ⟨u,v,w⟩; simp [word]
  unfold raw at eq
  obtain ⟨left,right⟩ := List.append_inj eq (by rfl)
  have eqH := header_inj (uniform_inj (k := 2) (by decide) (fun _ => rfl) injCell left)
  have eqW := uniform_inj (k := 3) (by decide) (fun _ => rfl) injWord right
  simp only [List.cons.injEq] at eqW
  simp_all

theorem guest_limbs (b : Boundary) :
    (guestCells b).flatMap cell = raw b ++ List.replicate (b.point.length % 2) 0 := by
  simp only [guestCells, List.flatMap_append, pack_spec, raw, pair_spec, List.flatMap_cons,
    List.append_assoc]

theorem buffer_size (b : Boundary) :
    (guestCells b).length = 11 + (3 * b.point.length + 1) / 2 := by
  have h := congrArg List.length (guest_limbs b)
  rw [uniform_length (f := cell) (k := 2) (fun _ => rfl), List.length_append, raw_length,
      List.length_replicate] at h
  omega

theorem guest_eq_native (b : Boundary) : guest b = native b := by
  have h : (((bytes (raw b)).length + 15) / 16) * 16 - (bytes (raw b)).length =
      8 * (b.point.length % 2) := by rw [bytes_length, raw_length]; omega
  unfold guest native
  rw [guest_limbs]
  dsimp only
  rw [h]
  unfold bytes
  rw [List.flatMap_append]
  have hp : b.point.length % 2 = 0 ∨ b.point.length % 2 = 1 := by omega
  rcases hp with hp | hp <;> rw [hp] <;> rfl

theorem native_inj {a b : Boundary} (dim : a.point.length = b.point.length)
    (h : native a = native b) : a = b := by
  apply raw_inj
  apply bytes_inj
  exact List.append_inj_left h (by rw [bytes_length, bytes_length, raw_length, raw_length, dim])

/-- Native parent input concatenates child digests as 32-byte strings. -/
def digestBytes (d : Digest) := bytes [d.1.1, d.1.2, d.2.1, d.2.2]
def ordered (ds : List Digest) := ds.flatMap digestBytes

/-- Guest parent input consists of the two returned cells per child. -/
def orderedGuest (ds : List Digest) :=
  bytes ((ds.flatMap (fun d => [d.1, d.2])).flatMap cell)

theorem ordered_eq (ds : List Digest) : orderedGuest ds = ordered ds := by
  induction ds with
  | nil => rfl
  | cons d rest ih =>
    unfold orderedGuest ordered bytes at *
    rw [List.flatMap_cons, List.flatMap_append, List.flatMap_append, ih]
    rw [List.flatMap_cons (f := digestBytes)]
    rfl

theorem ordered_inj : Function.Injective ordered := by
  apply uniform_inj (k := 32) (by decide)
  · intro d; rw [digestBytes, bytes_length]; rfl
  · rintro ⟨⟨a,b⟩, c,d⟩ ⟨⟨e,f⟩,g,h⟩ he
    have hw := bytes_inj he
    simp_all

/-!
The hint checks at the limb boundary. The model assumes that multiplication
by Y and addition use the tower basis and that a Keccak input cell requires
its third limb to vanish. The hints themselves are arbitrary base-field
limbs, as enforced by the guest's assert_in_k operations.
-/

def plus (a b : Limb) : Limb := ((BitVec.ofFin a) ^^^ (BitVec.ofFin b)).toFin

theorem plus_zero_iff (a b : Limb) : plus a b = 0 ↔ a = b := by
  unfold plus
  rw [← BitVec.toFin_zero, BitVec.toFin_inj]
  change (BitVec.ofFin a ^^^ BitVec.ofFin b = 0#64) ↔ _
  rw [BitVec.xor_eq_zero_iff]
  exact ⟨fun h => congrArg BitVec.toFin h, fun h => congrArg BitVec.ofFin h⟩

theorem zero_plus (a : Limb) : plus 0 a = a := by
  change ((0#64) ^^^ (BitVec.ofFin a)).toFin = a
  simp

/-- The tower has Y³ = Y + 1. -/
def timesY (w : Word) : Word := (w.2.2, plus w.1 w.2.2, w.2.1)
def divideY (w : Word) : Word := (plus w.1 w.2.1, w.2.2, w.1)

theorem divideY_spec (w : Word) : timesY (divideY w) = w := by
  rcases w with ⟨a,b,c⟩
  simp only [timesY, divideY, plus, BitVec.ofFin_toFin]
  have aux (x y : BitVec 64) : x ^^^ y ^^^ x = y := by
    rw [BitVec.xor_comm x y, BitVec.xor_assoc, BitVec.xor_self, BitVec.xor_zero]
  rw [aux, BitVec.toFin_ofFin]

/-- Clearing the first word's high limb and the second word's low limb
using independently supplied hints. -/
def clearHigh (s : Word) (hint : Limb) : Word := (s.1, s.2.1, plus s.2.2 hint)
def shiftLow (t : Word) (hint : Limb) : Word := divideY (plus t.1 hint, t.2.1, t.2.2)

theorem pair_hints_iff (s t : Word) (hi lo : Limb) :
    ((clearHigh s hi).2.2 = 0 ∧ (shiftLow t lo).2.2 = 0) ↔
    (hi = s.2.2 ∧ lo = t.1) := by
  exact and_congr ((plus_zero_iff _ _).trans eq_comm) ((plus_zero_iff _ _).trans eq_comm)

theorem checked_pair (s t : Word) (hi lo : Limb)
    (accepted : (clearHigh s hi).2.2 = 0 ∧ (shiftLow t lo).2.2 = 0) :
    [((clearHigh s hi).1, (clearHigh s hi).2.1), (hi,lo),
     ((shiftLow t lo).1, (shiftLow t lo).2.1)] = pair s t := by
  obtain ⟨rfl, rfl⟩ := (pair_hints_iff s t hi lo).mp accepted
  simp only [clearHigh, shiftLow, divideY, (plus_zero_iff t.1 t.1).mpr rfl, zero_plus, pair]

theorem last_hints_iff (s : Word) (hi : Limb) :
    (clearHigh s hi).2.2 = 0 ↔ hi = s.2.2 :=
  (plus_zero_iff _ _).trans eq_comm

end FatPointer.Encoding
