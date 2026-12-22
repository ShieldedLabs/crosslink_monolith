module
import all Init.Control.State
import all Init.Control.Option
public import NativeReference

/-! The independent checked opening can succeed only if the physical
    observation reaches the exact requested root without consuming front
    bytes. Reconstruct the single event on a successful split read. -/
@[expose] public section
namespace Compact.Portable.ReaderOpening
open FlatSpec FlatProtocol MerkleFrontier

set_option maxHeartbeats 1000000

def logged (c : Cursor) (v : FlatProtocol.Level) (qs : List Nat) (rows : List Node) :=
  { c with events := .opening v qs (qs.map (pick rows)) :: c.events }

def Wanted (v : FlatProtocol.Level) (root : Bytes) (qs : List Nat) (c : Cursor) :=
  (openRows v root (v.folds == 6) qs).run c

def Success (v : FlatProtocol.Level) (root : Bytes) (qs : List Nat) (c : Cursor) :=
  ∃ rows history rest, (observe v qs).run (c.front ++ c.back.reverse) =
    some ((rows,[(0,root)],history),c.front ++ rest)

private theorem fail (c : Cursor) : (failure : Walk Unit).run c = none := rfl

theorem reject (v : FlatProtocol.Level) (root : Bytes) (qs : List Nat) (c : Cursor)
    (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth)
    (bad : ¬Success v root qs c) : Wanted v root qs c = none := by
  rw [Wanted,reference_open v root qs nonempty inside]
  cases seen : (inspect takeBack v qs).run c with
  | none => simp [seen]
  | some entry =>
    obtain ⟨⟨rows,top,history⟩,d⟩ := entry
    by_cases good : top = [(0,root)]
    · subst top
      exact False.elim (bad ⟨rows,history,d.back.reverse,
        ((observe_exact v qs).lift _ _ _ seen).2 c.front⟩)
    · simp [seen,guard,good,fail]

theorem accept (v : FlatProtocol.Level) (root : Bytes) (qs : List Nat)
    (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth)
    (c d : Cursor) (rows : List Node) (history : List (List Node))
    (seen : (inspect takeBack v qs).run c = some ((rows,[(0,root)],history),d)) :
    Wanted v root qs c = some ((),logged d v qs rows) := by
  rw [Wanted,reference_open v root qs nonempty inside]
  simp [seen,guard,logged]

theorem shortage (v : FlatProtocol.Level) (root : Bytes) (qs : List Nat)
    (c : Cursor) (rows : List Node) (top : List Node) (history : List (List Node))
    (after : Bytes) (short : after.length < c.front.length)
    (seen : (observe v qs).run (c.front ++ c.back.reverse) =
      some ((rows,top,history),after)) : ¬Success v root qs c := by
  rintro ⟨_,_,_,run⟩
  have eq := (Prod.mk.inj (Option.some.inj (seen.symm.trans run))).2
  rw [eq,List.length_append] at short
  omega

end Compact.Portable.ReaderOpening
