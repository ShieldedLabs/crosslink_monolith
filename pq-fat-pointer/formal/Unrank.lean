module
public import Wots
public import Mathlib.Data.Nat.Choose.Bounds
@[expose] public section
namespace FatPointer.Wots

/-- Available slots in decreasing index order. At a skipped position the value
comes from the higher digits, which Rust fills in subsequent passes through
the remaining slots. Returning the rest unchanged models the early break. -/
def unrank (d : ℕ) : ℕ → ℕ → ℕ → List ℕ → List ℕ
  | 0, _, _, rest => rest
  | _ + 1, 0, _, rest => rest
  | n + 1, k + 1, r, rest =>
    if n.choose (k+1) ≤ r then
      d :: unrank d n k (r - n.choose (k+1)) rest
    else
      rest.headD 4 :: unrank d n (k+1) r rest.tail

/-- Recover the combinadic rank from the positions of d. The tail consists
of all lower available slots, so the position and ordinal are determined
from the output alone. -/
def rank (d : ℕ) : List ℕ → ℕ
  | [] => 0
  | a :: xs => rank d xs + if a = d then xs.length.choose (xs.count d + 1) else 0

def remaining (d : ℕ) (xs : List ℕ) := xs.filter (fun x => decide (d < x))

theorem rank_zero {d : ℕ} {xs : List ℕ} (hd : ∀ a ∈ xs, d < a) : rank d xs = 0 := by
  induction xs with
  | nil => rfl
  | cons a xs ih =>
    rw [rank, ite_eq_right (hd a (by simp)).ne', ih (fun b hb => hd b (by simp [hb]))]

/-- Every legal rank selects exactly k distinct slots, recovers r, and
preserves the order of all unselected slots. -/
theorem unrank_correct (d n k r : ℕ) (rest : List ℕ)
    (hlen : rest.length + k = n) (hd : ∀ a ∈ rest, d < a) (hr : r < n.choose k) :
    let ds := unrank d n k r rest
    ds.Perm (List.replicate k d ++ rest) ∧ rank d ds = r ∧ remaining d ds = rest := by
  induction n generalizing k r rest with
  | zero =>
    have hk : k = 0 := by omega
    subst k
    simp only [Nat.choose_zero_right] at hr
    have hz : r = 0 := by omega
    simp [unrank, rank_zero hd, hz, remaining, List.filter_eq_self]; exact hd
  | succ n ih =>
    cases k with
    | zero =>
      simp only [Nat.choose_zero_right] at hr
      have hz : r = 0 := by omega
      simp [unrank, rank_zero hd, hz, remaining, List.filter_eq_self]; exact hd
    | succ k =>
      rw [Nat.choose_succ_succ'] at hr
      simp only [unrank]
      split
      · obtain ⟨hp, hs, ht⟩ := ih k (r - n.choose (k+1)) rest (by omega) hd (by omega)
        have hn : d ∉ rest := fun h => (hd d h).false
        have hc := hp.count_eq d
        have hl := hp.length_eq
        rw [List.count_append, List.count_replicate_self, List.count_eq_zero_of_not_mem hn,
          Nat.add_zero k] at hc
        rw [List.length_append, List.length_replicate, show k + rest.length = n by omega] at hl
        refine ⟨by rw [List.replicate_succ, List.cons_append]; exact hp.cons d, ?_, ?_⟩
        · rw [rank, hs, ite_eq_left rfl, hc, hl]
          omega
        · simpa [remaining] using ht
      · have hkn : k+1 ≤ n := by
          by_contra! h
          have hz := Nat.choose_eq_zero_of_lt h
          omega
        cases rest with
        | nil => simp only [List.length_nil] at hlen; omega
        | cons a xs =>
          rw [List.length_cons] at hlen
          have ha := hd a (by simp)
          obtain ⟨hp, hs, ht⟩ := ih (k+1) r xs (by omega)
            (fun b hb => hd b (by simp [hb])) (by omega)
          refine ⟨(hp.cons a).trans List.perm_middle.symm, ?_, ?_⟩
          · simp [rank, ha.ne', hs]
          · simp [remaining] at ht
            simp [remaining, ha, ht]

theorem unrank_count (d n k r : ℕ) (rest : List ℕ)
    (hlen : rest.length + k = n) (hd : ∀ a ∈ rest, d < a) (hr : r < n.choose k) :
    (unrank d n k r rest).count d = k := by
  have hn : d ∉ rest := fun h => (hd d h).false
  rw [(unrank_correct d n k r rest hlen hd hr).1.count_eq, List.count_append,
    List.count_replicate_self, List.count_eq_zero_of_not_mem hn, Nat.add_zero]

theorem capacities :
    2^57 ≤ Nat.choose 64 23 ∧ 2^35 ≤ Nat.choose 41 14 ∧
    2^24 ≤ Nat.choose 27 12 ∧ 2^12 ≤ Nat.choose 15 9 := by
  simp only [Nat.choose_eq_descFactorial_div_factorial]
  decide +kernel

/-- The Rust masks and shifts, in little-endian order. -/
def slice (x start width : ℕ) := x / 2^start % 2^width

theorem slice_bound (x start width : ℕ) : slice x start width < 2^width :=
  Nat.mod_lt _ (by positivity)

/-- Reversing once at the end restores the ascending slot order of the array. -/
def digits (x : ℕ) :=
  (unrank 0 64 23 (slice x 0 57)
    (unrank 1 41 14 (slice x 57 35)
      (unrank 2 27 12 (slice x 92 24)
        (unrank 3 15 9 (slice x 116 12) (List.replicate 6 4))))).reverse

/-- Read the selected positions and strip that digit before ranking the next. -/
def readRanks (ds : List ℕ) :=
  let a := ds.reverse
  let b := remaining 0 a
  let c := remaining 1 b
  let e := remaining 2 c
  (rank 0 a, rank 1 b, rank 2 c, rank 3 e)

theorem digits_correct (x : ℕ) :
    (digits x).Perm buckets ∧
    readRanks (digits x) = (slice x 0 57, slice x 57 35, slice x 92 24, slice x 116 12) := by
  obtain ⟨c0, c1, c2, c3⟩ := capacities
  let e := unrank 3 15 9 (slice x 116 12) (List.replicate 6 4)
  let c := unrank 2 27 12 (slice x 92 24) e
  let b := unrank 1 41 14 (slice x 57 35) c
  let a := unrank 0 64 23 (slice x 0 57) b
  obtain ⟨p3, r3, _⟩ := unrank_correct 3 15 9 (slice x 116 12) (List.replicate 6 4)
    (by decide) (by simp) (lt_of_lt_of_le (slice_bound ..) c3)
  obtain ⟨p2, r2, s2⟩ := unrank_correct 2 27 12 (slice x 92 24) e
    (by rw [show e.length = _ from p3.length_eq]; decide)
    (by intro z hz; have hm := p3.mem_iff.mp hz; simp at hm; omega)
    (lt_of_lt_of_le (slice_bound ..) c2)
  have t2 := p2.trans (p3.append_left _)
  obtain ⟨p1, r1, s1⟩ := unrank_correct 1 41 14 (slice x 57 35) c
    (by rw [show c.length = _ from t2.length_eq]; decide)
    (by intro z hz; have hm := t2.mem_iff.mp hz; simp at hm; omega)
    (lt_of_lt_of_le (slice_bound ..) c1)
  have t1 := p1.trans (t2.append_left _)
  obtain ⟨p0, r0, s0⟩ := unrank_correct 0 64 23 (slice x 0 57) b
    (by rw [show b.length = _ from t1.length_eq]; decide)
    (by intro z hz; have hm := t1.mem_iff.mp hz; simp at hm; omega)
    (lt_of_lt_of_le (slice_bound ..) c0)
  constructor
  · unfold buckets
    simp only [List.append_assoc]
    exact (List.reverse_perm a).trans (p0.trans (t1.append_left _))
  · change readRanks a.reverse = _
    simp only [readRanks, List.reverse_reverse]
    change rank 0 a = _ at r0
    change remaining 0 a = b at s0
    change rank 1 b = _ at r1
    change remaining 1 b = c at s1
    change rank 2 c = _ at r2
    change remaining 2 c = e at s2
    change rank 3 e = _ at r3
    rw [r0, s0, r1, s1, r2, s2, r3]

/-- Every table entry (hence also every Pascal addition used to populate
the 64 by 24 table) is representable as a u64. -/
theorem binomial_fits {n : ℕ} (hn : n < 64) (k : ℕ) : n.choose k < 2^64 :=
  lt_of_le_of_lt (Nat.choose_le_two_pow n k) (Nat.pow_lt_pow_right (by decide) hn)

def recoverDigest (ds : List ℕ) : ℕ :=
  let (a,b,c,e) := readRanks ds
  a + 2^57 * b + 2^92 * c + 2^116 * e

theorem digest_roundtrip {x : ℕ} (hx : x < 2^128) : recoverDigest (digits x) = x := by
  unfold recoverDigest
  rw [(digits_correct x).2]
  simp only [slice]
  omega

theorem digits_cost (x : ℕ) : (digits x).length = 64 ∧ cost (digits x) = 89 :=
  layer_cost (digits_correct x).1

end FatPointer.Wots
