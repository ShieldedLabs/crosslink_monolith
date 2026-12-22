/-!
# Which thread touches which word in one NTT pass

The host (`encode_in_place`, ntt.rs lines 75-99) derives the dispatch from the buffer
shape; the kernel (`ntt_body`, ntt.metal lines 56-58 and 83-94) derives a row group from
its threadgroup and thread index. The theorems: every active thread's words are inside the
buffer, no two active threads share a word, and every word belongs to an active thread.
-/

namespace MetalNtt

/-- What the host passes for one pass over `2^logD` rows of `n` words. -/
structure Shape where
  logD : Nat
  layer : Nat
  layers : Nat
  n : Nat

namespace Shape
variable (p : Shape)

/-- `s = 1 << (log_d - layer - layers)`: rows of one sub-slab. -/
def s := 2 ^ (p.logD - p.layer - p.layers)
/-- `items = s * num_ntts`, also the kernel's `stride`. -/
def items := p.s * p.n
/-- `tg_threads = items.min(256)`. -/
def tgThreads := min p.items 256
/-- `tgs_per_block = items.div_ceil(tg_threads)`. -/
def tgsPerBlock := (p.items + p.tgThreads - 1) / p.tgThreads
/-- `tgs_per_block << layer` threadgroups. -/
def grid := p.tgsPerBlock * 2 ^ p.layer
def radix := 2 ^ p.layers
/-- Words of the buffer. -/
def total := p.n * 2 ^ p.logD

/-- `block = tg / tgs_per_block`. -/
def block (tg : Nat) := tg / p.tgsPerBlock
/-- `part = tg - block * tgs_per_block`. -/
def part (tg : Nat) := tg - p.block tg * p.tgsPerBlock
/-- `item = part * tg_threads + tid`. -/
def item (tg tid : Nat) := p.part tg * p.tgThreads + tid
/-- The kernel returns before touching `data` unless this holds. -/
def Active (tg tid : Nat) : Prop := p.item tg tid < p.items
/-- `d + q * stride` with `d = data + block * (stride * RADIX) + j * num_ntts + lane`. -/
def word (tg tid q : Nat) : Nat :=
  p.block tg * (p.items * p.radix) + (p.item tg tid / p.n) * p.n + p.item tg tid % p.n + q * p.items

/-- The host's own conditions: a nonempty row and layers inside the transform. -/
structure Valid : Prop where
  lanes : 0 < p.n
  fits : p.layer + p.layers ≤ p.logD

end Shape

theorem pair_inj {m a r a' r' : Nat} (hr : r < m) (hr' : r' < m) (h : a * m + r = a' * m + r') :
    a = a' ∧ r = r' := by
  have pos : 0 < m := by omega
  have d (x y : Nat) (hy : y < m) : (x * m + y) / m = x := by
    rw [Nat.mul_comm, Nat.mul_add_div pos, Nat.div_eq_of_lt hy, Nat.add_zero]
  have e : a = a' := by rw [← d a r hr, ← d a' r' hr', h]
  subst e
  exact ⟨rfl, by omega⟩

variable {p : Shape}

theorem items_pos (v : p.Valid) : 0 < p.items :=
  Nat.mul_pos (Nat.two_pow_pos _) v.lanes

theorem threads_pos (v : p.Valid) : 0 < p.tgThreads := by
  have := items_pos v
  unfold Shape.tgThreads
  omega

/-- The threadgroups of a block hold all its items: `items <= tgs_per_block * tg_threads`. -/
theorem ceil_covers (v : p.Valid) :
    p.items ≤ p.tgsPerBlock * p.tgThreads ∧ p.tgsPerBlock * p.tgThreads < p.items + p.tgThreads := by
  have t := threads_pos v
  have h := Nat.div_add_mod (p.items + p.tgThreads - 1) p.tgThreads
  have m := Nat.mod_lt (p.items + p.tgThreads - 1) t
  have i := items_pos v
  unfold Shape.tgsPerBlock
  rw [Nat.mul_comm]
  omega

theorem per_block_pos (v : p.Valid) : 0 < p.tgsPerBlock := by
  have h := (ceil_covers v).1
  have i := items_pos v
  apply Nat.pos_of_ne_zero
  intro z
  rw [z, Nat.zero_mul] at h
  omega

theorem total_eq (v : p.Valid) : p.total = 2 ^ p.layer * (p.radix * p.items) := by
  have e : p.logD = p.layer + (p.layers + (p.logD - p.layer - p.layers)) := by
    have := v.fits; omega
  unfold Shape.total Shape.radix Shape.items Shape.s
  conv => lhs; rw [e, Nat.pow_add, Nat.pow_add]
  rw [Nat.mul_comm p.n, Nat.mul_assoc, Nat.mul_assoc]

