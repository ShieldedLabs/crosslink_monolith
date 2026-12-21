import Quorum.Step

/-! The mathematical facts the quorum and step circuits rest on, with their proofs.

The eleven statements were fixed before they were proven, and none changed to fit a proof. The
proofs use no axiom beyond Lean's standard three and no `native_decide`; the facts about the
chip's `choose` are decided by the kernel evaluating it (`decide +kernel`). The `example`s are
decided instances that pin a statement's shape.

None of these theorems is about the compiled chips. Epoch's Lean framework gives a `BuildM`
program no semantics: a chip is tied to a specification by a checker over its matrices, run when
the circuit is certified (`Proofs/Recovery/Check.lean` upstream). That work is not attempted here,
so the link from these facts to `unrankChip`, `quorum` and `stepChip` rests on the tests in
`tests/quorum.rs`. -/

namespace Crosslink.Quorum.Theorems

/-! ## The digit encoding (`Unrank.lean`)

The chip sums `choose p (m + 1)` over the chains that take a digit, `p` counting the positions
still unassigned before the chain and `m` the picks before it. That sum is the rank of the picked
positions in the combinatorial number system. The chip is sound because the rank determines the
positions. -/

/-- Binomial coefficients by Pascal's rule. -/
def binom : Nat → Nat → Nat
  | _, 0 => 1
  | 0, _ + 1 => 0
  | n + 1, k + 1 => binom n k + binom n (k + 1)

/-- The rank of positions `p₀, p₁, ...`, the first counted as pick number `j`. -/
def rankFrom (j : Nat) : List Nat → Nat
  | [] => 0
  | p :: ps => binom p (j + 1) + rankFrom (j + 1) ps

/-- The rank of increasing positions `p₀ < p₁ < ...`: the sum of `binom pⱼ (j + 1)`. -/
def rank (ps : List Nat) : Nat := rankFrom 0 ps

example : rank [0, 1, 2] = 0 := by decide
example : rank [1, 3, 4] = 8 := by decide
example : rank [2, 3, 4] = 9 ∧ binom 5 3 = 10 := by decide

theorem binom_zero_right (n : Nat) : binom n 0 = 1 := by
  cases n <;> rfl

theorem binom_succ_succ (n k : Nat) : binom (n + 1) (k + 1) = binom n k + binom n (k + 1) := rfl

theorem binom_le_succ (n k : Nat) : binom n k ≤ binom (n + 1) k := by
  cases k with
  | zero => simp [binom_zero_right]
  | succ k => rw [binom_succ_succ]; omega

theorem binom_mono {m n : Nat} (k : Nat) (h : m ≤ n) : binom m k ≤ binom n k := by
  induction h with
  | refl => exact Nat.le_refl _
  | step _ ih => exact Nat.le_trans ih (binom_le_succ _ _)

/-- Induction that grows a list at its end, where the largest of increasing positions sits. -/
theorem concat_induction {α : Type} {P : List α → Prop} (nil : P [])
    (snoc : ∀ l a, P l → P (l ++ [a])) (l : List α) : P l := by
  rw [← List.reverse_reverse l]
  induction l.reverse with
  | nil => exact nil
  | cons a t ih => rw [List.reverse_cons]; exact snoc _ a ih

theorem rankFrom_append (j : Nat) (qs : List Nat) (p : Nat) :
    rankFrom j (qs ++ [p]) = rankFrom j qs + binom p (j + qs.length + 1) := by
  induction qs generalizing j with
  | nil => simp [rankFrom]
  | cons q qs ih =>
    simp only [List.cons_append, rankFrom, ih, List.length_cons]
    have e : j + 1 + qs.length + 1 = j + (qs.length + 1) + 1 := by omega
    rw [e]; omega

theorem rank_append (qs : List Nat) (p : Nat) :
    rank (qs ++ [p]) = rank qs + binom p (qs.length + 1) := by
  simp [rank, rankFrom_append]

theorem pairwise_concat {qs : List Nat} {p : Nat} :
    (qs ++ [p]).Pairwise (· < ·) ↔ qs.Pairwise (· < ·) ∧ ∀ q ∈ qs, q < p := by
  simp [List.pairwise_append]

