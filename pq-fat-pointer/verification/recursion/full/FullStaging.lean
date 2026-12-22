module
public import Std

/-!
Word model of the two-child witness packer in engine/src/flat/full/proof.rs.
An address denotes one F64 word. `false` and `true` are the ordered children.
The caller supplies the source words of each row, the three computed hash
strips and the arithmetic result. Nothing assumes equality of the two stacks.
Layout validation, row synthesis, Rust memory safety and the downstream PCS
remain separate implementation obligations.
-/

@[expose] public section
namespace Compact.Staging

abbrev Child := Bool
abbrev Rows := Child → Nat → Nat → UInt64
abbrev Stack := Nat → UInt64

/-- Staging and reconciliation share the checked row counts. The number of
words in an actual row need not agree with the estimate used to make bands. -/
structure Shape where
  rows : Child → Nat
  words : Child → Nat

structure Band where
  child : Child
  first : Nat
  width : Nat
  offset : Nat
  padded : Nat
  deriving DecidableEq

namespace Band

def stop (b : Band) := b.offset + b.padded * b.width
abbrev contains (b : Band) (i : Nat) := b.offset ≤ i ∧ i < b.stop
abbrev apart (b d : Band) := b.stop ≤ d.offset ∨ d.stop ≤ b.offset

def pos (b : Band) (r j : Nat) := b.offset + (r * b.width + j)
def row (b : Band) (i : Nat) := (i - b.offset) / b.width
def lane (b : Band) (i : Nat) := (i - b.offset) % b.width
def col (b : Band) (i : Nat) := b.first + b.lane i

theorem position (b : Band) {r j : Nat} (hr : r < b.padded) (hj : j < b.width) :
    b.contains (b.pos r j) ∧ b.row (b.pos r j) = r ∧ b.lane (b.pos r j) = j := by
  have h := Nat.mul_le_mul_right b.width (Nat.succ_le_of_lt hr)
  rw [Nat.succ_mul] at h
  refine ⟨by unfold contains pos stop; omega, ?_, ?_⟩
  · simp only [row, pos, Nat.add_sub_cancel_left]
    rw [Nat.add_comm, Nat.add_mul_div_right _ _ (by omega), Nat.div_eq_of_lt hj, Nat.zero_add]
  · simp only [lane, pos, Nat.add_sub_cancel_left, Nat.mul_add_mod_self_right, Nat.mod_eq_of_lt hj]

theorem distinct {a b : Band} {i : Nat} (h : a.apart b) (ha : a.contains i) :
    ¬ b.contains i := by
  unfold apart at h
  unfold contains at *
  omega

/-- Injective inside one band, including the padded rows. -/
theorem injective (b : Band) {r j s k : Nat}
    (hr : r < b.padded) (hj : j < b.width) (hs : s < b.padded) (hk : k < b.width)
    (h : b.pos r j = b.pos s k) : r = s ∧ j = k := by
  obtain ⟨_, ar, aj⟩ := b.position hr hj
  obtain ⟨_, br, bj⟩ := b.position hs hk
  rw [h] at ar aj
  exact ⟨ar.symm.trans br, aj.symm.trans bj⟩

end Band

/-- Each child's band list forms a consecutive partition in column order.
Physical positions need not be sorted. -/
def ordered (c : Child) (first : Nat) : List Band → Bool
  | [] => true
  | b :: bs => if b.child = c then
      decide (b.first = first) && ordered c (first + b.width) bs
    else ordered c first bs

def capacity (c : Child) : List Band → Nat
  | [] => 0
  | b :: bs => (if b.child = c then b.width else 0) + capacity c bs

/-- `Slots::store` and `Staging::reconcile` both clip each copy. -/
def copied (c : Child) (n : Nat) : List Band → Nat
  | [] => 0
  | b :: bs => (if b.child = c then min b.width (n - b.first) else 0) + copied c n bs

