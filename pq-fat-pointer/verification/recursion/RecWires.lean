module

public import RecLayout
public import RecCircuit

/-!
# Addressing retained blocks

Each base word in the projection is read from the appropriate column
of the same BLAKE3 block used by the authentication path. The shared
layout definitions are also the postconditions of the Aeneas pilot.
-/

@[expose] public section
namespace RecursiveV3.Addresses
open Circuit FatPointer.MergeAuth FatPointer.Blake3

variable {K : Type}

theorem width (q : Query K) : 8*q.kind.blocks = 48 ∨ 8*q.kind.blocks = 64 := by
  cases q.kind <;> decide

theorem dimensions {q : Query K} {r : Row} (h : Full q r) :
    q.skip = Layout.skip (8*q.kind.blocks) q.used ∧
    q.partial = Layout.leading (8*q.kind.blocks) q.used ∧
    r.active.length = Layout.blocks (8*q.kind.blocks) q.used := by
  have bound := ((padding_iff ..).mpr h).1
  refine ⟨rfl, rfl, ?_⟩
  change r.active.length = 8*q.kind.blocks/8 - q.skip
  omega

theorem block_tag (cv : Digest) (first last : Bool) (m : Message) :
    ((block cv first last m).control[3]).toNat = Layout.flags first last := by
  cases first <;> cases last <;> rfl

theorem tag {q : Query K} {r : Row} (ok : q.Shape) (h : Full q r)
    {i n : Nat} (leaf : i < n) (cv : Digest) (m : Message) :
    let j := i % r.active.length + q.skip
    (Layout.control i n r.active.length q.skip).2.2 =
      ((block cv (j == 0) (j+1 == q.kind.blocks) m).control[3]).toNat := by
  dsimp only
  rw [block_tag]
  obtain ⟨sk, _, st⟩ := dimensions h
  rw [sk, st, Layout.control_leaf leaf (width q) ok.1 ok.2.1, Layout.leafTag]
  rw [show 8*q.kind.blocks/8 = q.kind.blocks by omega]

def readWord (active : List Message) (first : Nat) (addr : Nat × Nat) : Option Nat := do
  let m ← active[addr.1-first]?
  (words m)[addr.2-4]?

theorem column (active : List Message) (first j : Nat) :
    readWord active first (Layout.cell first j) = (active.flatMap words)[j]? := by
  induction active generalizing j with
  | nil => simp [readWord]
  | cons m rest ih =>
    rw [List.flatMap_cons]
    by_cases small : j < 8
    · rw [List.getElem?_append_left (by simpa using small)]
      simp [readWord, Layout.cell, Nat.div_eq_of_lt small, Nat.mod_eq_of_lt small]
    · rw [List.getElem?_append_right (by simpa using (show 8 ≤ j by omega)), words_len,
          ← ih (j-8)]
      have a : j/8 = (j-8)/8 + 1 := by omega
      have b : j%8 = (j-8)%8 := by omega
      simp [readWord, Layout.cell, a, b]

/-- Quantify over the word coefficients that the circuit actually uses.
The same formula also bounds the first partial block of each leaf. -/
theorem projection_cell [Field K] {q : Query K} {r : Row} (b : Basis K)
    (ok : q.Shape) (h : Full q r) (first j : Nat)
    (live : j < ((coefficients b q).drop (8*q.skip)).length) :
    let a := Layout.cell first j
    first ≤ a.1 ∧ a.1 < first + r.active.length ∧ 4 ≤ a.2 ∧ a.2 < 12 ∧
    (readWord r.active first a).map b.embed = ((r.active.flatMap words).map b.embed)[j]? := by
  rw [no_truncation b ok h, List.length_map, words_length] at live
  obtain ⟨lo, hi, left, right, _⟩ := Layout.location first live
  exact ⟨lo, hi, left, right, by simp [column]⟩

theorem halves (l r : Digest) (side j : Nat) (s : side < 2) (k : j < 4) :
    let msg : Message := l ++ r
    let cv := if side = 0 then l else r
    let offset := 2 * (Layout.sibling side j - 4)
    msg[offset]? = cv[2*j]? ∧ msg[offset+1]? = cv[2*j+1]? := by
  have h : side = 0 ∨ side = 1 := by omega
  rcases h with rfl | rfl
  · dsimp [Layout.sibling]
    rw [Vector.getElem?_append_left (by omega), Vector.getElem?_append_left (by omega)]
    simp
  · dsimp [Layout.sibling]
    rw [Vector.getElem?_append_right (by omega), Vector.getElem?_append_right (by omega)]
    constructor <;> congr 1 <;> omega

end RecursiveV3.Addresses
