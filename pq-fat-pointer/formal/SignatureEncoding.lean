module

public import SignatureLayout

/-!
Construct the exact BLINCS byte strings read by the application predicate.
The first 32 bytes hold the salt. The remaining 414 entries are laid out in
the order fixed by the [wire table](https://github.com/ShieldedLabs/blincs-paper/blob/9823330ce6b0c512a507ab623e3b73f7960134cb/BLINCS_SPEC.tex#L367-L394).
-/

@[expose] public section
namespace SignatureSpec.Signing

theorem field_left {m n : Nat} (a : Bytes m) (b : Bytes n) :
    field (join a b) 0 m (by omega) = a := by
  apply Subtype.ext
  exact List.take_left' a.property

theorem field_right {m n : Nat} (a : Bytes m) (b : Bytes n) :
    field (join a b) m n (by omega) = b := by
  apply Subtype.ext
  change (List.drop m (a.val ++ b.val)).take n = b.val
  rw [List.drop_left' a.property, List.take_of_length_le (Nat.le_of_eq b.property)]

/-- Logical fields emitted by a correct signing computation. -/
structure Components where
  randomizer : Bytes 32
  disclosed : Fin 16 → Node
  forestPath : Fin 16 → Fin 11 → Node
  chain : Layer → Fin 64 → Node
  layerPath : (l : Layer) → Fin (height l) → Node

namespace Components

/-- Invert the ordinal of a 16-byte signature entry after the salt. -/
def position (i : Fin 414) : Piece :=
  if h : i.val < 192 then
    .fors ⟨i.val / 12, by omega⟩ ⟨i.val % 12, by omega⟩
  else if h₀ : i.val < 264 then
    .ht 0 ⟨i.val - 192, by change i.val - 192 < 72; omega⟩
  else if h₁ : i.val < 336 then
    .ht 1 ⟨i.val - 264, by change i.val - 264 < 72; omega⟩
  else
    .ht 2 ⟨i.val - 336, by change i.val - 336 < 78; omega⟩

theorem position_ordinal (i : Fin 414) : (position i).ordinal = i.val := by
  unfold position
  split
  · simp only [Piece.ordinal]
    omega
  · split
    · change 192 + (i.val - 192) = i.val
      omega
    · split
      · change 264 + (i.val - 264) = i.val
        omega
      · change 336 + (i.val - 336) = i.val
        omega

def entry (t : Components) : Piece → Node
  | .fors i part =>
    if h : part.val = 0 then t.disclosed i
    else t.forestPath i ⟨part.val - 1, by omega⟩
  | .ht l part =>
    if h : part.val < 64 then t.chain l ⟨part.val, h⟩
    else t.layerPath l ⟨part.val - 64, by omega⟩

private theorem packed_length {α : Type} (xs : List α) (f : α → Node) :
    (xs.flatMap fun i => (f i).val).length = 16 * xs.length := by
  induction xs with
  | nil => rfl
  | cons x xs ih =>
    rw [List.flatMap_cons, List.length_append, (f x).property, ih, List.length_cons]
    omega

private theorem packed_entry {α : Type} (xs : List α) (f : α → Node)
    (i : Nat) (hi : i < xs.length) :
    (((xs.flatMap fun x => (f x).val).drop (16 * i)).take 16) = (f xs[i]).val := by
  induction xs generalizing i with
  | nil => simp at hi
  | cons x xs ih =>
    rw [List.flatMap_cons]
    cases i with
    | zero =>
      rw [Nat.mul_zero, List.drop_zero, List.getElem_cons_zero, List.take_left' (f x).property]
    | succ i =>
      rw [show 16 * (i + 1) = 16 + 16 * i by omega, ← List.drop_drop,
        List.drop_left' (f x).property, List.getElem_cons_succ]
      exact ih i (by simpa using hi)

/-- Serialize the signer outputs as one salt and 414 consecutive nodes. -/
def encode (t : Components) : Signature :=
  let entries := fun i => t.entry (position i)
  let body : Bytes 6624 := ⟨(List.finRange 414).flatMap fun i => (entries i).val, by
    rw [packed_length, List.length_finRange]⟩
  join t.randomizer body

theorem salt_encode (t : Components) : salt t.encode = t.randomizer := by
  unfold salt encode
  exact field_left _ _

theorem read_encode (t : Components) (p : Piece) :
    Piece.read t.encode p = t.entry p := by
  have lim := p.bounds.2
  unfold Piece.offset at lim
  have hp : p.ordinal < (List.finRange 414).length := by rw [List.length_finRange]; omega
  have pos : position (List.finRange 414)[p.ordinal] = p := by
    apply Piece.ordinal_injective
    rw [position_ordinal, List.getElem_finRange, Fin.val_cast]
  apply Subtype.ext
  simp only [Piece.read, field, encode, join, Piece.offset]
  rw [← List.drop_drop, List.drop_left' t.randomizer.property,
    packed_entry (List.finRange 414) (fun i => t.entry (position i)) p.ordinal hp, pos]

theorem read_disclosed (t : Components) (i : Fin 16) :
    Piece.read t.encode (.fors i 0) = t.disclosed i := by
  rw [read_encode]
  rfl

theorem read_forestPath (t : Components) (i : Fin 16) (k : Fin 11) :
    Piece.read t.encode (.fors i k.succ) = t.forestPath i k := by
  rw [read_encode]
  simp [entry]

theorem read_chain (t : Components) (l : Layer) (c : Fin 64) :
    Piece.read t.encode (.ht l ⟨c.val, by omega⟩) = t.chain l c := by
  rw [read_encode]
  simp [entry, c.isLt]

theorem read_layerPath (t : Components) (l : Layer) (k : Fin (height l)) :
    Piece.read t.encode (.ht l ⟨64 + k.val, by omega⟩) = t.layerPath l k := by
  rw [read_encode]
  simp [entry, show ¬64 + k.val < 64 by omega]

end Components
end SignatureSpec.Signing
