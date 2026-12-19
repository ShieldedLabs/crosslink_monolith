module
public import FatPointer
public import Mathlib.Algebra.BigOperators.Group.Finset.Basic
public import Mathlib.Data.List.Nodup

@[expose] public section
namespace FlatRoster

/-- The decoded header and roster. Only the first 32 bitmap words and first
    `seats` keys and stakes are observed. Keys are opaque identifiers for
    the exact 48-byte key strings. Hash binding and signature checks are
    separate from this part of the verifier. -/
structure Input where
  seats : ℕ
  height : ℕ
  precommit : Bool
  key : ℕ → ℕ
  stake : ℕ → Fin (2^32)
  bitmap : ℕ → Fin (2^32)

/-- The bit numbering used by Context::selected. -/
def selected (r : Input) (i : ℕ) : Bool :=
  decide (i < 1024) && (r.bitmap (i / 32)).val.testBit (i % 32)

/-- Check the upper part of the partially used word and all following words. -/
def cleanBitmap (r : Input) : Bool :=
  (List.range 32).all fun w =>
    if w < r.seats / 32 then true
    else if w = r.seats / 32 then decide ((r.bitmap w).val >>> (r.seats % 32) = 0)
    else decide ((r.bitmap w).val = 0)

theorem selected_word (r : Input) {w j : ℕ} (hw : w < 32) (hj : j < 32) :
    selected r (32*w+j) = (r.bitmap w).val.testBit j := by
  have h : 32*w+j < 1024 := by omega
  have hq : (32*w+j) / 32 = w := by omega
  have hr : (32*w+j) % 32 = j := by omega
  simp [selected, h, hq, hr]

private theorem limits (r : Input) :
    cleanBitmap r ↔ ∀ w < 32, (r.bitmap w).val < 2 ^ (r.seats - 32 * w) := by
  simp only [cleanBitmap, List.all_eq_true, List.mem_range]
  apply forall_congr'
  intro w
  apply forall_congr'
  intro _
  split
  · have hl : 32 ≤ r.seats - 32 * w := by omega
    have h : (r.bitmap w).val < 2 ^ (r.seats - 32*w) :=
      lt_of_lt_of_le (r.bitmap w).isLt (Nat.pow_le_pow_right (by decide) hl)
    simp [h]
  · split
    · have hl : r.seats - 32*w = r.seats % 32 := by omega
      simp [hl, Nat.shiftRight_eq_div_pow, Nat.div_eq_zero_iff]
    · have hl : r.seats - 32*w = 0 := by omega
      simp [hl]

/-- No high bit can name an absent signer, including at word boundaries. -/
theorem cleanBitmap_iff (r : Input) :
    cleanBitmap r ↔ ∀ i, selected r i = true → i < r.seats := by
  rw [limits]
  constructor
  · intro h i hi
    simp only [selected, Bool.and_eq_true, decide_eq_true_eq] at hi
    by_contra he
    have hw : i / 32 < 32 := by omega
    have hl : r.seats - 32*(i/32) ≤ i % 32 := by omega
    have hbit := Nat.testBit_lt_two_pow
      (lt_of_lt_of_le (h _ hw) (Nat.pow_le_pow_right (by decide) hl))
    rw [hi.2] at hbit
    contradiction
  · intro h w hw
    by_contra! he
    obtain ⟨j, hj, bit⟩ := Nat.exists_ge_and_testBit_of_ge_two_pow he
    have hj32 : j < 32 := by
      by_contra! ge
      have hbit := Nat.testBit_lt_two_pow
        (lt_of_lt_of_le (r.bitmap w).isLt (Nat.pow_le_pow_right (by decide) ge))
      rw [bit] at hbit
      contradiction
    have hk := h (32*w + j) ((selected_word r hw hj32).trans bit)
    omega

def signers (r : Input) : Finset ℕ := (Finset.range r.seats).filter (selected r ·)

def total (r : Input) : ℕ := ∑ i ∈ Finset.range r.seats, (r.stake i).val

def signed (r : Input) : ℕ := ∑ i ∈ signers r, (r.stake i).val

/-- Count set bits in the 32 bitmap words, as used to slice the proof. -/
def count (r : Input) : ℕ :=
  ∑ w ∈ Finset.range 32, ∑ j ∈ Finset.range 32,
    if (r.bitmap w).val.testBit j then 1 else 0