theorem copied_perm {xs ys : List Band} (h : xs.Perm ys) (c : Child) (n : Nat) :
    copied c n xs = copied c n ys := by
  induction h with
  | nil => rfl
  | cons _ _ ih => simp only [copied, ih]
  | swap => simp only [copied]; omega
  | trans _ _ ih₁ ih₂ => exact ih₁.trans ih₂

theorem copied_exact (c : Child) (n : Nat) {bs : List Band} {a : Nat}
    (h : ordered c a bs) : copied c n bs = min (n - a) (capacity c bs) := by
  induction bs generalizing a with
  | nil => simp [copied, capacity]
  | cons b bs ih =>
    by_cases hc : b.child = c
    · simp only [ordered, ite_eq_left hc, Bool.and_eq_true, decide_eq_true_eq] at h
      rw [copied, capacity, ite_eq_left hc, ite_eq_left hc, h.1, ih h.2]
      omega
    · simp only [ordered, ite_eq_right hc] at h
      simp only [copied, capacity, ite_eq_right hc, Nat.zero_add, ih h]

theorem stored_iff (c : Child) (n : Nat) {bs : List Band} (h : ordered c 0 bs) :
    copied c n bs = n ↔ n ≤ capacity c bs := by
  rw [copied_exact c n h]
  omega

/-- Ordinary region filling writes whole bands including explicit zero tails. -/
def pack (s : Shape) (x : Rows) : List Band → Stack
  | [], _ => 0
  | b :: bs, i =>
      if b.contains i then
        if b.row i < s.rows b.child ∧ b.col i < s.words b.child then
          x b.child (b.row i) (b.col i)
        else 0
      else pack s x bs i

/-- Staging starts at zero and writes only the copied prefixes of live rows.
A slot outside that prefix leaves the previous word untouched. -/
def store (s : Shape) (x : Rows) : List Band → Stack
  | [], _ => 0
  | b :: bs, i =>
      if b.contains i ∧ b.row i < s.rows b.child ∧
          b.lane i < min b.width (s.words b.child - b.first) then
        x b.child (b.row i) (b.first + b.lane i)
      else store s x bs i

theorem pack_gap (s : Shape) (x : Rows) {bs : List Band} {i : Nat}
    (h : ∀ b ∈ bs, ¬ b.contains i) : pack s x bs i = 0 := by
  induction bs with
  | nil => rfl
  | cons b bs ih =>
    rw [pack, ite_eq_right (h b (by simp))]
    exact ih (fun d hd => h d (by simp [hd]))

theorem pack_at (s : Shape) (x : Rows) {bs : List Band} {b : Band} {i : Nat}
    (sep : bs.Pairwise Band.apart) (hb : b ∈ bs) (hi : b.contains i) :
    pack s x bs i =
      if b.row i < s.rows b.child ∧ b.col i < s.words b.child then
        x b.child (b.row i) (b.col i)
      else 0 := by
  induction bs with
  | nil => simp at hb
  | cons d ds ih =>
    obtain ⟨hd, rest⟩ := List.pairwise_cons.mp sep
    rcases List.mem_cons.mp hb with rfl | h
    · rw [pack, ite_eq_left hi]
    · rw [pack, ite_eq_right (Band.distinct (Or.symm (hd b h)) hi)]
      exact ih rest h

theorem store_eq_pack (s : Shape) (x : Rows) {bs : List Band}
    (sep : bs.Pairwise Band.apart) : store s x bs = pack s x bs := by
  induction bs with
  | nil => rfl
  | cons b bs ih =>
    obtain ⟨hd, rest⟩ := List.pairwise_cons.mp sep
    funext i
    rw [store, pack, ih rest]
    by_cases hi : b.contains i
    · have hw : 0 < b.width := by
        apply Nat.pos_of_ne_zero
        intro he
        simp [Band.contains, Band.stop, he] at hi
        omega
      have hl : b.lane i < b.width := Nat.mod_lt _ hw
      have hg := pack_gap s x (bs := bs) (i := i)
        (fun d h => Band.distinct (hd d h) hi)
      rw [ite_eq_left hi, hg]
      unfold Band.col
      split <;> split <;> first | rfl | omega
    · simp only [hi, false_and, ite_false]

