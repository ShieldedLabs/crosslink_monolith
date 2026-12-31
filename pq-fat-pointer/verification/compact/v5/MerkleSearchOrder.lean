module
public import Std

/-! The native binary search follows a lower-bound interval. On a
    strictly increasing key vector comparison agrees with index order. -/
@[expose] public section
namespace Compact.Portable.ReaderSearch

theorem before (xs : List Nat) (sorted : xs.Pairwise (· < ·))
    (i j : Nat) (hi : i < xs.length) (hj : j < xs.length) :
    xs[i] < xs[j] ↔ i < j := by
  constructor
  · intro h
    rcases Nat.lt_trichotomy i j with low | same | high
    · exact low
    · subst j; exact False.elim (Nat.lt_irrefl _ h)
    · exact False.elim (Nat.not_lt_of_ge
        (Nat.le_of_lt (List.pairwise_iff_getElem.mp sorted j i hj hi high)) h)
  · exact List.pairwise_iff_getElem.mp sorted i j hi hj

theorem middle (lo hi : Nat) (lt : lo < hi) :
    lo ≤ lo + (hi-lo)/2 ∧ lo + (hi-lo)/2 < hi := by omega

end Compact.Portable.ReaderSearch
