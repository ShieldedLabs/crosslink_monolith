module

public import RosterCommitment
public import RosterEncoding

/-!
# Weighted overlap of two application witnesses

This is a statement about positions, weights and raw signature validity.
Quorum overlap does not imply that keys have different human owners,
that signers obey consensus policy, or that a proof verifier is sound.
-/

@[expose] public section
namespace FlatSpec
variable {s t : Statement}

/-- No two bitmaps on an admitted roster denote the same selected set. -/
theorem Statement.bitmap_ext (h : ∀ i < 1024, s.selected i = t.selected i) :
    s.bitmap = t.bitmap := by
  apply Subtype.ext
  apply List.ext_getElem (s.bitmap.property.trans t.bitmap.property.symm)
  intro i hi hj
  apply UInt8.toNat_inj.mp
  apply Nat.eq_of_testBit_eq
  intro j
  by_cases small : j < 8
  · have lim : i < 128 := by simpa only [s.bitmap.property] using hi
    have e := h (8 * i + j) (by omega)
    have div : (8 * i + j) / 8 = i := by omega
    have mod : (8 * i + j) % 8 = j := by omega
    simpa only [Statement.selected, div, mod, List.getD_eq_getElem?_getD,
      List.getElem?_eq_getElem hi, List.getElem?_eq_getElem hj, Option.getD_some] using e
  · have ge : 256 ≤ 2 ^ j := Nat.pow_le_pow_right (by decide : 0 < 2) (by omega : 8 ≤ j)
    rw [Nat.testBit_eq_false_of_lt ((s.bitmap.val[i]).toNat_lt.trans_le ge),
        Nat.testBit_eq_false_of_lt ((t.bitmap.val[i]).toNat_lt.trans_le ge)]

theorem Admissible.same_bitmap {a : Roster s} {b : Roster t}
    (sa : Admissible s a) (tb : Admissible t b) (size : s.seats.val = t.seats.val)
    (same : ∀ i : Fin s.seats.val, i ∈ s.signers ↔ i.cast size ∈ t.signers) :
    s.bitmap = t.bitmap := by
  apply Statement.bitmap_ext
  intro i below
  apply Bool.eq_iff_iff.mpr
  by_cases inside : i < s.seats.val
  · simpa [Statement.signers] using same ⟨i, inside⟩
  · constructor
    · exact fun marked => (inside (sa.highBits i below marked)).elim
    · exact fun marked => (inside (size.symm ▸ tb.highBits i below marked)).elim

theorem Admissible.threshold {r : Roster s} (h : Admissible s r) :
    (2 * totalStake r) / 3 + 1 ≤ signedStake r := by
  have := h.quorum
  omega

theorem Admissible.bounds {r : Roster s} (h : Admissible s r) :
    signedStake r ≤ totalStake r ∧ totalStake r ≤ 1024 * (2^32 - 1) ∧
    2 * totalStake r < 2^64 ∧ 3 * signedStake r < 2^64 := by
  have cap := (valid_iff s r []).mpr h
  have limits := FlatRoster.no_overflow _ cap.cap
  rw [total_eq, signed_eq _ _ _ h.size.2] at limits
  exact limits

/-- The number of distinct selected public keys equals the number of set
    positions. This would not follow from distinct row indices alone. -/
theorem Admissible.key_count {r : Roster s} (h : Admissible s r) :
    (s.signers.image fun i => (r i).key).card = s.signers.card :=
  Finset.card_image_of_injective _ h.distinct

namespace Overlap

def positions (t : Statement) (n : Nat) : Finset (Fin n) :=
  Finset.univ.filter fun i => t.selected i.val

def stake {n : Nat} (r : Fin n → Member) (group : Finset (Fin n)) : Nat :=
  ∑ i ∈ group, (r i).stake.val

private theorem total_align {m n : Nat} (e : n = m) (b : Fin m → Member) :
    stake (Commitment.align e b) Finset.univ = stake b Finset.univ := by
  subst m
  rfl

