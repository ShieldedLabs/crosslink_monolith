module
public import Std

/-!
Word addressing for the CPU-only packed lane-major pass in the vendored NTT encoder.
This file models the gather and the single-piece drain on either side of
the arithmetic transform. Drain data are arbitrary transformed words.
No equivalence of the butterfly implementations is asserted.
-/

@[expose] public section
namespace Compact.Packed

/-- A finite address map together with an executable inverse. -/
structure Exact {A : Type} (live : A → Prop) (address : A → Nat)
    (visit : Nat → A) (length : Nat) : Prop where
  forward : ∀ v, live v → address v < length ∧ visit (address v) = v
  backward : ∀ i, i < length → live (visit i) ∧ address (visit i) = i

theorem Exact.unique {A : Type} {live : A → Prop} {address : A → Nat}
    {visit : Nat → A} {length : Nat} (ok : Exact live address visit length)
    {i : Nat} (hi : i < length) :
    ∃ v, live v ∧ address v = i ∧ ∀ w, live w → address w = i → w = v := by
  obtain ⟨h, e⟩ := ok.backward i hi
  refine ⟨visit i, h, e, ?_⟩
  intro w hw he
  rw [← he]
  exact (ok.forward w hw).2.symm

theorem Exact.injective {A : Type} {live : A → Prop} {address : A → Nat}
    {visit : Nat → A} {length : Nat} (ok : Exact live address visit length)
    {v w : A} (hv : live v) (hw : live w) (same : address v = address w) : v = w := by
  have h := (ok.forward v hv).2
  rw [same] at h
  exact h.symm.trans (ok.forward w hw).2

private theorem join {m n i j : Nat} (hi : i < m) (hj : j < n) :
    i * n + j < m * n ∧ (i * n + j) / n = i ∧ (i * n + j) % n = j := by
  have h := Nat.mul_le_mul_right n (Nat.succ_le_of_lt hi)
  rw [Nat.succ_mul] at h
  refine ⟨by omega, ?_, ?_⟩
  · rw [Nat.add_comm, Nat.add_mul_div_right _ _ (by omega), Nat.div_eq_of_lt hj, Nat.zero_add]
  · rw [Nat.mul_add_mod_self_right, Nat.mod_eq_of_lt hj]

private theorem unjoin {m n i : Nat} (hn : 0 < n) (hi : i < m * n) :
    i / n < m ∧ i % n < n ∧ i / n * n + i % n = i :=
  ⟨(Nat.div_lt_iff_lt_mul hn).mpr hi, Nat.mod_lt _ hn, Nat.div_add_mod' i n⟩

structure Shape where
  tiles : Nat
  step : Nat
  batch : Nat
  width : Nat

namespace Shape

def tasks (g : Shape) := g.step / g.batch
def rows (g : Shape) := g.tiles * g.step
def stageWords (g : Shape) := g.tiles * g.batch * g.width
def blockWords (g : Shape) := g.rows * g.width

structure Valid (g : Shape) : Prop where
  tiles : 0 < g.tiles
  step : 0 < g.step
  batch : 0 < g.batch
  width : 0 < g.width
  divides : g.batch ∣ g.step

theorem Valid.count {g : Shape} (h : g.Valid) : g.tasks * g.batch = g.step :=
  Nat.div_mul_cancel h.divides

theorem Valid.rows {g : Shape} (h : g.Valid) : 0 < g.rows := Nat.mul_pos h.tiles h.step

theorem Valid.block {g : Shape} (h : g.Valid) : 0 < g.blockWords :=
  Nat.mul_pos h.rows h.width

end Shape

/-- Each residue-batch index `task` is assigned once. A worker can own many
consecutive tasks. The scratch space is private and reused between tasks. -/
structure Visit where
  tile : Nat
  task : Nat
  lane : Nat
  col : Nat

def Live (g : Shape) (v : Visit) : Prop :=
  v.tile < g.tiles ∧ v.task < g.tasks ∧ v.lane < g.batch ∧ v.col < g.width

def row (g : Shape) (v : Visit) := v.tile * g.step + (v.task * g.batch + v.lane)

def atRow (g : Shape) (r c : Nat) : Visit :=
  ⟨r / g.step, (r % g.step) / g.batch, (r % g.step) % g.batch, c⟩

theorem atRow_col (g : Shape) (r c : Nat) : (atRow g r c).col = c := rfl

