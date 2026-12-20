module

public import WotsPlacement
public import SignatureSpec

/-!
# The WOTS-MT decoder implements the placement equations

A position sum can be evaluated from either end of the chain list. We
prove that this sum and the ordered survivors determine each placement
uniquely. Applying it four times leaves only the six long chains.
-/

@[expose] public section
namespace WotsAgreement
open WotsPlacement FatPointer.Wots

theorem positions_append (d : Nat) (xs : List Nat) (x : Nat) :
    positions d (xs ++ [x]) = positions d xs ++ (if x = d then [xs.length] else []) := by
  by_cases h : x = d <;>
    simp [positions, List.zipIdx_append, h]

theorem size (d : Nat) (xs : List Nat) :
    (positions d xs).length = xs.count d := by
  induction xs using List.reverseRecOn with
  | nil => rfl
  | append_singleton xs x ih =>
    rw [positions_append]
    by_cases h : x = d <;> simp [ih, h]

theorem position_bound {d i : Nat} {xs : List Nat} (inList : i ∈ positions d xs) :
    i < xs.length := by
  obtain ⟨⟨x,j⟩, found, rfl⟩ := List.mem_map.mp inList
  have h := List.mem_zipIdx (List.mem_filter.mp found).1
  simpa using h.2.1

theorem increasing (d : Nat) (xs : List Nat) :
    (positions d xs).Pairwise (· < ·) := by
  induction xs using List.reverseRecOn with
  | nil => exact .nil
  | append_singleton xs x ih =>
    rw [positions_append]
    split
    · rw [List.pairwise_append]
      refine ⟨ih, List.pairwise_singleton .., ?_⟩
      intro i hi j hj
      rw [List.mem_singleton] at hj
      subst j
      exact position_bound hi
    · simpa using ih

theorem value_append (ps : List Nat) (i : Nat) :
    value (ps ++ [i]) = value ps + i.choose (ps.length + 1) := by
  simp [value, List.zipIdx_append]

theorem from_left (d : Nat) (xs : List Nat) :
    value (positions d xs) = rank d xs.reverse := by
  induction xs using List.reverseRecOn with
  | nil => rfl
  | append_singleton xs x ih =>
    rw [positions_append, List.reverse_append, List.reverse_singleton, List.singleton_append, rank]
    split
    · rw [value_append, ih, size, List.count_reverse, List.length_reverse]
    · simpa using ih