theorem part_eq (tg : Nat) : p.part tg = tg % p.tgsPerBlock := by
  have := Nat.div_add_mod tg p.tgsPerBlock
  unfold Shape.part Shape.block
  rw [Nat.mul_comm]
  omega

theorem tg_eq (tg : Nat) : tg = p.block tg * p.tgsPerBlock + p.part tg := by
  have := Nat.div_add_mod tg p.tgsPerBlock
  rw [part_eq]
  unfold Shape.block
  rw [Nat.mul_comm]
  omega

theorem block_lt {tg : Nat} (h : tg < p.grid) : p.block tg < 2 ^ p.layer := by
  unfold Shape.block
  exact Nat.div_lt_of_lt_mul h

/-- The pointer arithmetic lands on row `block * radix + q` of stride `items`, offset `item`. -/
theorem word_eq (tg tid q : Nat) :
    p.word tg tid q = (p.block tg * p.radix + q) * p.items + p.item tg tid := by
  have := Nat.div_add_mod (p.item tg tid) p.n
  unfold Shape.word
  rw [Nat.add_mul, Nat.mul_comm p.items, Nat.mul_assoc, Nat.mul_comm (p.item tg tid / p.n)]
  omega

/-- Every word an active thread touches is in the buffer. -/
theorem word_lt (v : p.Valid) {tg tid q : Nat} (htg : tg < p.grid) (act : p.Active tg tid)
    (hq : q < p.radix) : p.word tg tid q < p.total := by
  rw [word_eq, total_eq v]
  have b := block_lt htg
  have rows : p.block tg * p.radix + q + 1 ≤ 2 ^ p.layer * p.radix := by
    have := Nat.mul_le_mul_right p.radix (show p.block tg + 1 ≤ 2 ^ p.layer from b)
    rw [Nat.add_mul, Nat.one_mul] at this
    omega
  have := Nat.mul_le_mul_right p.items rows
  rw [Nat.add_mul, Nat.one_mul, Nat.mul_assoc] at this
  unfold Shape.Active at act
  omega