theorem row_forward {g : Shape} (h : g.Valid) {v : Visit} (hv : Live g v) :
    row g v < g.rows ∧ atRow g (row g v) v.col = v := by
  obtain ⟨ht, hu, hl, _⟩ := hv
  obtain ⟨within, task, lane⟩ := join hu hl
  rw [h.count] at within
  obtain ⟨bound, tile, residue⟩ := join ht within
  refine ⟨bound, ?_⟩
  unfold atRow row
  rw [tile, residue, task, lane]

theorem row_backward {g : Shape} (h : g.Valid) {r c : Nat} (hr : r < g.rows) (hc : c < g.width) :
    Live g (atRow g r c) ∧ row g (atRow g r c) = r := by
  obtain ⟨tile, residue, whole⟩ := unjoin h.step (show r < g.tiles * g.step from hr)
  have fit : r % g.step < g.tasks * g.batch := by rw [h.count]; exact residue
  obtain ⟨task, lane, rest⟩ := unjoin h.batch fit
  refine ⟨⟨tile, task, lane, hc⟩, ?_⟩
  unfold row atRow
  dsimp only
  rw [rest, whole]

/-- The source read in Stage::fill_rows, including its eight-word burst.
The address uses reversed lane blocks and a forward row index. -/
def source (g : Shape) (v : Visit) :=
  (g.width - 1 - v.col) * g.rows + (v.task * g.batch + v.tile * g.step) + v.lane

def sourceVisit (g : Shape) (i : Nat) :=
  atRow g (i % g.rows) (g.width - 1 - i / g.rows)

theorem source_address (g : Shape) (v : Visit) :
    source g v = (g.width - 1 - v.col) * g.rows + row g v := by
  unfold source row
  omega

private theorem reverse_lt {w i : Nat} (h : i < w) : w - 1 - i < w := by omega

private theorem reverse_twice {w i : Nat} (h : i < w) : w - 1 - (w - 1 - i) = i := by omega

theorem source_exact {g : Shape} (h : g.Valid) :
    Exact (Live g) (source g) (sourceVisit g) (g.width * g.rows) := by
  constructor
  · intro v hv
    obtain ⟨hr, e⟩ := row_forward h hv
    have hc := hv.2.2.2
    have rev : g.width - 1 - v.col < g.width := by omega
    obtain ⟨bound, block, r⟩ := join rev hr
    rw [source_address]
    refine ⟨bound, ?_⟩
    unfold sourceVisit
    rw [block, r, show g.width - 1 - (g.width - 1 - v.col) = v.col by omega, e]
  · intro i hi
    obtain ⟨hb, hr, e⟩ := unjoin h.rows hi
    have rev := reverse_lt hb
    obtain ⟨hl, r⟩ := row_backward h hr rev
    refine ⟨hl, ?_⟩
    rw [source_address]
    unfold sourceVisit
    rw [r]
    change (g.width - 1 - (g.width - 1 - i / g.rows)) * g.rows + i % g.rows = i
    rw [reverse_twice hb, e]

def stage (g : Shape) (v : Visit) :=
  v.tile * (g.batch * g.width) + (v.lane * g.width + v.col)

def stageVisit (g : Shape) (t i : Nat) : Visit :=
  ⟨i / g.width / g.batch, t, i / g.width % g.batch, i % g.width⟩

theorem stage_address (g : Shape) (v : Visit) :
    stage g v = (v.tile * g.batch + v.lane) * g.width + v.col := by
  rw [stage, Nat.add_mul, Nat.mul_assoc]
  omega

/-- For a fixed residue batch every scratch word is initialized exactly once. -/
theorem stage_exact {g : Shape} (h : g.Valid) {t : Nat} (ht : t < g.tasks) :
    Exact (fun v => Live g v ∧ v.task = t) (stage g) (stageVisit g t) g.stageWords := by
  constructor
  · intro v hv
    obtain ⟨⟨tile, _, lane, col⟩, task⟩ := hv
    obtain ⟨rr, ti, ll⟩ := join tile lane
    obtain ⟨bound, r, c⟩ := join rr col
    rw [stage_address]
    refine ⟨bound, ?_⟩
    unfold stageVisit
    rw [r, c, ti, ll, ← task]
  · intro i hi
    unfold Shape.stageWords at hi
    obtain ⟨rr, hc, e⟩ := unjoin h.width hi
    obtain ⟨ti, ll, r⟩ := unjoin h.batch rr
    refine ⟨⟨⟨ti, ht, ll, hc⟩, rfl⟩, ?_⟩
    rw [stage_address]
    simp only [stageVisit, r, e]