private theorem count_words (r : Input) (n : ℕ) (hn : n ≤ 32) :
    (∑ w ∈ Finset.range n, ∑ j ∈ Finset.range 32,
      if (r.bitmap w).val.testBit j then 1 else 0 : ℕ) =
    ∑ i ∈ Finset.range (32*n), if selected r i then 1 else 0 := by
  induction n with
  | zero => simp
  | succ k ih =>
    rw [Finset.sum_range_succ, ih (by omega), Nat.mul_succ, Finset.sum_range_add]
    refine congrArg (Nat.add _) ?_
    refine Finset.sum_congr rfl fun j hj => ?_
    rw [selected_word r (by omega) (Finset.mem_range.mp hj)]

/-- The proof prefix has precisely one 80-byte hint per selected roster
    position. This counts the slots, not the bytes consumed by a parser. -/
theorem count_eq (r : Input) (clean : cleanBitmap r) (cap : r.seats ≤ 1024) :
    count r = (signers r).card := by
  have hs : (Finset.range (32*32)).filter (selected r ·) = signers r := by
    ext i
    simp only [signers, Finset.mem_filter, Finset.mem_range]
    constructor
    · exact fun h => ⟨(cleanBitmap_iff r).mp clean i h.2, h.2⟩
    · exact fun h => ⟨by omega, h.2⟩
  rw [← hs, Finset.card_filter]
  exact count_words r 32 le_rfl

/-- The two u64 counters, modeled with explicit modular addition. -/
def scan (r : Input) (n : ℕ) : ℕ × ℕ :=
  (List.range n).foldl (fun (s, t) i =>
    ((s + if selected r i then (r.stake i).val else 0) % 2^64,
     (t + (r.stake i).val) % 2^64)) (0,0)

/-- Every prefix of a well-sized roster fits in u64, including zero-stake
    entries before they are rejected. The selected stake is a subset sum. -/
theorem scan_exact (r : Input) (n : ℕ) (hn : n ≤ 1024) :
    (scan r n).1 = (∑ i ∈ Finset.range n, if selected r i then (r.stake i).val else 0) ∧
    (scan r n).2 = (∑ i ∈ Finset.range n, (r.stake i).val) ∧
    (scan r n).1 ≤ (scan r n).2 ∧ (scan r n).2 ≤ n * FatPointer.maxStake := by
  induction n with
  | zero => simp [scan]
  | succ k ih =>
    obtain ⟨hs, ht, le, bound⟩ := ih (by omega)
    have step : scan r (k+1) =
        (((scan r k).1 + if selected r k then (r.stake k).val else 0) % 2^64,
         ((scan r k).2 + (r.stake k).val) % 2^64) := by
      simp only [scan, List.range_succ, List.foldl_append, List.foldl_cons, List.foldl_nil]
    have h : (r.stake k).val < 2^32 := (r.stake k).isLt
    unfold FatPointer.maxStake at *
    rw [step, Finset.sum_range_succ, Finset.sum_range_succ, ← hs, ← ht]
    simp only
    have sub : (if selected r k then (r.stake k).val else 0) ≤ (r.stake k).val := by
      split <;> omega
    rw [Nat.mod_eq_of_lt (show (scan r k).1 + (if selected r k then (r.stake k).val else 0) < 2^64 from by omega),
        Nat.mod_eq_of_lt (show (scan r k).2 + (r.stake k).val < 2^64 from by omega)]
    omega

theorem scan_full (r : Input) (cap : r.seats ≤ 1024) :
    (scan r r.seats).1 = signed r ∧ (scan r r.seats).2 = total r := by
  obtain ⟨hs, ht, _⟩ := scan_exact r _ cap
  rw [signed, signers, Finset.sum_filter]
  exact ⟨hs, ht⟩

theorem no_overflow (r : Input) (cap : r.seats ≤ 1024) :
    signed r ≤ total r ∧ total r ≤ 1024 * FatPointer.maxStake ∧
    2 * total r < 2^64 ∧ 3 * signed r < 2^64 := by
  obtain ⟨_, _, le, bound⟩ := scan_exact r _ cap
  obtain ⟨hs, ht⟩ := scan_full r cap
  rw [hs, ht] at le
  rw [ht] at bound
  have hb := bound.trans (Nat.mul_le_mul_right _ cap)
  obtain ⟨a,b,c⟩ := FatPointer.products_fit le hb
  exact ⟨le, hb, a.trans c, b.trans c⟩

/-- Executable checks on decoded public data and roster rows. The model
    starts after checking the prefix contains the stated number of rows.
    The separate signature relation must hold for every selected row. -/