/-- The rank of `k` increasing positions below `n` is below `binom n k`. -/
theorem rank_lt (n : Nat) (ps : List Nat) (hp : ps.Pairwise (· < ·)) (hn : ∀ p ∈ ps, p < n) :
    rank ps < binom n ps.length := by
  induction ps using concat_induction generalizing n with
  | nil => simp [rank, rankFrom, binom_zero_right]
  | snoc qs p ih =>
    rw [pairwise_concat] at hp
    have hpn : p < n := hn p (by simp)
    have h1 := ih p hp.1 hp.2
    have h2 := binom_mono (qs.length + 1) (Nat.succ_le_of_lt hpn)
    rw [binom_succ_succ] at h2
    rw [rank_append, List.length_append, List.length_singleton]
    omega

/-- Increasing positions of one length with one rank are the same positions. -/
theorem rank_injective (ps qs : List Nat) (hp : ps.Pairwise (· < ·)) (hq : qs.Pairwise (· < ·))
    (hlen : ps.length = qs.length) (h : rank ps = rank qs) : ps = qs := by
  induction ps using concat_induction generalizing qs with
  | nil =>
    cases qs with
    | nil => rfl
    | cons _ _ => simp at hlen
  | snoc ps p ih =>
    rcases List.eq_nil_or_concat qs with rfl | ⟨qs, q, rfl⟩
    · simp at hlen
    · simp only [List.concat_eq_append] at *
      rw [pairwise_concat] at hp hq
      simp only [List.length_append, List.length_singleton, Nat.add_right_cancel_iff] at hlen
      rw [rank_append, rank_append, hlen] at h
      have lp := rank_lt p ps hp.1 hp.2
      have lq := rank_lt q qs hq.1 hq.2
      rw [hlen] at lp
      rcases Nat.lt_trichotomy p q with hlt | rfl | hgt
      · have m := binom_mono (qs.length + 1) (Nat.succ_le_of_lt hlt)
        rw [binom_succ_succ] at m
        omega
      · rw [ih qs hp.1 hq.1 hlen (by omega)]
      · have m := binom_mono (qs.length + 1) (Nat.succ_le_of_lt hgt)
        rw [binom_succ_succ] at m
        omega

/-- Every value below `binom n k` is the rank of `k` increasing positions below `n`: unranking is
total, so a prover has digits for any digest slice the chip accepts. -/
theorem rank_surjective (n k r : Nat) (hr : r < binom n k) :
    ∃ ps : List Nat, ps.Pairwise (· < ·) ∧ ps.length = k ∧ (∀ p ∈ ps, p < n) ∧ rank ps = r := by
  induction n generalizing k r with
  | zero =>
    cases k with
    | zero =>
      rw [binom_zero_right] at hr
      exact ⟨[], List.Pairwise.nil, rfl, by simp, by simp [rank, rankFrom]; omega⟩
    | succ k => simp [binom] at hr
  | succ n ih =>
    cases k with
    | zero =>
      rw [binom_zero_right] at hr
      exact ⟨[], List.Pairwise.nil, rfl, by simp, by simp [rank, rankFrom]; omega⟩
    | succ k =>
      rw [binom_succ_succ] at hr
      by_cases h : r < binom n (k + 1)
      · obtain ⟨ps, h1, h2, h3, h4⟩ := ih (k + 1) r h
        exact ⟨ps, h1, h2, fun p hp => Nat.lt_succ_of_lt (h3 p hp), h4⟩
      · obtain ⟨ps, h1, h2, h3, h4⟩ := ih k (r - binom n (k + 1)) (by omega)
        refine ⟨ps ++ [n], pairwise_concat.mpr ⟨h1, h3⟩, by simp [h2], ?_, ?_⟩
        · intro p hp
          simp only [List.mem_append, List.mem_singleton] at hp
          rcases hp with hp | rfl
          · exact Nat.lt_succ_of_lt (h3 p hp)
          · exact Nat.lt_succ_self _
        · rw [rank_append, h2, h4]; omega

/-- Pascal's rule for the chip's `choose` over the range the chip uses, by evaluation. -/
theorem choose_pascal :
    ∀ p < 64, ∀ m < 23, choose (p + 1) (m + 1) = choose p m + choose p (m + 1) := by
  decide +kernel

theorem choose_zero_right : ∀ p < 65, choose p 0 = 1 := by
  decide +kernel

theorem choose_zero_succ : ∀ m < 23, choose 0 (m + 1) = 0 := by
  decide +kernel