/-- No access outside the current lane block during a complete batch read. -/
theorem burst {g : Shape} (h : g.Valid) {v : Visit} (hv : Live g v) :
    v.task * g.batch + g.batch ≤ g.step ∧
    v.task * g.batch + v.tile * g.step + g.batch ≤ g.rows := by
  obtain ⟨ht, hu, _, _⟩ := hv
  have u := Nat.mul_le_mul_right g.batch (Nat.succ_le_of_lt hu)
  have t := Nat.mul_le_mul_right g.step (Nat.succ_le_of_lt ht)
  rw [Nat.succ_mul, h.count] at u
  rw [Nat.succ_mul] at t
  unfold Shape.rows
  omega

/-- Reindexing the scratch after a fill reads the same data as the full
lane-major transpose. The words may be arbitrary. -/
def fill (g : Shape) (words : Nat → UInt64) (t i : Nat) :=
  words (source g (stageVisit g t i))

theorem fill_word {g : Shape} (h : g.Valid) {v : Visit} (hv : Live g v)
    (words : Nat → UInt64) :
    fill g words v.task (stage g v) = words ((g.width - 1 - v.col) * g.rows + row g v) := by
  unfold fill
  rw [((stage_exact h hv.2.1).forward v ⟨hv, rfl⟩).2, source_address]

/-- A block index relative to the aligned beginning of a Window. -/
structure Write where
  block : Nat
  v : Visit

def Active (g : Shape) (blocks : Nat) (w : Write) := w.block < blocks ∧ Live g w.v

/-- The non-streaming, single-piece drain writes at Window::row followed by
`tile * row_stride`, then the lane and word within the piece. -/
def drain (g : Shape) (first : Nat) (w : Write) :=
  ((first + w.block) * g.rows + w.v.task * g.batch - first * g.rows) * g.width +
    w.v.tile * (g.step * g.width) + (w.v.lane * g.width + w.v.col)

def drainVisit (g : Shape) (i : Nat) : Write :=
  let j := i % g.blockWords
  ⟨i / g.blockWords, atRow g (j / g.width) (j % g.width)⟩

theorem drain_address (g : Shape) (first : Nat) (w : Write) :
    drain g first w = w.block * g.blockWords + (row g w.v * g.width + w.v.col) := by
  unfold drain Shape.blockWords row
  rw [Nat.add_mul first, Nat.add_assoc (first * g.rows), Nat.add_sub_cancel_left]
  simp only [Nat.add_mul, Nat.mul_assoc]
  omega

/-- Every output word in the window has exactly one generating iteration.
`blocks` may be one or many, and the first block need not be zero. -/
theorem drain_exact {g : Shape} (h : g.Valid) (first blocks : Nat) :
    Exact (Active g blocks) (drain g first) (drainVisit g) (blocks * g.blockWords) := by
  constructor
  · intro w hw
    obtain ⟨hr, e⟩ := row_forward h hw.2
    obtain ⟨inside, r, c⟩ := join hr hw.2.2.2.2
    obtain ⟨bound, block, word⟩ := join hw.1 (show row g w.v * g.width + w.v.col < g.blockWords from inside)
    rw [drain_address]
    refine ⟨bound, ?_⟩
    simp only [drainVisit, block, word, r, c, e]
  · intro i hi
    obtain ⟨block, inside, e⟩ := unjoin h.block hi
    obtain ⟨hr, hc, rc⟩ := unjoin (m := g.rows) (i := i % g.blockWords) h.width inside
    obtain ⟨live, r⟩ := row_backward h hr hc
    refine ⟨⟨block, live⟩, ?_⟩
    rw [drain_address]
    simp only [drainVisit, r, atRow_col, rc, e]

theorem disjoint_tasks {g : Shape} (h : g.Valid) (first : Nat)
    {blocks : Nat} {v w : Write} (hv : Active g blocks v) (hw : Active g blocks w)
    (different : v.v.task ≠ w.v.task) : drain g first v ≠ drain g first w := by
  intro same
  exact different (congrArg (fun z => z.v.task) ((drain_exact h first blocks).injective hv hw same))