def check (r : Input) : Bool :=
  decide (0 < r.seats ∧ r.seats ≤ 1024) && cleanBitmap r &&
  r.precommit && decide (r.height ≠ 0) && decide (count r ≠ 0) &&
  ((List.range r.seats).all fun i => decide ((r.stake i).val ≠ 0)) &&
  decide (((List.range r.seats).map r.key).Nodup) &&
  FatPointer.quorum (scan r r.seats).1 (scan r r.seats).2

/-- Independent specification over the finite set of selected indices.
    A strict quorum alone implies that at least one signer was selected. -/
structure Valid (r : Input) : Prop where
  positive : 0 < r.seats
  cap : r.seats ≤ 1024
  precommit : r.precommit = true
  nonGenesis : 0 < r.height
  inRange : ∀ i, selected r i = true → i < r.seats
  stakePos : ∀ i < r.seats, 0 < (r.stake i).val
  unique : ∀ i < r.seats, ∀ j < r.seats, r.key i = r.key j → i = j
  strict : 2 * total r < 3 * signed r

theorem Valid.nonempty {r : Input} (h : Valid r) : (signers r).Nonempty := by
  by_contra he
  have empty := Finset.not_nonempty_iff_eq_empty.mp he
  have zero : signed r = 0 := by simp [signed, empty]
  have := h.strict
  omega

theorem Valid.signerKeys {r : Input} (h : Valid r) :
    ∀ i ∈ signers r, ∀ j ∈ signers r, r.key i = r.key j → i = j := by
  intro i hi j hj
  exact h.unique i (Finset.mem_range.mp (Finset.mem_filter.mp hi).1)
    j (Finset.mem_range.mp (Finset.mem_filter.mp hj).1)

private theorem keyCheck (r : Input) :
    ((List.range r.seats).map r.key).Nodup ↔
    ∀ i < r.seats, ∀ j < r.seats, r.key i = r.key j → i = j := by
  rw [List.nodup_map_iff_inj_on List.nodup_range]
  simp only [List.mem_range]

theorem check_iff (r : Input) : check r = true ↔ Valid r := by
  simp only [check, Bool.and_eq_true, decide_eq_true_eq, List.all_eq_true,
    List.mem_range, keyCheck, FatPointer.quorum]
  constructor
  · rintro ⟨⟨⟨⟨⟨⟨⟨⟨pos, cap⟩, clean⟩, vote⟩, height⟩, _⟩, stakes⟩, keys⟩, _, q⟩
    obtain ⟨hs, ht⟩ := scan_full r cap
    rw [hs, ht] at q
    exact ⟨pos, cap, vote, Nat.pos_of_ne_zero height, (cleanBitmap_iff r).mp clean,
      fun i hi => Nat.pos_of_ne_zero (stakes i hi), keys, q⟩
  · intro h
    have clean := (cleanBitmap_iff r).mpr h.inRange
    have cnt := Finset.card_pos.mpr h.nonempty
    rw [← count_eq r clean h.cap] at cnt
    obtain ⟨hs, ht⟩ := scan_full r h.cap
    rw [hs, ht]
    exact ⟨⟨⟨⟨⟨⟨⟨⟨h.positive, h.cap⟩, clean⟩, h.precommit⟩, Nat.ne_of_gt h.nonGenesis⟩,
      Nat.ne_of_gt cnt⟩, fun i hi => Nat.ne_of_gt (h.stakePos i hi)⟩, h.unique⟩,
      (no_overflow r h.cap).1, h.strict⟩

/-- Counting the set bits counts exactly as many distinct signer keys. -/
theorem count_keys {r : Input} (ok : check r) :
    count r = ((signers r).image r.key).card := by
  have h := (check_iff r).mp ok
  rw [count_eq r ((cleanBitmap_iff r).mpr h.inRange) h.cap]
  exact (Finset.card_image_of_injOn (fun i hi j hj => h.signerKeys i hi j hj)).symm

/-- The 52-byte roster entries and 80-byte per-signer hints fit in the
    expected public prefix even for a fully signed 1,024-seat roster. -/
theorem prefix_bound {r : Input} (clean : cleanBitmap r) (cap : r.seats ≤ 1024) :
    52*r.seats + 80*count r ≤ 135168 := by
  have card := Finset.card_le_card (Finset.filter_subset (selected r ·) (Finset.range r.seats))
  rw [Finset.card_range] at card
  rw [count_eq r clean cap, signers]
  omega

/-- Integer comparator, including rejection of exactly two thirds. -/
theorem strict_boundary (r : Input) (cap : r.seats ≤ 1024) :
    FatPointer.quorum (scan r r.seats).1 (scan r r.seats).2 ↔
      2 * total r / 3 + 1 ≤ signed r := by
  obtain ⟨hs, ht⟩ := scan_full r cap
  rw [hs, ht, FatPointer.quorum_iff, and_iff_right (no_overflow r cap).1]