/-- The chip's `choose` is the binomial coefficient wherever the chip evaluates it. -/
theorem choose_eq_binom (p m : Nat) (hp : p ≤ 64) (hm : m ≤ 23) : choose p m = binom p m := by
  induction p generalizing m with
  | zero =>
    cases m with
    | zero => rw [choose_zero_right 0 (by omega), binom_zero_right]
    | succ m => rw [choose_zero_succ m (by omega)]; rfl
  | succ p ih =>
    cases m with
    | zero => rw [choose_zero_right (p + 1) (by omega), binom_zero_right]
    | succ m =>
      rw [choose_pascal p (by omega) m (by omega), binom_succ_succ,
        ih m (by omega) (by omega), ih (m + 1) (by omega) hm]

/-- Each slice of the digest is narrower than its bucket's count of arrangements, as the
`assert!` in `unrankChip` checks for `choose`: every slice value is a rank. -/
theorem slices_fit :
    2 ^ 57 ≤ binom 64 23 ∧ 2 ^ 35 ≤ binom 41 14 ∧ 2 ^ 24 ≤ binom 27 12 ∧ 2 ^ 12 ≤ binom 15 9 := by
  rw [← choose_eq_binom 64 23 (by omega) (by omega), ← choose_eq_binom 41 14 (by omega) (by omega),
    ← choose_eq_binom 27 12 (by omega) (by omega), ← choose_eq_binom 15 9 (by omega) (by omega)]
  decide +kernel

/-! ## Thermometer digits (`Unrank.lean`, `Seat.lean`)

A digit 0 to 4 is four bits, bit `k` (from 1) meaning "the digit is at least `k`". The chip
states `t₂ → t₁`, `t₃ → t₂`, `t₄ → t₃`. A chain's step `s` (0 to 3) hashes when bit `4 - s` is
set, so a chain of digit `d` hashes its last `d` steps, as BLINCS verification does. -/

theorem thermometer_digit (t1 t2 t3 t4 : Bool) (h2 : t2 = true → t1 = true)
    (h3 : t3 = true → t2 = true) (h4 : t4 = true → t3 = true) :
    let d := t1.toNat + t2.toNat + t3.toNat + t4.toNat
    t1 = decide (1 ≤ d) ∧ t2 = decide (2 ≤ d) ∧ t3 = decide (3 ≤ d) ∧ t4 = decide (4 ≤ d) := by
  cases t1 <;> cases t2 <;> cases t3 <;> cases t4 <;> simp_all

/-! ## The stake comparison (`Certificate.lean`, `quorum`)

The circuit adds four 64-bit stakes at 68 bits, twice: all seats (`total`) and the counted seats
(`counted`). It forms `tripled = counted + (counted << 1)` and asks `subNoBorrow` for a 68-bit
`diff` with `diff + ((total << 1) | 1) = tripled` at 69 bits. -/