/-- Adjacent task ranges cannot both write the same word. -/
theorem disjoint_ranges {g : Shape} (h : g.Valid) (first : Nat)
    {blocks lo hi : Nat} {v w : Write} (hv : Active g blocks v) (hw : Active g blocks w)
    (split : lo ≤ hi) (left : v.v.task < lo) (right : hi ≤ w.v.task) :
    drain g first v ≠ drain g first w :=
  disjoint_tasks h first hv hw (by omega)

/-- A scheduler assigns each task to a single worker. The partition may use
arbitrary ranges. No equality of scheduling order or thread count is needed. -/
theorem worker_coverage {g : Shape} (h : g.Valid) (first blocks : Nat)
    (worker : Nat → Nat) {i : Nat} (hi : i < blocks * g.blockWords) :
    ∃ owner, (∃ w, Active g blocks w ∧ drain g first w = i ∧ worker w.v.task = owner) ∧
      ∀ w, Active g blocks w → drain g first w = i → worker w.v.task = owner := by
  obtain ⟨v, hv, e, uniq⟩ := (drain_exact h first blocks).unique hi
  refine ⟨worker v.v.task, ⟨v, hv, e, rfl⟩, ?_⟩
  intro w hw he
  rw [uniq w hw he]

/-- Abstract the output of the arithmetic routine as an arbitrary scratch
buffer for each block and task. No assumption on butterfly values. -/
def drained (g : Shape) (buf : Nat → Nat → Nat → UInt64) (i : Nat) :=
  let w := drainVisit g i
  buf w.block w.v.task (stage g w.v)

theorem drain_word {g : Shape} (h : g.Valid) (first : Nat) {blocks : Nat}
    (buf : Nat → Nat → Nat → UInt64) {w : Write} (hw : Active g blocks w) :
    stage g w.v < g.stageWords ∧ drain g first w < blocks * g.blockWords ∧
    drained g buf (drain g first w) = buf w.block w.v.task (stage g w.v) := by
  obtain ⟨bound, inv⟩ := (drain_exact h first blocks).forward w hw
  refine ⟨((stage_exact h hw.2.2.1).forward w.v ⟨hw.2, rfl⟩).1, bound, ?_⟩
  simp only [drained, inv]

end Compact.Packed

namespace Compact.Packed

/-- The ordinary transpose may have leading zeros. In the packed layout
the column number starts immediately at the first active lane. -/
def transpose (g : Shape) (words : Nat → UInt64) (pad r c : Nat) :=
  if c < pad then 0 else words ((g.width + pad - 1 - c) * g.rows + r)

theorem transpose_agreement {g : Shape} (h : g.Valid) {v : Visit} (hv : Live g v)
    (words : Nat → UInt64) (pad : Nat) :
    fill g words v.task (stage g v) = transpose g words pad (row g v) (pad + v.col) := by
  rw [fill_word h hv, transpose, ite_eq_right (by omega),
    show g.width + pad - 1 - (pad + v.col) = g.width - 1 - v.col by omega]

theorem transpose_zero (g : Shape) (words : Nat → UInt64) (pad r c : Nat) (hc : c < pad) :
    transpose g words pad r c = 0 := by
  rw [transpose, ite_eq_left hc]

namespace Leaf

/-- Byte within a word is an abstract projection. This uses the same byte
order for the two layouts and does not assume values for the encoded row. -/
abbrev Row := Nat → Nat → UInt8
abbrev Image := Fin 448 → UInt8

/-- The leaf has 64 words. Given 49 data words, the hasher precomputes one
whole 64-byte block of zeros, leaving a 448-byte image in both layouts. -/
def zeroBlocks := (64 * 8 - 49 * 8) / 64
def imageBytes := 64 * 8 - zeroBlocks * 64
def rowBytes := 49 * 8

theorem geometry :
    zeroBlocks = 1 ∧ imageBytes = 448 ∧ rowBytes = 392 ∧
    imageBytes - rowBytes = 56 ∧ imageBytes = 56 * 8 := by decide

/-- Original 56-word row passed directly to the hasher. -/
def direct (r : Row) : Image := fun i =>
  if i.val / 8 < 7 then 0 else r (i.val / 8 - 7) (i.val % 8)

/-- Tile::extend copies the row to the end of an image, leaving the
existing prefix intact. Only data from this row are read. -/
def extend (old : Image) (r : Row) : Image := fun i =>
  if i.val < imageBytes - rowBytes then old i
  else
    let j := i.val - (imageBytes - rowBytes)
    r (j / 8) (j % 8)