open Clean in
/-- The scan satisfies the assumptions of the existing Clean comparator.
    Its specification equals the acceptance threshold on the finite sets. -/
theorem clean_quorum {p : ℕ} [Fact p.Prime] [Fact (p > 2)] (hp : 2^45 < p)
    (r : Input) (cap : r.seats ≤ 1024) :
    let input : F p × F p := (↑(scan r r.seats).1, ↑(scan r r.seats).2)
    (FatPointer.quorumCircuit hp).Assumptions input ∧
    ((FatPointer.quorumCircuit hp).Spec input 1 ↔ 2 * total r < 3 * signed r) := by
  obtain ⟨hs, ht⟩ := scan_full r cap
  obtain ⟨le, bound, _⟩ := no_overflow r cap
  have tp : total r < p := by unfold FatPointer.maxStake at bound; omega
  have sp : signed r < p := le.trans_lt tp
  rw [hs, ht]
  simp only [FatPointer.quorumCircuit, ZMod.val_natCast_of_lt tp, ZMod.val_natCast_of_lt sp,
    FatPointer.quorum, decide_eq_true_eq, le, bound, true_and]
  split <;> simp_all

/-- The only assumption needed about commitment binding here is that the
    actual decoded ordered rosters are identical. Inputs may encode different
    votes, signers, and arbitrary unused array entries. -/
structure SameRoster (a b : Input) : Prop where
  size : a.seats = b.seats
  keys : ∀ i < a.seats, a.key i = b.key i
  stakes : ∀ i < a.seats, a.stake i = b.stake i

/-- Any two accepted certificates on one roster share strictly more than
    one third of its stake, regardless of the distributions of weights. -/
theorem overlap {a b : Input} (ha : check a) (hb : check b) (same : SameRoster a b) :
    total a < 3 * (∑ i ∈ signers a ∩ signers b, (a.stake i).val) := by
  have hta : total b = total a := by
    unfold total
    rw [← same.size]
    exact Finset.sum_congr rfl fun i hi => congrArg Fin.val (same.stakes i (Finset.mem_range.mp hi)).symm
  have hsb : signed b = ∑ i ∈ signers b, (a.stake i).val := by
    apply Finset.sum_congr rfl
    intro i hi
    have h : i < b.seats := Finset.mem_range.mp (Finset.mem_filter.mp hi).1
    exact congrArg Fin.val (same.stakes i (same.size.symm ▸ h)).symm
  have union : signers a ∪ signers b ⊆ Finset.range a.seats := by
    intro i hi
    rcases Finset.mem_union.mp hi with h | h
    · exact (Finset.mem_filter.mp h).1
    · rw [same.size]; exact (Finset.mem_filter.mp h).1
  have bound : (∑ i ∈ signers a ∪ signers b, (a.stake i).val) ≤ total a :=
    Finset.sum_le_sum_of_subset union
  have eq := Finset.sum_union_inter (s₁ := signers a) (s₂ := signers b)
    (f := fun i => (a.stake i).val)
  have qa := ((check_iff a).mp ha).strict
  have qb := ((check_iff b).mp hb).strict
  rw [hta, hsb] at qb
  unfold signed at qa
  omega

/-- If at most one third of the roster stake is faulty, two accepted
    certificates name a common nonfaulty key. A consensus argument must
    separately ensure signatures are genuine and honest validators follow
    the non-equivocation rule for the votes in question. -/
theorem honest_overlap {a b : Input} (ha : check a) (hb : check b)
    (same : SameRoster a b) (faulty : Finset ℕ)
    (faultBound : 3 * (∑ i ∈ faulty, (a.stake i).val) ≤ total a) :
    ∃ i, i ∈ signers a ∧ i ∈ signers b ∧ i ∉ faulty ∧ a.key i = b.key i := by
  by_contra none
  have sub : signers a ∩ signers b ⊆ faulty := by
    intro i hi
    obtain ⟨ia, ib⟩ := Finset.mem_inter.mp hi
    by_contra honest
    have lt : i < a.seats := Finset.mem_range.mp (Finset.mem_filter.mp ia).1
    exact none ⟨i, ia, ib, honest, same.keys i lt⟩
  have bound : (∑ i ∈ signers a ∩ signers b, (a.stake i).val) ≤
      ∑ i ∈ faulty, (a.stake i).val := Finset.sum_le_sum_of_subset sub
  have := overlap ha hb same
  omega

end FlatRoster