/-- No two active threads touch the same word, and a thread's own words are distinct:
the in-place update has one reader and writer per word within a dispatch. -/
theorem word_inj {tg tid q tg' tid' q' : Nat}
    (ht : tid < p.tgThreads) (ht' : tid' < p.tgThreads)
    (act : p.Active tg tid) (act' : p.Active tg' tid')
    (hq : q < p.radix) (hq' : q' < p.radix)
    (same : p.word tg tid q = p.word tg' tid' q') :
    tg = tg' ∧ tid = tid' ∧ q = q' := by
  rw [word_eq, word_eq] at same
  obtain ⟨rows, item⟩ := pair_inj act act' same
  obtain ⟨blk, qq⟩ := pair_inj hq hq' rows
  unfold Shape.item at item
  obtain ⟨prt, tt⟩ := pair_inj ht ht' item
  refine ⟨?_, tt, qq⟩
  rw [tg_eq tg, tg_eq tg', blk, prt]

/-- Every word of the buffer is element `q` of some active thread's group. -/
theorem word_surj (v : p.Valid) {w : Nat} (hw : w < p.total) :
    ∃ tg tid q, tg < p.grid ∧ tid < p.tgThreads ∧ q < p.radix ∧ p.Active tg tid ∧
      p.word tg tid q = w := by
  have ip := items_pos v
  have tp := threads_pos v
  have pp := per_block_pos v
  have rp : 0 < p.radix := Nat.two_pow_pos _
  rw [total_eq v] at hw
  let it := w % p.items
  let row := w / p.items
  have hit : it < p.items := Nat.mod_lt w ip
  have hrow : row < 2 ^ p.layer * p.radix := by
    apply Nat.div_lt_of_lt_mul
    rw [Nat.mul_comm, Nat.mul_assoc]
    exact hw
  let b := row / p.radix
  let q := row % p.radix
  have hb : b < 2 ^ p.layer := Nat.div_lt_of_lt_mul (by rw [Nat.mul_comm]; exact hrow)
  let pt := it / p.tgThreads
  let tid := it % p.tgThreads
  have hpt : pt < p.tgsPerBlock := by
    apply Nat.div_lt_of_lt_mul
    have := (ceil_covers v).1
    rw [Nat.mul_comm]
    omega
  let tg := b * p.tgsPerBlock + pt
  have blk : p.block tg = b := by
    show (b * p.tgsPerBlock + pt) / p.tgsPerBlock = b
    rw [Nat.mul_comm, Nat.mul_add_div pp, Nat.div_eq_of_lt hpt, Nat.add_zero]
  have prt : p.part tg = pt := by
    show tg - p.block tg * p.tgsPerBlock = pt
    rw [blk]
    show b * p.tgsPerBlock + pt - b * p.tgsPerBlock = pt
    exact Nat.add_sub_cancel_left ..
  have itm : p.item tg tid = it := by
    show p.part tg * p.tgThreads + it % p.tgThreads = it
    rw [prt]
    have := Nat.div_add_mod it p.tgThreads
    show it / p.tgThreads * p.tgThreads + it % p.tgThreads = it
    rw [Nat.mul_comm]
    exact this
  refine ⟨tg, tid, q, ?_, Nat.mod_lt _ tp, Nat.mod_lt _ rp, ?_, ?_⟩
  · show b * p.tgsPerBlock + pt < p.tgsPerBlock * 2 ^ p.layer
    have := Nat.mul_le_mul_right p.tgsPerBlock (show b + 1 ≤ 2 ^ p.layer from hb)
    rw [Nat.add_mul, Nat.one_mul, Nat.mul_comm (2 ^ p.layer)] at this
    omega
  · show p.item tg tid < p.items
    rw [itm]; exact hit
  · rw [word_eq, blk, itm]
    have r := Nat.div_add_mod row p.radix
    have e : b * p.radix + q = row := by
      show row / p.radix * p.radix + row % p.radix = row
      rw [Nat.mul_comm]; exact r
    rw [e]
    have := Nat.div_add_mod w p.items
    show w / p.items * p.items + w % p.items = w
    rw [Nat.mul_comm]; exact this

/-- The 32-bit expressions of the kernel (`s * p.num_ntts`, `part * p.tg_threads + tid`,
`tg`) and the host's `as u32` parameters hold their mathematical values when the buffer
has fewer than `2^32` words and the pass has at least one layer. The host asserts only
`log_d <= 32`; the word bound is the caller's (a 32 GiB buffer). -/
theorem no_wrap (v : p.Valid) (one : 1 ≤ p.layers) (small : p.total < 2 ^ 32)
    {tg tid : Nat} (ht : tid < p.tgThreads) :
    p.n < 2 ^ 32 ∧ p.items < 2 ^ 32 ∧ p.tgsPerBlock < 2 ^ 32 ∧ p.grid < 2 ^ 32 ∧
      p.item tg tid < 2 ^ 32 := by
  have ip := items_pos v
  have pp := per_block_pos v
  obtain ⟨lo, hi⟩ := ceil_covers v
  have tle : p.tgThreads ≤ p.items := Nat.min_le_left _ _
  have two : 2 ≤ p.radix := by
    have := Nat.pow_le_pow_right (show 0 < 2 by omega) one
    unfold Shape.radix
    omega
  have lp : 0 < 2 ^ p.layer := Nat.two_pow_pos _
  have big : 2 * p.items ≤ p.total := by
    rw [total_eq v]
    have a := Nat.mul_le_mul_right p.items two
    have b := Nat.mul_le_mul_right (p.radix * p.items) (show 1 ≤ 2 ^ p.layer from lp)
    omega
  have nle : p.n ≤ p.items := by
    have := Nat.mul_le_mul_right p.n (show 1 ≤ p.s from Nat.two_pow_pos _)
    unfold Shape.items
    omega
  have tpble : p.tgsPerBlock ≤ p.items := by
    have m := Nat.mul_le_mul_left (p.tgsPerBlock - 1) (show 1 ≤ p.tgThreads from threads_pos v)
    rw [Nat.mul_one] at m
    have e : (p.tgsPerBlock - 1 + 1) * p.tgThreads = (p.tgsPerBlock - 1) * p.tgThreads + p.tgThreads := by
      rw [Nat.add_mul, Nat.one_mul]
    rw [Nat.sub_add_cancel pp] at e
    omega
  have gle : p.grid ≤ p.total := by
    rw [total_eq v]
    unfold Shape.grid
    have a := Nat.mul_le_mul_right (2 ^ p.layer) tpble
    have b := Nat.mul_le_mul_left (2 ^ p.layer) (show p.items ≤ p.radix * p.items by
      have := Nat.mul_le_mul_right p.items (show 1 ≤ p.radix by omega); omega)
    rw [Nat.mul_comm p.items] at a
    omega
  have il : p.item tg tid < 2 * p.items := by
    have pl : p.part tg < p.tgsPerBlock := by rw [part_eq]; exact Nat.mod_lt _ pp
    have := Nat.mul_le_mul_right p.tgThreads (show p.part tg + 1 ≤ p.tgsPerBlock from pl)
    rw [Nat.add_mul, Nat.one_mul] at this
    unfold Shape.item
    omega
  refine ⟨?_, ?_, ?_, ?_, ?_⟩ <;> omega

end MetalNtt