/-- The slot order produced by sorting regions by offset cannot change a word. -/
theorem store_sorted (s : Shape) (x : Rows) {bs sorted : List Band}
    (sep : bs.Pairwise Band.apart) (p : bs.Perm sorted) :
    store s x sorted = pack s x bs := by
  have sep' := p.pairwise sep (fun h => Or.symm h)
  rw [store_eq_pack s x sep']
  funext i
  by_cases h : ∃ b ∈ bs, b.contains i
  · obtain ⟨b, hb, hi⟩ := h
    rw [pack_at s x sep' (p.mem_iff.mp hb) hi, pack_at s x sep hb hi]
  · have outside : ∀ b ∈ bs, ¬ b.contains i := fun b hb hi => h ⟨b, hb, hi⟩
    rw [pack_gap s x outside, pack_gap s x (fun b hb => outside b (p.mem_iff.mpr hb))]

/-- A row read uses the unmodified logical column numbers of the bands. -/
def read (q : Stack) (c : Child) (r k : Nat) : List Band → UInt64
  | [] => 0
  | b :: bs =>
      if b.child = c ∧ b.first ≤ k ∧ k < b.first + b.width then
        q (b.pos r (k - b.first))
      else read q c r k bs

theorem read_covered (q : Stack) (x : Rows) {c : Child} {r k a : Nat} {bs : List Band}
    (h : ordered c a bs) (lo : a ≤ k) (hi : k < a + capacity c bs)
    (words : ∀ b ∈ bs, b.child = c → b.first ≤ k → k < b.first + b.width →
      q (b.pos r (k - b.first)) = x c r k) :
    read q c r k bs = x c r k := by
  induction bs generalizing a with
  | nil => simp [capacity] at hi; omega
  | cons b bs ih =>
    have tail : ∀ d ∈ bs, d.child = c → d.first ≤ k → k < d.first + d.width →
        q (d.pos r (k - d.first)) = x c r k := fun d hd => words d (by simp [hd])
    rw [read]
    by_cases hc : b.child = c
    · simp only [ordered, ite_eq_left hc, Bool.and_eq_true, decide_eq_true_eq] at h
      rw [capacity, ite_eq_left hc] at hi
      have hk : b.first ≤ k := by omega
      simp only [hc, hk, true_and]
      split
      · next p => exact words b (by simp) hc hk p
      · exact ih h.2 (by omega) (by omega) tail
    · simp only [ordered, ite_eq_right hc] at h
      rw [capacity, ite_eq_right hc] at hi
      rw [ite_eq_right (fun p => hc p.1)]
      exact ih h lo (by omega) tail

structure Storage (s : Shape) (bs : List Band) : Prop where
  separated : bs.Pairwise Band.apart
  enoughRows : ∀ b ∈ bs, s.rows b.child ≤ b.padded
  columns : ∀ c, ordered c 0 bs

theorem read_stored {s : Shape} (x : Rows) {bs : List Band} (safe : Storage s bs)
    {c : Child} {r k : Nat} (hr : r < s.rows c) (hk : k < s.words c)
    (done : copied c (s.words c) bs = s.words c) :
    read (store s x bs) c r k bs = x c r k := by
  have cap := (stored_iff c _ (safe.columns c)).mp done
  apply read_covered _ _ (safe.columns c) (Nat.zero_le _) (by omega)
  intro b hb hc hlo hhi
  have hr' : r < s.rows b.child := by rw [hc]; exact hr
  obtain ⟨hp, row, lane⟩ := b.position (Nat.lt_of_lt_of_le hr' (safe.enoughRows b hb))
    (show k - b.first < b.width by omega)
  rw [store_eq_pack s x safe.separated, pack_at s x safe.separated hb hp]
  simp only [Band.col, row, lane, Nat.add_sub_of_le hlo, hc, hr, hk, and_self, ite_true]

/-- A row left in the ordinary blocks is used unchanged. Only successfully
stored rows are reconstructed on a layout miss. -/
def restore (s : Shape) (bs : List Band) (x : Rows) : Rows :=
  fun c r k => if copied c (s.words c) bs = s.words c then
    read (store s x bs) c r k bs
  else x c r k

theorem restored_word {s : Shape} (x : Rows) {bs : List Band} (safe : Storage s bs)
    {c : Child} {r k : Nat} (hr : r < s.rows c) (hk : k < s.words c) :
    restore s bs x c r k = x c r k := by
  unfold restore
  split
  · next done => exact read_stored x safe hr hk done
  · rfl

theorem repack {s : Shape} (x : Rows) {guess : List Band} (safe : Storage s guess)
    (actual : List Band) : pack s (restore s guess x) actual = pack s x actual := by
  induction actual with
  | nil => rfl
  | cons b bs ih =>
    funext i
    rw [pack, pack, ih]
    split
    · split
      · next p => exact restored_word x safe p.1 p.2
      · rfl
    · rfl

/-- The top is occupied only up to `start + words`. A band may lie in the
unused tail of its power-of-two alignment block. -/
structure Layout where
  bands : List Band
  limit : Nat
  top : Nat
  start : Nat
  words : Nat
  calls : Nat
  stride : Nat
  deriving DecidableEq

def Layout.stop (l : Layout) := l.top + (l.start + l.words)
abbrev Layout.contains (l : Layout) (i : Nat) := l.top ≤ i ∧ i < l.stop

structure Placed (s : Shape) (l : Layout) : Prop extends Storage s l.bands where
  enoughColumns : ∀ c, s.words c ≤ capacity c l.bands
  bandBounds : ∀ b ∈ l.bands, b.stop ≤ l.limit ∧ (b.stop ≤ l.top ∨ l.stop ≤ b.offset)
  topBound : l.stop ≤ l.limit
  hashBound : 3 * l.stride * 64 ≤ l.start
  callBound : l.calls ≤ l.stride

structure Top where
  strip : Nat → Nat → Nat → UInt64
  arithmetic : Nat → UInt64

/-- The relative hash position is ((strip * stride + call) * 64 + word).
This is the flattened `FatPointer.PackedIO.stack_position` at stride = 8 * tiles. -/
def overlay (l : Layout) (t : Top) (q : Stack) : Stack :=
  fun i =>
    if l.contains i then
      let j := i - l.top
      if j < l.start then
        if j < 3 * l.stride * 64 ∧ (j / 64) % l.stride < l.calls then
          t.strip (j / 64 / l.stride) (j / 64 % l.stride) (j % 64)
        else 0
      else t.arithmetic (j - l.start)
    else q i

def ordinary (s : Shape) (x : Rows) (l : Layout) (t : Top) : Stack :=
  overlay l t (pack s x l.bands)

/-- Equal lengths and equal bands can be reused if no original row remains.
A shared shape models the two row-count checks. No guessed hash geometry is
used to fill the actual top. -/
abbrev emptyBlocks (s : Shape) (bs : List Band) (c : Child) :=
  s.rows c = 0 ∨ copied c (s.words c) bs = s.words c

abbrev keep (s : Shape) (guess actual : Layout) :=
  guess.limit = actual.limit ∧ guess.bands = actual.bands ∧
    emptyBlocks s guess.bands false ∧ emptyBlocks s guess.bands true

def reconcile (s : Shape) (x : Rows) (guess actual : Layout) (t : Top) : Stack :=
  if keep s guess actual then overlay actual t (store s x guess.bands)
  else ordinary s (restore s guess.bands x) actual t

/-- Covers direct staging, reconstruction, retained rows and any combination
of those two fallback modes across children. Equality concerns every word. -/
theorem reconcile_eq {s : Shape} (x : Rows) {guess : Layout} (actual : Layout) (t : Top)
    (safe : Storage s guess.bands) :
    reconcile s x guess actual t = ordinary s x actual t := by
  unfold reconcile ordinary
  split
  · next h => rw [store_eq_pack s x safe.separated, h.2.1]
  · rw [repack x safe]

theorem band_position {s : Shape} (x : Rows) {l : Layout} (t : Top) (ok : Placed s l)
    {b : Band} (hb : b ∈ l.bands) {r k : Nat} (hr : r < b.padded) (hk : k < b.width) :
    b.pos r k < l.limit ∧ ordinary s x l t (b.pos r k) =
      if r < s.rows b.child ∧ b.first + k < s.words b.child then
        x b.child r (b.first + k)
      else 0 := by
  obtain ⟨hp, row, lane⟩ := b.position hr hk
  obtain ⟨bound, splitTop⟩ := ok.bandBounds b hb
  have htop : ¬ l.contains (b.pos r k) := by
    unfold Layout.contains
    unfold Band.contains at hp
    omega
  refine ⟨Nat.lt_of_lt_of_le hp.2 bound, ?_⟩
  unfold ordinary overlay
  rw [ite_eq_right htop, pack_at s x ok.separated hb hp]
  simp only [Band.col, row, lane]

/-- A valid actual layout recovers all signer columns from the final stack,
including those beyond a too-narrow estimate. -/
theorem read_final {s : Shape} (x : Rows) {guess actual : Layout} (t : Top)
    (safe : Storage s guess.bands) (ok : Placed s actual)
    {c : Child} {r k : Nat} (hr : r < s.rows c) (hk : k < s.words c) :
    read (reconcile s x guess actual t) c r k actual.bands = x c r k := by
  rw [reconcile_eq x actual t safe]
  have cap := ok.enoughColumns c
  apply read_covered _ _ (ok.columns c) (Nat.zero_le _) (by omega)
  intro b hb hc hlo hhi
  have hr' : r < s.rows b.child := by rw [hc]; exact hr
  rw [(band_position x t ok hb (Nat.lt_of_lt_of_le hr' (ok.enoughRows b hb))
    (show k - b.first < b.width by omega)).2]
  simp only [Nat.add_sub_of_le hlo, hc, hr, hk, and_self, ite_true]

theorem hash_position {s : Shape} (x : Rows) {l : Layout} (t : Top) (ok : Placed s l)
    {a i w : Nat} (ha : a < 3) (hi : i < l.stride) (hw : w < 64) :
    let p := l.top + ((a * l.stride + i) * 64 + w)
    p < l.limit ∧ ordinary s x l t p = if i < l.calls then t.strip a i w else 0 := by
  dsimp only
  have start := ok.hashBound
  have bound := ok.topBound
  have h := Nat.mul_le_mul_right l.stride (Nat.succ_le_of_lt ha)
  rw [Nat.succ_mul] at h
  have size : (a * l.stride + i) * 64 + w < 3 * l.stride * 64 := by omega
  have top : l.contains (l.top + ((a * l.stride + i) * 64 + w)) := by
    unfold Layout.contains Layout.stop
    omega
  refine ⟨Nat.lt_of_lt_of_le top.2 bound, ?_⟩
  have div64 : ((a * l.stride + i) * 64 + w) / 64 = a * l.stride + i := by omega
  have divS : (a * l.stride + i) / l.stride = a := by
    rw [Nat.add_comm, Nat.add_mul_div_right _ _ (by omega), Nat.div_eq_of_lt hi, Nat.zero_add]
  have pre : (a * l.stride + i) * 64 + w < l.start := by omega
  unfold ordinary overlay
  rw [ite_eq_left top]
  simp only [ite_true, Nat.add_sub_cancel_left, pre, size, div64, divS,
    Nat.mul_add_mod_self_right, Nat.mod_eq_of_lt hw, Nat.mod_eq_of_lt hi, true_and]

theorem arithmetic_position {s : Shape} (x : Rows) {l : Layout} (t : Top) (ok : Placed s l)
    {j : Nat} (hj : j < l.words) :
    l.top + (l.start + j) < l.limit ∧
      ordinary s x l t (l.top + (l.start + j)) = t.arithmetic j := by
  have top : l.contains (l.top + (l.start + j)) := by
    unfold Layout.contains Layout.stop
    omega
  refine ⟨Nat.lt_of_lt_of_le top.2 ok.topBound, ?_⟩
  unfold ordinary overlay
  rw [ite_eq_left top]
  simp only [Nat.add_sub_cancel_left, Nat.not_lt.mpr (Nat.le_add_right l.start j),
    ite_false]

/-- No live cell covers this word. Includes every physical gap, the unused
committed tail, padded rows and columns, inactive hash lanes and hash padding. -/
def Padding (s : Shape) (l : Layout) (i : Nat) : Prop :=
  (∀ b ∈ l.bands, b.contains i → s.rows b.child ≤ b.row i ∨ s.words b.child ≤ b.col i) ∧
  (l.contains i → i - l.top < l.start ∧
    (3 * l.stride * 64 ≤ i - l.top ∨ l.calls ≤ (i - l.top) / 64 % l.stride))

theorem padding_zero {s : Shape} (x : Rows) {l : Layout} (t : Top) (ok : Placed s l)
    {i : Nat} (pad : Padding s l i) : ordinary s x l t i = 0 := by
  unfold ordinary overlay
  by_cases ht : l.contains i
  · obtain ⟨pre, hole⟩ := pad.2 ht
    rw [ite_eq_left ht]
    simp only [pre, ite_true]
    rw [ite_eq_right (by omega)]
  · rw [ite_eq_right ht]
    by_cases h : ∃ b ∈ l.bands, b.contains i
    · obtain ⟨b, hb, hi⟩ := h
      have hp := pad.1 b hb hi
      rw [pack_at s x ok.separated hb hi, ite_eq_right (by omega)]
    · exact pack_gap s x (fun b hb hi => h ⟨b, hb, hi⟩)

theorem staged_padding_zero {s : Shape} (x : Rows) {guess actual : Layout} (t : Top)
    (safe : Storage s guess.bands) (ok : Placed s actual)
    {i : Nat} (pad : Padding s actual i) : reconcile s x guess actual t i = 0 := by
  rw [reconcile_eq x actual t safe]
  exact padding_zero x t ok pad

end Compact.Staging

namespace Compact.Staging

theorem separate_members {bs : List Band} (sep : bs.Pairwise Band.apart)
    {a b : Band} (ha : a ∈ bs) (hb : b ∈ bs) (ne : a ≠ b) : a.apart b := by
  induction bs with
  | nil => simp at ha
  | cons d ds ih =>
    obtain ⟨hd, tail⟩ := List.pairwise_cons.mp sep
    rcases List.mem_cons.mp ha with rfl | haTail
    · exact hd b ((List.mem_cons.mp hb).resolve_left (Ne.symm ne))
    · rcases List.mem_cons.mp hb with rfl | hb
      · exact Or.symm (hd a haTail)
      · exact ih tail haTail hb

/-- A physical word can be the target of at most one row and column, even
across different children or during concurrent writes in different bands. -/
theorem no_alias {bs : List Band} (sep : bs.Pairwise Band.apart)
    {a b : Band} (ha : a ∈ bs) (hb : b ∈ bs) {r j u k : Nat}
    (hr : r < a.padded) (hj : j < a.width) (hu : u < b.padded) (hk : k < b.width)
    (e : a.pos r j = b.pos u k) : a = b ∧ r = u ∧ j = k := by
  by_cases h : a = b
  · subst b
    exact ⟨rfl, a.injective hr hj hu hk e⟩
  · have word := (a.position hr hj).1
    rw [e] at word
    exact False.elim (Band.distinct (separate_members sep ha hb h) word (b.position hu hk).1)

/-- Express the same address as `FatPointer.PackedIO.stack_position` using
the stride in the recursive packer. This identity uses no field axioms. -/
theorem tile_address (tiles strip i lane w : Nat) :
    ((strip * tiles + i) * 8 + lane) * 64 + w =
      (strip * (tiles * 8) + (8 * i + lane)) * 64 + w := by
  rw [Nat.add_mul (strip * tiles) i 8, Nat.mul_assoc strip tiles 8]
  omega

namespace Full

/-- Concrete constants for the 1,024 + 1,024 row fixture in
`full_fixture_uses_the_predicted_bands`. The final 128-column band
holds 108 source words and 20 zero words per row. -/
def shape : Shape := ⟨fun _ => 1024, fun _ => 19564⟩

def bands : List Band :=
  [⟨false, 0,     16384,        0, 1024⟩, ⟨false, 16384, 2048, 44040192, 1024⟩,
   ⟨false, 18432,  1024, 48234496, 1024⟩, ⟨false, 19456,  128, 50331648, 1024⟩,
   ⟨true,  0,     16384, 16777216, 1024⟩, ⟨true,  16384, 2048, 46137344, 1024⟩,
   ⟨true,  18432,  1024, 49283072, 1024⟩, ⟨true,  19456,  128, 50462720, 1024⟩]

def prediction : Layout := ⟨bands, 51380224, 33554432, 8388608, 2097152, 32768, 32768⟩
def fixture : Layout := ⟨bands, 51380224, 33554432, 8388608, 2003128, 30194, 30720⟩

theorem safe : Storage shape bands where
  separated := by decide
  enoughRows := by decide
  columns := by intro c; cases c <;> decide

theorem predicted : Placed shape prediction where
  toStorage := safe
  enoughColumns := by intro c; cases c <;> decide
  bandBounds := by decide
  topBound := by decide
  hashBound := by decide
  callBound := by decide

theorem actual : Placed shape fixture where
  toStorage := safe
  enoughColumns := by intro c; cases c <;> decide
  bandBounds := by decide
  topBound := by decide
  hashBound := by decide
  callBound := by decide

theorem direct : keep shape prediction fixture := by decide

theorem same (x : Rows) (t : Top) :
    overlay fixture t (store shape x prediction.bands) = ordinary shape x fixture t := by
  have h := reconcile_eq x (guess := prediction) fixture t safe
  rw [reconcile, ite_eq_left direct] at h
  exact h

theorem all_rows (x : Rows) (t : Top) (c : Child) {r k : Nat} (hr : r < 1024) (hk : k < 19564) :
    read (overlay fixture t (store shape x prediction.bands)) c r k bands = x c r k := by
  have h := read_final x (guess := prediction) t safe actual (c := c) (r := r) (k := k) hr hk
  rw [reconcile, ite_eq_left direct] at h
  exact h

theorem padding (x : Rows) (t : Top) {i : Nat} (pad : Padding shape fixture i) :
    overlay fixture t (store shape x prediction.bands) i = 0 := by
  rw [same]
  exact padding_zero x t actual pad

end Full
end Compact.Staging

namespace Compact.Staging.Geometry

/-!
A second, executable description of the layout calculation. The concrete
checks reduce small lists of regions, never millions of individual cells.
This models successful sizes and uses natural numbers. It does not extract
the Rust allocator, prove its input guards or model machine overflow.
-/
def roundUp (n : Nat) : Nat := if n ≤ 1 then 1 else 2 ^ ((n - 1).log2 + 1)
def multiple (n step : Nat) := ((n + step - 1) / step) * step

/-- Fuel bounds the number of generated bands. Exhaustion fails explicitly. -/
def columns (c : Child) (pad words : Nat) : Nat → Nat → Option (List Band)
  | 0, first => if first < words then none else some []
  | fuel + 1, first =>
    if first < words then do
      let rem := words - first
      let width := if rem ≤ 1024 then roundUp rem else 2 ^ rem.log2
      let tail ← columns c pad words fuel (first + width)
      return ⟨c, first, width, 0, pad⟩ :: tail
    else some []

structure Region where
  align : Nat
  len : Nat
  group : Nat
  first : Nat

def group (c : Child) : Nat := if c then 1 else 0

def request (b : Band) : Region :=
  ⟨b.width * b.padded, b.width * b.padded, group b.child, b.first⟩

def insertBy {α : Type} (before : α → α → Bool) (x : α) : List α → List α
  | [] => [x]
  | y :: ys => if before x y then x :: y :: ys else y :: insertBy before x ys

def priority (a b : Region) : Bool :=
  decide (b.align < a.align ∨ (a.align = b.align ∧ a.group ≤ b.group))

structure Placement where
  region : Region
  offset : Nat

def firstFit (req : Region) : List Placement → Nat → Nat
  | [], atWord => atWord
  | p :: ps, atWord =>
      if atWord + req.len ≤ p.offset then atWord
      else
        let stop := p.offset + p.region.len
        firstFit req ps (if atWord < stop then multiple stop req.align else atWord)

def place (ps : List Placement) (req : Region) : List Placement :=
  insertBy (fun a b => decide (a.offset ≤ b.offset)) ⟨req, firstFit req ps 0⟩ ps

def lookup (ps : List Placement) (g first : Nat) : Option Nat := do
  let found ← ps.find? (fun p => p.region.group == g && p.region.first == first)
  return found.offset

def build (s : Shape) (calls words : Nat) : Option Layout := do
  let block := 2 ^ max ((roundUp calls).log2 - 4) 10
  let stride := multiple calls block
  let start := max (roundUp (3 * stride * 64)) (roundUp words)
  let topReq : Region := ⟨roundUp (start + words), start + words, 2, 0⟩
  let a ← columns false (roundUp (s.rows false)) (s.words false) 32 0
  let b ← columns true (roundUp (s.rows true)) (s.words true) 32 0
  let bands := a ++ b
  let requests := (topReq :: bands.map request).foldr (insertBy priority) []
  let ps := requests.foldl place []
  let top ← lookup ps 2 0
  let assigned ← bands.mapM (fun band => do
    let offset ← lookup ps (group band.child) band.first
    return { band with offset })
  let last ← ps.getLast?
  let used := last.offset + last.region.len
  let lane := (roundUp used) / 64
  return ⟨assigned, multiple used lane, top, start, words, calls, stride⟩

theorem predicted : build Full.shape 32768 2097152 = some Full.prediction := by decide +kernel
theorem actual : build Full.shape 30194 2003128 = some Full.fixture := by decide +kernel

end Compact.Staging.Geometry

namespace Compact.Staging

/-- The 192-word row consists of 36 paired 32-bit inputs/outputs and 336
paired carry words. `Trace::pack` leaves the final six 64-bit words zero.
The two sources here are the already joined 64-bit words. -/
def packedTop (io carry : Nat → Nat → UInt64) (arithmetic : Stack) : Top where
  strip a i w :=
    let k := a * 64 + w
    if k < 18 then io i k else if k < 186 then carry i (k - 18) else 0
  arithmetic := arithmetic

theorem strip_padding {s : Shape} (x : Rows) {guess actual : Layout}
    (safe : Storage s guess.bands) (ok : Placed s actual)
    (io carry : Nat → Nat → UInt64) (arithmetic : Stack)
    {i w : Nat} (hi : i < actual.stride) (lo : 58 ≤ w) (hw : w < 64) :
    reconcile s x guess actual (packedTop io carry arithmetic)
      (actual.top + ((2 * actual.stride + i) * 64 + w)) = 0 := by
  rw [reconcile_eq x actual _ safe,
    (hash_position x _ ok (show 2 < 3 by decide) hi hw).2]
  split
  · simp only [packedTop]
    rw [ite_eq_right (by omega), ite_eq_right (by omega)]
  · rfl

end Compact.Staging