private theorem selected_align {m n : Nat} (e : n = m) (b : Fin m → Member) (v : Statement) :
    stake (Commitment.align e b) (positions v n) = stake b (positions v m) := by
  subst m
  rfl

/-- Counting the same position in two quorums is allowed here. Counting
    it twice within either one would invalidate this identity. -/
theorem strict {a : Roster s} {b : Roster t} (ha : Admissible s a) (hb : Admissible t b)
    (size : s.seats.val = t.seats.val) (same : a = Commitment.align size b) :
    totalStake a < 3 * stake a (s.signers ∩ positions t s.seats.val) := by
  have total : totalStake a = totalStake b := by
    rw [same]
    exact total_align size b
  have selected : stake a (positions t s.seats.val) = signedStake b := by
    rw [same]
    exact selected_align size b t
  have le : stake a (s.signers ∪ positions t s.seats.val) ≤ totalStake a :=
    Finset.sum_le_sum_of_subset (Finset.subset_univ _)
  have add := Finset.sum_union_inter (s₁ := s.signers) (s₂ := positions t s.seats.val)
    (f := fun i => (a i).stake.val)
  have eq : stake a (s.signers ∪ positions t s.seats.val) +
      stake a (s.signers ∩ positions t s.seats.val) =
      signedStake a + stake a (positions t s.seats.val) := add
  have q := ha.quorum
  have r := hb.quorum
  omega

/-- If the positions set aside by the caller have at most one third of
    all stake, the intersection contains some other position. -/
theorem outside {a : Roster s} {b : Roster t} (ha : Admissible s a) (hb : Admissible t b)
    (size : s.seats.val = t.seats.val) (same : a = Commitment.align size b)
    (excluded : Finset (Fin s.seats.val)) (limit : 3 * stake a excluded ≤ totalStake a) :
    ∃ i ∈ s.signers, i ∉ excluded ∧ i.cast size ∈ t.signers := by
  by_contra missing
  have subset : s.signers ∩ positions t s.seats.val ⊆ excluded := by
    intro i hi
    obtain ⟨left, right⟩ := Finset.mem_inter.mp hi
    by_contra outside
    exact missing ⟨i, left, outside, by simpa [positions, Statement.signers] using right⟩
  have le : stake a (s.signers ∩ positions t s.seats.val) ≤ stake a excluded :=
    Finset.sum_le_sum_of_subset subset
  have := strict ha hb size same
  omega

end Overlap

/-- The two witnesses include a signature for the very same key outside
    the caller's exclusion set. The equal external lengths, equal roots,
    local hash hypothesis and stake bound are explicit premises. -/
theorem ValidFatPointer.common_signer {a : Witness s} {b : Witness t}
    (ha : ValidFatPointer s a) (hb : ValidFatPointer t b)
    (size : s.seats.val = t.seats.val) (root : s.rosterRoot = t.rosterRoot)
    (binding : Commitment.BindingOn a.roster (Commitment.align size b.roster))
    (excluded : Finset (Fin s.seats.val))
    (limit : 3 * Overlap.stake a.roster excluded ≤ totalStake a.roster) :
    ∃ i ∈ s.signers, i ∉ excluded ∧ i.cast size ∈ t.signers ∧
      a.roster i = b.roster (i.cast size) ∧
      ∃ σ τ, a.signatureAt i = some σ ∧ b.signatureAt (i.cast size) = some τ ∧
        Signed s.vote (a.roster i).key σ ∧ Signed t.vote (a.roster i).key τ := by
  have same := ha.sameRoster hb size root binding
  obtain ⟨i, left, safe, right⟩ := Overlap.outside ha.admission hb.admission size same excluded limit
  have row : a.roster i = b.roster (i.cast size) := congrFun same i
  obtain ⟨σ, pos, first⟩ := ha.signed i left
  obtain ⟨τ, other, second⟩ := hb.signed _ right
  exact ⟨i, left, safe, right, row, σ, τ, pos, other, first, by rw [row]; exact second⟩

end FlatSpec
