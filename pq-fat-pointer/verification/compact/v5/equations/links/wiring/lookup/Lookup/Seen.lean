module
public import Lookup.Base
@[expose] public section
namespace RustEval.Lookup
open FatPointer Wiring
noncomputable section

def wordAt (seen : Array Nat) (i : Row) := seen[i.val]?.getD 0

def clear (seen : Array Nat) (x : Word) :=
  (wordAt seen x.row).testBit x.col.val = false

def flagged (seen : Array Nat) (x : Word) :=
  seen.setIfInBounds x.row.val (wordAt seen x.row + 2^x.col.val)

def valid (seen : Array Nat) (xs : Tape) :=
  (∀ x ∈ xs, clear seen x) ∧ Wiring.Distinct xs

theorem word_read (seen : Array Nat) (i : Row) (h : seen.size = 561) :
    seen[i.val]? = some (wordAt seen i) := by
  have hi : i.val < seen.size := h.symm ▸ i.isLt
  simp only [wordAt,getElem?_pos seen i.val hi,Option.getD_some]

theorem clear_next (seen : Array Nat) (x y : Word) (h : seen.size = 561)
    (hx : clear seen x) :
    clear (flagged seen x) y ↔ clear seen y ∧ (x.row ≠ y.row ∨ x.col ≠ y.col) := by
  have hi : x.row.val < seen.size := h.symm ▸ x.row.isLt
  by_cases row : x.row = y.row
  · have eq : (flagged seen x)[y.row.val]? = some (wordAt seen x.row + 2^x.col.val) := by
      simp [flagged,← row,hi]
    rw [clear,wordAt,eq,Option.getD_some,set_bit _ _ _ hx]
    simp [clear,← row,Fin.ext_iff,ne_comm,and_comm]
  · have ne : x.row.val ≠ y.row.val := fun h => row (Fin.ext h)
    simp [clear,wordAt,flagged,row,ne]

theorem valid_next (seen : Array Nat) (x : Word) (xs : Tape) (h : seen.size = 561)
    (hx : clear seen x) :
    valid seen (x :: xs) ↔ valid (flagged seen x) xs := by
  simp only [valid,List.forall_mem_cons,hx,Wiring.Distinct,List.pairwise_cons,
    clear_next _ _ _ h hx,forall_and]
  tauto

theorem valid_initial (xs : Tape) : valid (Array.replicate 561 0) xs ↔ Wiring.Distinct xs := by
  have h (w : Word) : clear (Array.replicate 561 0) w := by
    simp [clear,wordAt,w.row.isLt]
  simp [valid,h]
end
end RustEval.Lookup