/-- The equation `subNoBorrow` states, over the adders' outputs. -/
def NoBorrow (s0 s1 s2 s3 c0 c1 c2 c3 : BitVec 64) (diff : BitVec 68) : Prop :=
  let total : BitVec 68 := (s0.setWidth 68 + s1.setWidth 68) + (s2.setWidth 68 + s3.setWidth 68)
  let counted : BitVec 68 := (c0.setWidth 68 + c1.setWidth 68) + (c2.setWidth 68 + c3.setWidth 68)
  let tripled : BitVec 68 := counted + (counted <<< 1)
  diff.setWidth 69 + ((total <<< 1) ||| 1#68).setWidth 69 = tripled.setWidth 69

/-- Setting the low bit of a doubled number adds one: the `| 1` the circuit uses is an add. -/
theorem shl_or_one {w : Nat} (x : BitVec w) : (x <<< 1 ||| 1#w) = x <<< 1 + 1#w := by
  rw [BitVec.add_eq_or_of_and_eq_zero]
  ext i hi
  simp only [BitVec.getElem_and, BitVec.getElem_shiftLeft, BitVec.getElem_one,
    BitVec.getElem_zero]
  by_cases e : i = 0 <;> simp [e]

/-- The adder tree of four 64-bit stakes at 68 bits does not wrap. -/
theorem sum4 (a b c d : BitVec 64) :
    ((a.setWidth 68 + b.setWidth 68) + (c.setWidth 68 + d.setWidth 68)).toNat =
      a.toNat + b.toNat + c.toNat + d.toNat := by
  simp only [BitVec.toNat_add, BitVec.toNat_setWidth, Nat.reducePow]
  have := a.isLt; have := b.isLt; have := c.isLt; have := d.isLt
  simp only [Nat.reducePow] at *
  omega

/-- `NoBorrow` over the natural numbers: none of its widths wraps. -/
theorem noBorrow_iff (s0 s1 s2 s3 c0 c1 c2 c3 : BitVec 64) (diff : BitVec 68) :
    NoBorrow s0 s1 s2 s3 c0 c1 c2 c3 diff ↔
      diff.toNat + (2 * (s0.toNat + s1.toNat + s2.toNat + s3.toNat) + 1) =
        3 * (c0.toNat + c1.toNat + c2.toNat + c3.toNat) := by
  unfold NoBorrow
  simp only [shl_or_one]
  rw [← BitVec.toNat_inj]
  generalize hT : (s0.setWidth 68 + s1.setWidth 68) + (s2.setWidth 68 + s3.setWidth 68) = T
  generalize hC : (c0.setWidth 68 + c1.setWidth 68) + (c2.setWidth 68 + c3.setWidth 68) = C
  have eT := congrArg BitVec.toNat hT
  have eC := congrArg BitVec.toNat hC
  rw [sum4] at eT eC
  have := s0.isLt; have := s1.isLt; have := s2.isLt; have := s3.isLt
  have := c0.isLt; have := c1.isLt; have := c2.isLt; have := c3.isLt
  have := diff.isLt
  simp only [Nat.reducePow] at *
  simp (disch := omega) only [BitVec.toNat_add, BitVec.toNat_setWidth, BitVec.toNat_shiftLeft,
    BitVec.toNat_ofNat, Nat.shiftLeft_eq, Nat.reducePow, Nat.mod_eq_of_lt]
  omega

/-- Soundness: the equation forces a quorum over the natural numbers, with no wrap at any width. -/
theorem quorum_sound (s0 s1 s2 s3 c0 c1 c2 c3 : BitVec 64) (diff : BitVec 68)
    (h : NoBorrow s0 s1 s2 s3 c0 c1 c2 c3 diff) :
    2 * (s0.toNat + s1.toNat + s2.toNat + s3.toNat) <
      3 * (c0.toNat + c1.toNat + c2.toNat + c3.toNat) := by
  rw [noBorrow_iff] at h
  omega

/-- Completeness: every quorum has its `diff`. -/
theorem quorum_complete (s0 s1 s2 s3 c0 c1 c2 c3 : BitVec 64)
    (h : 2 * (s0.toNat + s1.toNat + s2.toNat + s3.toNat) <
      3 * (c0.toNat + c1.toNat + c2.toNat + c3.toNat)) :
    ∃ diff : BitVec 68, NoBorrow s0 s1 s2 s3 c0 c1 c2 c3 diff := by
  refine ⟨BitVec.ofNat 68 (3 * (c0.toNat + c1.toNat + c2.toNat + c3.toNat) -
    (2 * (s0.toNat + s1.toNat + s2.toNat + s3.toNat) + 1)), ?_⟩
  rw [noBorrow_iff, BitVec.toNat_ofNat]
  have := c0.isLt; have := c1.isLt; have := c2.isLt; have := c3.isLt
  simp only [Nat.reducePow] at *
  omega

/-! ## The certificate tree (`Step.lean`)

`node` is the hash of two nodes. A tree of height `h` over leaves `t` puts leaf `i` at index `i`;
bit `k` of an index says whether the path's node at level `k` is a right child. -/

section Tree
variable {α : Type} (node : α → α → α)

/-- The root of the complete tree of height `h` over the leaves `t 0, t 1, ...`. -/
def treeRoot : Nat → (Nat → α) → α
  | 0, t => t 0
  | h + 1, t => node (treeRoot h t) (treeRoot h fun i => t (2 ^ h + i))

/-- The root a path gives, as `stepChip` computes it: siblings bottom first, the sibling on the
left when the index bit is set. -/
def pathRoot (leaf : α) (index : Nat) : List α → α
  | [] => leaf
  | sib :: rest =>
    pathRoot (if index % 2 = 1 then node sib leaf else node leaf sib) (index / 2) rest

/-- The siblings of leaf `index` in the tree of height `h` over `t`, bottom first. -/
def siblings : Nat → (Nat → α) → Nat → List α
  | 0, _, _ => []
  | h + 1, t, index =>
    if index < 2 ^ h then siblings h t index ++ [treeRoot node h fun i => t (2 ^ h + i)]
    else siblings h (fun i => t (2 ^ h + i)) (index - 2 ^ h) ++ [treeRoot node h t]

/-- The same leaves with `x` at `index`. -/
def setLeaf (t : Nat → α) (index : Nat) (x : α) : Nat → α := fun i => if i = index then x else t i

/-- The last sibling of a path is applied last, on the index bit of its level. -/
theorem pathRoot_append (leaf : α) (index : Nat) (l : List α) (s : α) :
    pathRoot node leaf index (l ++ [s]) =
      if index / 2 ^ l.length % 2 = 1 then node s (pathRoot node leaf index l)
      else node (pathRoot node leaf index l) s := by
  induction l generalizing leaf index with
  | nil => simp [pathRoot]
  | cons a l ih =>
    have e : index / 2 / 2 ^ l.length = index / 2 ^ (l.length + 1) := by
      rw [Nat.div_div_eq_div_mul, Nat.pow_succ, Nat.mul_comm]
    simp only [List.cons_append, pathRoot, ih, List.length_cons, e]

/-- A path of `n` siblings reads only the low `n` bits of its index. -/
theorem pathRoot_mod (leaf : α) (l : List α) (index : Nat) :
    pathRoot node leaf index l = pathRoot node leaf (index % 2 ^ l.length) l := by
  induction l generalizing leaf index with
  | nil => rfl
  | cons a l ih =>
    have e1 : index % 2 ^ (l.length + 1) % 2 = index % 2 := by
      rw [Nat.pow_succ', Nat.mod_mul_right_mod]
    have e2 : index % 2 ^ (l.length + 1) / 2 % 2 ^ l.length = index / 2 % 2 ^ l.length := by
      rw [Nat.pow_succ', Nat.mod_mul_right_div_self, Nat.mod_mod]
    simp only [pathRoot, List.length_cons]
    rw [ih, ih (index := index % 2 ^ (l.length + 1) / 2)]
    simp only [e1, e2]

theorem pathRoot_shift {h index : Nat} (leaf : α) (l : List α) (hl : l.length = h)
    (hle : 2 ^ h ≤ index) :
    pathRoot node leaf index l = pathRoot node leaf (index - 2 ^ h) l := by
  rw [pathRoot_mod node leaf l index, pathRoot_mod node leaf l (index - 2 ^ h), hl,
    Nat.mod_eq_sub_mod hle]

theorem top_bit_low {h index : Nat} (hi : index < 2 ^ h) : index / 2 ^ h % 2 = 0 := by
  rw [Nat.div_eq_of_lt hi]

theorem top_bit_high {h index : Nat} (hle : 2 ^ h ≤ index) (hi : index < 2 ^ h * 2) :
    index / 2 ^ h % 2 = 1 := by
  rw [Nat.div_eq_sub_div (Nat.two_pow_pos h) hle, Nat.div_eq_of_lt (by omega)]

theorem siblings_length (h : Nat) (t : Nat → α) (index : Nat) :
    (siblings node h t index).length = h := by
  induction h generalizing t index with
  | zero => rfl
  | succ h ih =>
    simp only [siblings]
    split <;> simp [ih]

theorem treeRoot_congr (h : Nat) (t t' : Nat → α) (e : ∀ i < 2 ^ h, t i = t' i) :
    treeRoot node h t = treeRoot node h t' := by
  induction h generalizing t t' with
  | zero => exact e 0 (by simp)
  | succ h ih =>
    simp only [treeRoot]
    rw [Nat.pow_succ] at e
    rw [ih t t' (fun i hi => e i (by omega)),
      ih (fun i => t (2 ^ h + i)) (fun i => t' (2 ^ h + i)) (fun i hi => e _ (by omega))]

/-- Completeness of a step: with the true siblings, any leaf value at `index` leads to the root
of the tree that holds it there. With `x = t index` this is the root before the step. -/
theorem path_root_set (h : Nat) (t : Nat → α) (index : Nat) (x : α) (hi : index < 2 ^ h) :
    pathRoot node x index (siblings node h t index) = treeRoot node h (setLeaf t index x) := by
  induction h generalizing t index with
  | zero =>
    have e : index = 0 := by simp at hi; omega
    subst e
    simp [siblings, pathRoot, treeRoot, setLeaf]
  | succ h ih =>
    rw [Nat.pow_succ] at hi
    simp only [siblings, treeRoot]
    by_cases hlt : index < 2 ^ h
    · rw [ite_eq_left hlt, pathRoot_append, siblings_length, top_bit_low hlt, ite_eq_right (by decide),
        ih t index hlt]
      congr 1
      apply treeRoot_congr
      intro i _
      simp only [setLeaf]
      rw [ite_eq_right (by omega)]
    · have hle : 2 ^ h ≤ index := by omega
      rw [ite_eq_right hlt, pathRoot_append, siblings_length, top_bit_high hle hi, ite_eq_left rfl,
        pathRoot_shift node x _ (siblings_length node h _ _) hle, ih _ _ (by omega)]
      congr 1
      · apply treeRoot_congr
        intro i hi'
        simp only [setLeaf]
        rw [ite_eq_right (by omega)]
      · congr 1
        funext i
        simp only [setLeaf]
        split <;> split <;> first | rfl | (exfalso; omega)

/-- A path that opens to a tree's root is that tree's path, when `node` has no collisions. -/
theorem path_root_binding (inj : ∀ a b c d, node a b = node c d → a = c ∧ b = d)
    (h : Nat) (t : Nat → α) (index : Nat) (leaf : α) (sibs : List α)
    (hlen : sibs.length = h) (hi : index < 2 ^ h)
    (open_ : pathRoot node leaf index sibs = treeRoot node h t) :
    leaf = t index ∧ sibs = siblings node h t index := by
  induction h generalizing t index leaf sibs with
  | zero =>
    have e : index = 0 := by simp at hi; omega
    subst e
    cases sibs with
    | nil =>
      simp only [pathRoot, treeRoot] at open_
      exact ⟨open_, rfl⟩
    | cons _ _ => simp at hlen
  | succ h ih =>
    rcases List.eq_nil_or_concat sibs with rfl | ⟨sibs, s, rfl⟩
    · simp at hlen
    · simp only [List.concat_eq_append] at open_ hlen ⊢
      simp only [List.length_append, List.length_singleton, Nat.add_right_cancel_iff] at hlen
      rw [pathRoot_append, hlen] at open_
      simp only [treeRoot] at open_
      rw [Nat.pow_succ] at hi
      by_cases hlt : index < 2 ^ h
      · rw [top_bit_low hlt, ite_eq_right (by decide)] at open_
        obtain ⟨e1, e2⟩ := inj _ _ _ _ open_
        obtain ⟨l1, l2⟩ := ih t index leaf sibs hlen hlt e1
        refine ⟨l1, ?_⟩
        simp only [siblings, ite_eq_left hlt, l2, e2]
      · have hle : 2 ^ h ≤ index := by omega
        rw [top_bit_high hle hi, ite_eq_left rfl] at open_
        obtain ⟨e1, e2⟩ := inj _ _ _ _ open_
        rw [pathRoot_shift node leaf sibs hlen hle] at e2
        obtain ⟨l1, l2⟩ := ih (fun i => t (2 ^ h + i)) (index - 2 ^ h) leaf sibs hlen
          (by omega) e2
        have e3 : 2 ^ h + (index - 2 ^ h) = index := by omega
        rw [e3] at l1
        refine ⟨l1, ?_⟩
        simp only [siblings, ite_eq_right hlt, l2, e1]

/-- Statement (d) of the step circuit: when `node` has no collisions, siblings that lead from
`zero` at `index` to a tree's root show that leaf empty, and with `leaf` lead to the root of the
same tree with `leaf` written there and nothing else changed. -/
theorem append_sound (inj : ∀ a b c d, node a b = node c d → a = c ∧ b = d)
    (h : Nat) (t : Nat → α) (index : Nat) (zero leaf : α) (sibs : List α)
    (hlen : sibs.length = h) (hi : index < 2 ^ h)
    (before : pathRoot node zero index sibs = treeRoot node h t) :
    t index = zero ∧ pathRoot node leaf index sibs = treeRoot node h (setLeaf t index leaf) := by
  obtain ⟨e1, e2⟩ := path_root_binding node inj h t index zero sibs hlen hi before
  refine ⟨e1.symm, ?_⟩
  rw [e2]
  exact path_root_set node h t index leaf hi

end Tree

/-- A tree of height 3 over the leaves 1, 2, 4, 8, ..., with a pairing that has no collisions on
small numbers. Leaf 5 is rewritten. -/
example :
    let node := fun a b : Nat => (a + b) * (a + b + 1) / 2 + b
    let t := fun i : Nat => 2 ^ i
    pathRoot node (t 5) 5 (siblings node 3 t 5) = treeRoot node 3 t ∧
      pathRoot node 7 5 (siblings node 3 t 5) = treeRoot node 3 (setLeaf t 5 7) ∧
      pathRoot node 7 5 (siblings node 3 t 5) ≠ treeRoot node 3 t := by
  decide

end Crosslink.Quorum.Theorems
