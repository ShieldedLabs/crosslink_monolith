module

public import RecReference

/-!
# The flat proof's second cursor

WHIR openings are read from the end of the proof, one entire token at a
time. Distinct rows and absent siblings have public widths. The bytes
within each token keep their little-endian order. This module proves
the exact split for arbitrary byte lists, independently of the tree.
-/

@[expose] public section
namespace RecursiveV3.Tokens
open FlatSpec

/-- Pack in reverse token order. -/
def pack (xs : List Bytes) : Bytes := xs.reverse.flatten

def cursor : List Nat → Bytes → Option (List Bytes × Bytes)
  | [], bs => some ([], bs)
  | n::ns, bs => do
    let chunk := bs.take n
    if chunk.length = n then
      let (xs, extra) ← cursor ns (bs.drop n)
      return (chunk.reverse :: xs, extra)
    else none

def read (widths : List Nat) (bs : Bytes) : Option (List Bytes × Bytes) := do
  let (xs, left) ← cursor widths bs.reverse
  return (xs, left.reverse)

theorem pack_cons (x : Bytes) (xs : List Bytes) : pack (x::xs) = pack xs ++ x := by
  simp [pack]

theorem size (xs : List Bytes) : (pack xs).length = (xs.map List.length).sum := by
  induction xs with
  | nil => rfl
  | cons x xs ih => simp [pack_cons, ih, Nat.add_comm]

theorem cursor_iff (ns : List Nat) (buf : Bytes) (xs : List Bytes) (rest : Bytes) :
    cursor ns buf = some (xs, rest) ↔
    xs.map List.length = ns ∧ buf = (pack xs).reverse ++ rest := by
  induction ns generalizing buf xs with
  | nil => cases xs <;> simp [cursor, pack]
  | cons n ns ih =>
    constructor
    · rw [cursor]
      dsimp only
      split
      · rename_i fit
        intro ok
        obtain ⟨⟨ys, tail⟩, step, eq⟩ := Option.bind_eq_some_iff.mp ok
        cases eq
        obtain ⟨len, data⟩ := (ih ..).mp step
        constructor
        · simp [fit, len]
        · rw [pack_cons, List.reverse_append, List.reverse_reverse, List.append_assoc,
            ← data, List.take_append_drop]
      · simp
    · cases xs with
      | nil => simp
      | cons y ys =>
        rintro ⟨e, rfl⟩
        obtain ⟨rfl, rfl⟩ := List.cons.inj e
        have sub := (ih _ ys).mpr ⟨rfl, rfl⟩
        rw [pack_cons, List.reverse_append, List.append_assoc, cursor]
        have slice (z : Bytes) :
            (y.reverse ++ z).take y.length = y.reverse ∧
            (y.reverse ++ z).drop y.length = z := by
          rw [← List.length_reverse (as := y)]
          simp only [List.take_left, List.drop_left, and_self]
        simp [ (slice _).1, (slice _).2, sub]

theorem read_iff (ns : List Nat) (bs : Bytes) (xs : List Bytes) (pre : Bytes) :
    read ns bs = some (xs, pre) ↔ xs.map List.length = ns ∧ bs = pre ++ pack xs := by
  constructor
  · intro ok
    obtain ⟨⟨ys, rest⟩, step, eq⟩ := Option.bind_eq_some_iff.mp ok
    cases eq
    obtain ⟨len, data⟩ := (cursor_iff ..).mp step
    exact ⟨len, by simpa using congrArg List.reverse data⟩
  · rintro ⟨rfl, rfl⟩
    have h := (cursor_iff _ _ xs pre.reverse).mpr ⟨rfl, rfl⟩
    simp [read, h]

theorem roundtrip (xs : List Bytes) (pre : Bytes) :
    read (xs.map List.length) (pre ++ pack xs) = some (xs, pre) :=
  (read_iff ..).mpr ⟨rfl, rfl⟩

theorem unique {ns : List Nat} {bs : Bytes} {xs ys : List Bytes} {a b : Bytes}
    (x : xs.map List.length = ns) (y : ys.map List.length = ns)
    (p : bs = a ++ pack xs) (q : bs = b ++ pack ys) : xs = ys ∧ a = b :=
  Prod.mk.inj (Option.some.inj (((read_iff ..).mpr ⟨x, p⟩).symm.trans
    ((read_iff ..).mpr ⟨y, q⟩)))

/-- The two word sizes are four bytes for a digest limb and eight for a row limb. -/
def unpack : Nat → Nat → Bytes → Option (List Nat)
  | _, 0, bs => if bs.isEmpty then some [] else none
  | k, n+1, bs => do
    let (x, rem) ← Reader.cut k bs
    let xs ← unpack k n rem
    return RosterSpec.le x :: xs

theorem unpack_words (k : Nat) (xs : List Nat) (ok : ∀ x ∈ xs, x < 256^k) :
    unpack k xs.length (xs.flatMap (littleEndian k)) = some xs := by
  induction xs with
  | nil => rfl
  | cons x xs ih =>
    obtain ⟨h, rest⟩ := List.forall_mem_cons.mp ok
    have split := (Reader.cut_iff k _ (littleEndian k x)
      (xs.flatMap (littleEndian k))).mpr ⟨littleEndian_length .., rfl⟩
    simp [unpack, split, littleEndian_read h, ih rest]

theorem words_length (k : Nat) (xs : List Nat) :
    (xs.flatMap (littleEndian k)).length = k * xs.length := by
  induction xs <;> simp_all [Nat.mul_succ, Nat.add_comm]

end RecursiveV3.Tokens