/-- Every candidate has a rank strictly below its binomial bound. -/
theorem below (d : Nat) (xs : List Nat) :
    rank d xs < Nat.choose xs.length (xs.count d) := by
  induction xs with
  | nil => simp [rank]
  | cons x xs ih =>
    rw [rank, List.length_cons]
    by_cases isDigit : x = d
    · subst x
      rw [ite_eq_left rfl, List.count_cons_self, Nat.choose_succ_succ']
      exact Nat.add_lt_add_right ih _
    · rw [ite_eq_right isDigit, Nat.add_zero, List.count_cons_of_ne isDigit]
      exact ih.trans_le (Nat.choose_le_choose _ (Nat.le_succ _))

/-- In decreasing order the leading choice is forced by the rank.
Reading the chosen positions and the surviving list is a left inverse. -/
theorem rebuild (d : Nat) (xs : List Nat) (lower : ∀ x ∈ xs, d ≤ x) :
    unrank d xs.length (xs.count d) (rank d xs) (remaining d xs) = xs := by
  induction xs with
  | nil => rfl
  | cons x xs ih =>
    have hx := lower x (by simp)
    have tail : ∀ y ∈ xs, d ≤ y := fun y hy => lower y (by simp [hy])
    have recovers := ih tail
    rw [List.length_cons, rank]
    by_cases h : x = d
    · subst x
      have drop : remaining d (d :: xs) = remaining d xs := by simp [remaining]
      rw [List.count_cons_self, ite_eq_left rfl, drop, unrank,
        ite_eq_left (Nat.le_add_left ..), Nat.add_sub_cancel]
      rw [recovers]
    · have keep : remaining d (x :: xs) = x :: remaining d xs := by
        simp [remaining, show d < x by omega]
      rw [List.count_cons_of_ne h, ite_eq_right h, Nat.add_zero (rank d xs), keep]
      have bound := below d xs
      cases count : xs.count d with
      | zero =>
        have equal : remaining d xs = xs := by
          apply List.filter_eq_self.mpr
          intro y hy
          have hm : y ≠ d := by
            rintro rfl
            exact List.count_eq_zero.mp count hy
          exact decide_eq_true (show d < y by have := tail y hy; omega)
        rw [unrank, equal]
      | succ k =>
        rw [count] at bound recovers
        rw [unrank, ite_eq_right (Nat.not_le_of_lt bound)]
        exact congrArg (List.cons x) recovers

theorem higher {d : Nat} {xs : List Nat} (lo : ∀ x ∈ xs, d ≤ x) :
    ∀ x ∈ removeDigit d xs, d+1 ≤ x := by
  intro x hx
  have ⟨seen, ne⟩ := List.mem_filter.mp hx
  have := lo x seen
  simp at ne
  omega

theorem survivors {d : Nat} {xs : List Nat} (lo : ∀ x ∈ xs, d ≤ x) :
    remaining d xs.reverse = (removeDigit d xs).reverse := by
  unfold remaining removeDigit
  rw [List.filter_reverse]
  apply congrArg List.reverse
  apply List.filter_congr
  intro x hx
  have := lo x hx
  by_cases h : x = d
  · simp [h]
  · simp [h, show d < x by omega]

theorem inverse {d n k r : Nat} {xs : List Nat} (lo : ∀ x ∈ xs, d ≤ x)
    (h : stage xs d n k r) :
    xs.reverse = unrank d n k r (removeDigit d xs).reverse := by
  obtain ⟨len, count, val⟩ := h
  rw [from_left] at val
  rw [size] at count
  have law := rebuild d xs.reverse (by simpa using lo)
  rw [List.length_reverse, List.count_reverse, len, count, val, survivors lo] at law
  exact law.symm

theorem stage_of_perm {xs pattern : List Nat} {d n k r : Nat}
    (p : xs.Perm pattern) (len : pattern.length = n) (count : pattern.count d = k)
    (ranked : rank d xs.reverse = r) :
    stage xs d n k r :=
  ⟨p.length_eq.trans len, (size ..).trans ((p.count_eq d).trans count),
    (from_left ..).trans ranked⟩

theorem weighted (bs : List UInt8) (j : Nat) :
    ((bs.zipIdx j).map fun e => e.1.toNat * 256 ^ e.2).sum =
      256 ^ j * SignatureSpec.little bs := by
  induction bs generalizing j with
  | nil => simp [SignatureSpec.little]
  | cons b bs ih =>
    rw [List.zipIdx_cons, List.map_cons, List.sum_cons, ih]
    change b.toNat * 256 ^ j + 256 ^ (j+1) * SignatureSpec.little bs =
      256 ^ j * (b.toNat + 256 * SignatureSpec.little bs)
    rw [Nat.mul_add, Nat.pow_succ, Nat.mul_assoc, Nat.mul_comm b.toNat]

theorem word (bs : List UInt8) : readWord bs = SignatureSpec.little bs := by
  rw [readWord, weighted, Nat.pow_zero, Nat.one_mul]

theorem append_word (xs ys : List UInt8) :
    SignatureSpec.little (xs ++ ys) =
      SignatureSpec.little xs + 256 ^ xs.length * SignatureSpec.little ys := by
  rw [← word, readWord, List.zipIdx_append, List.map_append, List.sum_append, weighted, weighted]
  simp

theorem cross_word (low high : Nat) (bound : low < 2^7) :
    low ||| (high <<< 7) = 2^7 * high + low := by
  apply Nat.eq_of_testBit_eq
  intro i
  rw [Nat.or_comm, Nat.testBit_or, Nat.testBit_shiftLeft, Nat.testBit_two_pow_mul_add _ bound]
  by_cases h : i < 7
  · simp [h, Nat.not_le_of_lt h]
  · have ge := Nat.le_of_not_lt h
    have clear := Nat.testBit_eq_false_of_lt
      (bound.trans_le (Nat.pow_le_pow_right (by decide : 0 < 2) ge))
    simp [h, ge, clear]

/-- Two 64-bit loads and shifts yield the exact consecutive bit slices
of the one 128-bit little-endian value used by the decoder. -/
theorem fields_eq (bs : List UInt8) (len : bs.length = 16) :
    let x := SignatureSpec.little bs
    WotsPlacement.fields bs = (slice x 0 57, slice x 57 35, slice x 92 24, slice x 116 12) := by
  have size : (bs.take 8).length = 8 := by simp [len]
  have lo := SignatureSpec.little_lt (bs.take 8)
  rw [size] at lo
  have split := append_word (bs.take 8) (bs.drop 8)
  rw [List.take_append_drop, size] at split
  simp only [WotsPlacement.fields, word, Nat.shiftRight_eq_div_pow, cross_word _ _ (by omega :
    SignatureSpec.little (bs.take 8) / 2^57 < 2^7), slice, Prod.mk.injEq]
  omega

theorem residual_perm {xs ys : List Nat} (h : xs.Perm ys) (d : Nat) :
    (removeDigit d xs).Perm (removeDigit d ys) :=
  h.filter _

theorem generated (bs : List UInt8) (len : bs.length = 16) :
    Matches bs (digits (SignatureSpec.little bs)) := by
  let x := SignatureSpec.little bs
  let ds := digits x
  have lo : ∀ a ∈ ds, 0 ≤ a := fun _ _ => Nat.zero_le _
  have b := higher lo
  have c := higher b
  obtain ⟨pa, ranks⟩ := digits_correct x
  have pb := residual_perm pa 0
  have pc := residual_perm pb 1
  have pe := residual_perm pc 2
  have endPerm := residual_perm pe 3
  have leftover :
      removeDigit 3 (removeDigit 2 (removeDigit 1 (removeDigit 0 buckets))) =
        List.replicate 6 4 := by decide
  rw [leftover] at endPerm
  simp only [readRanks, Prod.mk.injEq] at ranks
  rw [survivors lo, survivors b, survivors c] at ranks
  rw [Matches, fields_eq bs len]
  exact ⟨len,
    stage_of_perm pa (by decide) (by decide) ranks.1,
    stage_of_perm pb (by decide) (by decide) ranks.2.1,
    stage_of_perm pc (by decide) (by decide) ranks.2.2.1,
    stage_of_perm pe (by decide) (by decide) ranks.2.2.2,
    List.perm_replicate.mp endPerm⟩

/-- The four placement equations have exactly one solution.
The equivalence includes all malformed candidates and byte lengths. -/
theorem matches_iff (bs : List UInt8) (ds : List Nat) :
    Matches bs ds ↔ bs.length = 16 ∧ ds = digits (SignatureSpec.little bs) := by
  constructor
  · intro h
    have len : bs.length = 16 := h.1
    rw [Matches, fields_eq bs len] at h
    obtain ⟨_, a, b, c, e, last⟩ := h
    have lo : ∀ i ∈ ds, 0 ≤ i := fun _ _ => Nat.zero_le _
    have b' := higher lo
    have c' := higher b'
    have e' := higher c'
    refine ⟨len, ?_⟩
    apply List.reverse_injective
    rw [digits, List.reverse_reverse, inverse lo a, inverse b' b, inverse c' c,
      inverse e' e, last, List.reverse_replicate]
  · rintro ⟨len, rfl⟩
    exact generated bs len

/-- A candidate exactly matches the verifier's numbers of remaining steps.
The positions are listed in increasing order of chain index. -/
theorem counts_iff (d : SignatureSpec.Node) (ds : List Nat) :
    Matches d.val ds ↔
      ds = ((List.finRange 64).map fun i => ((SignatureSpec.stepCounts d).get i).val) := by
  rw [matches_iff, SignatureSpec.stepCounts_eq, and_iff_right d.property]

theorem unique (d : SignatureSpec.Node) : ∃! ds, Matches d.val ds := by
  exact ⟨_, (counts_iff d _).mpr rfl, fun ds ok => (counts_iff d ds).mp ok⟩

theorem bytes_eq (xs ys : List UInt8) (len : xs.length = ys.length)
    (same : SignatureSpec.little xs = SignatureSpec.little ys) : xs = ys := by
  induction xs generalizing ys with
  | nil => exact (List.eq_nil_of_length_eq_zero len.symm).symm
  | cons x xs ih =>
    cases ys with
    | nil => simp at len
    | cons y ys =>
      change x.toNat + 256 * SignatureSpec.little xs =
        y.toNat + 256 * SignatureSpec.little ys at same
      have hx := x.toNat_lt
      have hy := y.toNat_lt
      exact congrArg₂ List.cons (UInt8.toNat_inj.mp (by omega))
        (ih ys (Nat.succ.inj len) (by omega))

/-- Each of the sixteen bytes can be recovered from the ordered counts. -/
theorem node_unique {d e : SignatureSpec.Node} {ds : List Nat}
    (a : Matches d.val ds) (b : Matches e.val ds) : d = e := by
  have h₁ := SignatureSpec.stepCounts_recover d
  have h₂ := SignatureSpec.stepCounts_recover e
  rw [← (counts_iff ..).mp a] at h₁
  rw [← (counts_iff ..).mp b] at h₂
  exact Subtype.ext (bytes_eq d.val e.val (d.property.trans e.property.symm)
    (h₁.symm.trans h₂))

theorem equal_of_sum {α : Type} {f g : α → Nat} (le : ∀ i, f i ≤ g i)
    (is : List α) (eq : (is.map f).sum = (is.map g).sum) : is.map f = is.map g := by
  induction is with
  | nil => rfl
  | cons i is ih =>
    have tail : (is.map f).sum ≤ (is.map g).sum := List.sum_le_sum fun j _ => le j
    have head := le i
    simp only [List.map_cons, List.sum_cons] at eq
    exact congrArg₂ List.cons (by omega) (ih (by omega))

/-- The fixed total and exact recovery give the WOTS-MT antichain
property. Pointwise comparable schedules encode the same node. This
statement concerns chain counts alone, independently of any hash. -/
theorem antichain {d e : SignatureSpec.Node}
    (le : ∀ i, ((SignatureSpec.stepCounts d).get i).val ≤
      ((SignatureSpec.stepCounts e).get i).val) : d = e := by
  have totals := (SignatureSpec.steps_total d).trans (SignatureSpec.steps_total e).symm
  simp only [SignatureSpec.steps, List.length_map, List.length_finRange] at totals
  have same := equal_of_sum le (List.finRange 64) totals
  exact node_unique ((counts_iff d _).mpr same.symm) ((counts_iff e _).mpr rfl)

end WotsAgreement