def Clean (old : Image) := ∀ i : Fin 448, i.val < 56 → old i = 0

theorem initialized : Clean (fun _ => 0) := by intro _ _; rfl

theorem extend_bounds (i : Fin 448) (data : imageBytes - rowBytes ≤ i.val) :
    let j := i.val - (imageBytes - rowBytes)
    j < rowBytes ∧ j / 8 < 49 ∧ j % 8 < 8 := by
  change 56 ≤ i.val at data
  change i.val - 56 < 392 ∧ (i.val - 56) / 8 < 49 ∧ (i.val - 56) % 8 < 8
  omega

theorem clean_after {old : Image} (h : Clean old) (r : Row) : Clean (extend old r) := by
  intro i hi
  rw [extend, ite_eq_left (show i.val < imageBytes - rowBytes from hi)]
  exact h i hi

theorem same_image {old : Image} (h : Clean old) (r : Row) : extend old r = direct r := by
  funext i
  unfold extend direct
  rw [geometry.2.2.2.1]
  by_cases pre : i.val < 56
  · rw [ite_eq_left pre, h i pre, ite_eq_left (by omega)]
  · rw [ite_eq_right pre, ite_eq_right (by omega)]
    dsimp only
    rw [show (i.val - 56) / 8 = i.val / 8 - 7 by omega,
      show (i.val - 56) % 8 = i.val % 8 by omega]

/-- The same zero-block prefix and the same image go to any fixed hasher
for a common row payload. No hash function property is required. -/
theorem hasher {A : Type} (hash : Nat → Image → A) {old : Image} (h : Clean old) (r : Row) :
    hash zeroBlocks (extend old r) = hash 1 (direct r) := by
  rw [same_image h, geometry.1]

/-- Reconstruct the entire 512-byte leaf before any compression. -/
def leaf (img : Image) (i : Fin 512) : UInt8 :=
  if i.val < 64 then 0 else img ⟨i.val - 64, by omega⟩

theorem full_prefix {old : Image} (h : Clean old) (r : Row) (i : Fin 512) :
    leaf (extend old r) i =
      if i.val < 120 then 0 else r ((i.val - 120) / 8) ((i.val - 120) % 8) := by
  rw [same_image h]
  unfold leaf
  split
  · rw [ite_eq_left (by omega)]
  · unfold direct
    dsimp only
    split
    · rw [ite_eq_left (by omega)]
    · rw [ite_eq_right (by omega),
        show (i.val - 64) / 8 - 7 = (i.val - 120) / 8 by omega,
        show (i.val - 64) % 8 = (i.val - 120) % 8 by omega]

end Leaf

namespace Full

/-- Two common eligible plans for a 2^20-row message. They use five or six
gathered layers. These are mathematical cases, not a measurement of which
plan a machine selected. -/
def five : Shape := ⟨32, 32768, 8, 49⟩
def six : Shape := ⟨64, 16384, 8, 49⟩

theorem five_valid : five.Valid := by constructor <;> decide
theorem six_valid : six.Valid := by constructor <;> decide

theorem dimensions :
    five.rows = 1048576 ∧ six.rows = 1048576 ∧
    five.tasks = 4096 ∧ six.tasks = 2048 ∧
    five.batch * five.width = 392 ∧ six.batch * six.width = 392 ∧
    five.stageWords = 12544 ∧ six.stageWords = 25088 ∧
    five.stageWords * 8 = 98 * 1024 ∧ six.stageWords * 8 = 196 * 1024 ∧
    five.blockWords = 51380224 ∧ six.blockWords = 51380224 ∧
    2 * five.blockWords = 102760448 ∧ 2 * six.blockWords = 102760448 ∧
    2 * five.blockWords * 8 = 784 * 1024 * 1024 ∧
    2 * five.rows * 56 * 8 = 896 * 1024 * 1024 ∧
    2 * five.rows * (56 - 49) * 8 = 112 * 1024 * 1024 := by decide

theorem full_windows (first : Nat) :
    Exact (Active five 2) (drain five first) (drainVisit five) 102760448 ∧
    Exact (Active six 2) (drain six first) (drainVisit six) 102760448 :=
  ⟨drain_exact five_valid first 2, drain_exact six_valid first 2⟩

end Full
end Compact.Packed
