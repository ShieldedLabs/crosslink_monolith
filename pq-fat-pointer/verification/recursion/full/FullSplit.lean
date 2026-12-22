module
public import FullPacked

/-!
Experimental split of the 49 active level-zero lanes in the Linux CPU encode.
A transform acts on a whole input column. It may mix rows arbitrarily, but
every lane uses the same transform and a zero column has zero output.
The assumptions do not assert that the two padded encodings are equal.
-/
@[expose] public section
namespace Compact.SplitLanes

abbrev Words := Nat → UInt64
abbrev Row := Nat → UInt64
abbrev Col (n : Nat) := Fin n → UInt64
abbrev Transform (m n : Nat) := Col m → Col n
variable {m n : Nat}

def Zeroes (T : Transform m n) := T (fun _ => 0) = fun _ => 0

/-- Message block b holds m words in lane-major order. -/
def lane (m : Nat) (msg : Words) (b : Nat) : Col m :=
  fun i => msg (b * m + i.val)

def suffix (m low : Nat) (msg : Words) : Words :=
  fun j => msg (low * m + j)

theorem suffix_lane (msg : Words) (low b : Nat) :
    lane m (suffix m low msg) b = lane m msg (low + b) := by
  funext i
  simp only [lane, suffix, Nat.add_mul, Nat.add_assoc]

theorem lane_bound (width b : Nat) (hb : b < width) (i : Fin m) :
    b * m + i.val < width * m := by
  have h := Nat.mul_le_mul_right m (Nat.succ_le_of_lt hb)
  rw [Nat.succ_mul] at h
  omega

/-- The two slices of the original contiguous array are disjoint and
    exhaust it. Each selected element has its original absolute offset. -/
theorem split_bounds (m low high j : Nat) :
    j < (low + high) * m ↔ j < low * m ∨ low * m ≤ j ∧ j - low * m < high * m := by
  rw [Nat.add_mul]
  omega

/-- Ordinary padded transpose, followed by a single common lane transform.
    Valid output indices are c < pad + width. -/
def input (m width pad : Nat) (msg : Words) (c : Nat) : Col m :=
  if c < pad then fun _ => 0 else lane m msg (width + pad - 1 - c)

def encode (T : Transform m n) (width pad : Nat) (msg : Words) (q : Fin n) : Row :=
  fun c => T (input m width pad msg c) q

theorem transpose (g : Packed.Shape) (msg : Words) (pad c : Nat) (i : Fin g.rows) :
    input g.rows g.width pad msg c i = Packed.transpose g msg pad i.val c := by
  unfold input Packed.transpose
  split <;> rfl

theorem input_bound (m width pad c : Nat) (hc : pad ≤ c) (hu : c < pad + width)
    (i : Fin m) : (width + pad - 1 - c) * m + i.val < width * m :=
  lane_bound width _ (by omega) i

def Clean (pad : Nat) (old : Row) := ∀ c, c < pad → old c = 0

theorem initial (pad : Nat) : Clean pad (fun _ => 0) := by intro c _; rfl

/-- The high-numbered message blocks come first in each physical row.
    The old row is reused only before the two payload runs. -/
def write (pad high : Nat) (old lead body : Row) : Row := fun c =>
  if c < pad then old c else if c < pad + high then lead (c-pad) else body (c-(pad+high))

theorem clean_after (pad high : Nat) (old lead body : Row) (ok : Clean pad old) :
    Clean pad (write pad high old lead body) := by
  intro c hc
  rw [write, ite_eq_left hc, ok c hc]

/-- Splitting at any number of complete message lanes commutes with the
    padded transform. The proof uses zero preservation only for padding. -/
theorem join_eq (T : Transform m n) (zero : Zeroes T) (msg : Words) (q : Fin n)
    (low high pad : Nat) (old : Row) (ok : Clean pad old)
    (c : Nat) (hc : c < pad + high + low) :
    write pad high old (encode T high 0 (suffix m low msg) q) (encode T low 0 msg q) c =
      encode T (low + high) pad msg q c := by
  by_cases hp : c < pad
  · rw [write, ite_eq_left hp, ok c hp, encode, input, ite_eq_left hp, zero]
  unfold write
  rw [ite_eq_right hp]
  by_cases hh : c < pad + high
  · rw [ite_eq_left hh, encode, encode, input, input, ite_eq_right hp,
      ite_eq_right (Nat.not_lt_zero _), suffix_lane]
    rw [show low + (high + 0 - 1 - (c - pad)) = low + high + pad - 1 - c by omega]
  · rw [ite_eq_right hh, encode, encode, input, input, ite_eq_right hp,
      ite_eq_right (Nat.not_lt_zero _)]
    rw [show low + 0 - 1 - (c - (pad + high)) = low + high + pad - 1 - c by omega]

/-- Any list of lane groups in increasing message order, including
    singleton and empty groups. Output group order is reversed. -/
def grouped (T : Transform m n) (q : Fin n) (msg : Words) : List Nat → Row
  | [] => fun _ => 0
  | low :: rest => write 0 rest.sum (fun _ => 0)
      (grouped T q (suffix m low msg) rest) (encode T low 0 msg q)

theorem grouped_eq (T : Transform m n) (zero : Zeroes T) (q : Fin n) (msg : Words)
    (sizes : List Nat) (c : Nat) (hc : c < sizes.sum) :
    grouped T q msg sizes c = encode T sizes.sum 0 msg q c := by
  induction sizes generalizing msg c with
  | nil => simp at hc
  | cons low rest ih =>
    simp only [List.sum_cons] at hc ⊢
    rw [grouped, ← join_eq T zero msg q low rest.sum 0 _ (initial 0) c (by omega)]
    simp only [write, Nat.not_lt_zero, ↓reduceIte, Nat.zero_add, Nat.sub_zero]
    split
    · exact ih _ _ ‹_›
    · rfl

/-! Each lane may be evaluated in stages, with a different retained
    prefix for the ordinary transform, the body and the extra lane. -/

abbrev Phase (n : Nat) := Transform n n

def run (steps : List (Phase n)) (x : Col n) : Col n :=
  steps.foldl (fun y step => step y) x

def chain (seed : Transform m n) (steps : List (Phase n)) : Transform m n :=
  fun x => run steps (seed x)

theorem run_zero (steps : List (Phase n)) (h : ∀ s ∈ steps, Zeroes s) :
    run steps (fun _ => 0) = fun _ => 0 := by
  induction steps with
  | nil => rfl
  | cons step rest ih =>
    rw [run, List.foldl_cons, show step (fun _ => 0) = fun _ => 0 from h step (by simp)]
    exact ih (fun s hs => h s (List.mem_cons_of_mem step hs))

theorem chain_zero (seed : Transform m n) (steps : List (Phase n))
    (hs : Zeroes seed) (h : ∀ s ∈ steps, Zeroes s) :
    Zeroes (chain seed steps) := by
  unfold Zeroes chain
  rw [hs, run_zero steps h]

/-- A scalar butterfly layer may read any two rows of the same lane.
    This includes the zero-preserving operation with a fixed twiddle. -/
def layer (left right : Fin n → Fin n) (op : Fin n → UInt64 → UInt64 → UInt64) : Phase n :=
  fun x r => op r (x (left r)) (x (right r))

theorem layer_zero (left right : Fin n → Fin n) (op : Fin n → UInt64 → UInt64 → UInt64)
    (h : ∀ r, op r 0 0 = 0) : Zeroes (layer left right op) := by
  funext r
  exact h r

/-- Rebuild one row from a saved prefix. A cut at the end models Whole.
    Earlier cuts model a saved pass and a finished deep suffix. -/
def resume (seed : Transform m n) (steps : List (Phase n)) (cut width pad : Nat)
    (msg : Words) (q : Fin n) : Row := fun c =>
  let saved := encode (chain seed (steps.take cut)) width pad msg
  run (steps.drop cut) (fun r => saved r c) q

theorem resume_eq (seed : Transform m n) (steps : List (Phase n)) (cut width pad : Nat)
    (msg : Words) (q : Fin n) :
    resume seed steps cut width pad msg q = encode (chain seed steps) width pad msg q := by
  funext c
  unfold resume encode chain run
  dsimp only
  rw [← List.foldl_append, List.take_append_drop]

end Compact.SplitLanes

namespace Compact.SplitLanes

variable {m n : Nat}

/-- Codeword::Prefix49 stores the last message block as a single
    completed column. The other 48 lanes are kept separately. -/
def extra (T : Transform m n) (msg : Words) (q : Fin n) :=
  encode T 1 0 (suffix m 48 msg) q 0

theorem extra_eq (T : Transform m n) (msg : Words) (q : Fin n) :
    extra T msg q = T (lane m msg 48) q := by
  change T (lane m (suffix m 48 msg) 0) q = _
  rw [suffix_lane]

/-- The callback uses a previously zeroed row. Openings start fresh.
    Only [7] and [8..56) are overwritten. -/
def install (old : Row) (head : UInt64) (body : Row) : Row := fun c =>
  if c < 7 then old c else if c = 7 then head else body (c-8)

def split49 (T : Transform m n) (msg : Words) (q : Fin n) (old : Row) :=
  install old (extra T msg q) (encode T 48 0 msg q)

theorem install_write (old lead body : Row) :
    install old (lead 0) body = write 7 1 old lead body := by
  funext c
  unfold install write
  by_cases p : c < 7
  · rw [ite_eq_left p, ite_eq_left p]
  rw [ite_eq_right p, ite_eq_right p]
  by_cases e : c = 7
  · subst c; rfl
  rw [ite_eq_right e, ite_eq_right (by omega)]

theorem split49_eq (T : Transform m n) (zero : Zeroes T) (msg : Words) (q : Fin n)
    (old : Row) (ok : Clean 7 old) (c : Nat) (hc : c < 56) :
    split49 T msg q old c = encode T 49 7 msg q c := by
  rw [split49, extra, install_write]
  exact join_eq T zero msg q 48 1 7 old ok c hc

/-- The first eight columns are seven zeros and message lane 48.
    The next six octets take lanes 47 through 0. -/
theorem layout (T : Transform m n) (msg : Words) (q : Fin n)
    (old : Row) (ok : Clean 7 old) :
    Clean 7 (split49 T msg q old) ∧
    split49 T msg q old 7 = T (lane m msg 48) q ∧
    ∀ i : Fin 48, split49 T msg q old (8 + i.val) = T (lane m msg (47 - i.val)) q := by
  refine ⟨?_, ?_, ?_⟩
  · intro c hc
    rw [split49, install, ite_eq_left hc, ok c hc]
  · exact extra_eq T msg q
  · intro i
    rw [split49, install, ite_eq_right (by omega), ite_eq_right (by omega),
      Nat.add_sub_cancel_left]
    rfl

/-- Collect exactly the specified number of words. Values of a row
    outside the live interval never affect its serialization. -/
def words (width : Nat) (r : Row) := List.ofFn (fun c : Fin width => r c.val)

theorem words_eq (width : Nat) (r s : Row) (h : ∀ c, c < width → r c = s c) :
    words width r = words width s :=
  congrArg List.ofFn (funext fun i => h i.val i.isLt)

theorem row_eq (T : Transform m n) (zero : Zeroes T) (msg : Words) (q : Fin n)
    (old : Row) (ok : Clean 7 old) :
    words 56 (split49 T msg q old) = words 56 (encode T 49 7 msg q) :=
  words_eq 56 _ _ (split49_eq T zero msg q old ok)

theorem flat_length {A : Type} (width : Nat) (rows : A → Row) (xs : List A) :
    (xs.map (fun q => words width (rows q))).flatten.length = width * xs.length := by
  induction xs with
  | nil => simp
  | cons q qs ih =>
    rw [List.map_cons, List.flatten_cons, List.length_append, ih]
    simp only [words, List.length_ofFn, List.length_cons, Nat.mul_succ]
    omega

/-! A callback reuses the same zero-initialized rows over successive
    tiles. A short last tile hands over only its freshly written prefix. -/

abbrev Tile := Nat → Row
def Ready (buf : Tile) := ∀ i, Clean 7 (buf i)

def blank : Tile := fun _ _ => 0

theorem blank_ready : Ready blank := fun _ => initial 7

def update (T : Transform m n) (msg : Words) (old : Tile)
    (positions : List (Fin n)) : Tile := fun i =>
  match positions[i]? with
  | some q => split49 T msg q (old i)
  | none => old i

theorem update_ready (T : Transform m n) (msg : Words) (old : Tile)
    (ok : Ready old) (positions : List (Fin n)) :
    Ready (update T msg old positions) := by
  intro i
  unfold update
  split
  · exact (layout T msg _ _ (ok i)).1
  · exact ok i

def emit (buf : Tile) (count : Nat) :=
  List.ofFn (fun i : Fin count => words 56 (buf i.val))

theorem emit_eq (T : Transform m n) (zero : Zeroes T) (msg : Words) (old : Tile)
    (ok : Ready old) (positions : List (Fin n)) :
    emit (update T msg old positions) positions.length =
      positions.map (fun q => words 56 (encode T 49 7 msg q)) := by
  apply List.ext_getElem
  · simp [emit]
  intro i h h'
  have hi : i < positions.length := by simpa [emit] using h
  simp only [emit, List.getElem_ofFn, List.getElem_map, update, List.getElem?_eq_getElem hi]
  exact row_eq T zero msg _ _ (ok i)

def stream (T : Transform m n) (msg : Words) (old : Tile) :
    List (List (Fin n)) → List (List UInt64)
  | [] => []
  | qs :: rest =>
    let next := update T msg old qs
    emit next qs.length ++ stream T msg next rest

theorem stream_eq (T : Transform m n) (zero : Zeroes T) (msg : Words)
    (old : Tile) (ok : Ready old) (batches : List (List (Fin n))) :
    stream T msg old batches =
    batches.flatten.map (fun q => words 56 (encode T 49 7 msg q)) := by
  induction batches generalizing old with
  | nil => rfl
  | cons qs rest ih =>
    rw [stream, List.flatten_cons, List.map_append]
    rw [emit_eq T zero msg old ok qs, ih _ (update_ready T msg old ok qs)]

/-- Positions are paired by occurrence. The body lookup is a finished
    row read of the 48-lane prefix. Repeated positions are retained. -/
def opened (seed : Transform m n) (steps : List (Phase n)) (cut : Nat)
    (msg : Words) (positions : List (Fin n)) : List (List UInt64) :=
  let packed := positions.map (resume seed steps cut 48 0 msg)
  positions.zipWith (fun q body =>
    words 56 (install (fun _ => 0) (extra (chain seed steps) msg q) body)) packed

theorem opened_eq (seed : Transform m n) (steps : List (Phase n)) (cut : Nat)
    (zero : Zeroes (chain seed steps)) (msg : Words) (positions : List (Fin n)) :
    opened seed steps cut msg positions =
      positions.map (fun q => words 56 (encode (chain seed steps) 49 7 msg q)) := by
  induction positions with
  | nil => rfl
  | cons q qs ih =>
    unfold opened at *
    simp only [List.map_cons, List.zipWith_cons_cons, ih]
    rw [resume_eq, ← row_eq _ zero msg q _ (initial 7)]
    rfl

theorem returned_lengths (seed : Transform m n) (steps : List (Phase n)) (cut : Nat)
    (zero : Zeroes (chain seed steps)) (msg : Words) (positions : List (Fin n)) :
    (positions.map (fun q => words 48 (resume seed steps cut 48 0 msg q))).flatten.length =
        48 * positions.length ∧
    (opened seed steps cut msg positions).flatten.length = 56 * positions.length := by
  rw [opened_eq seed steps cut zero]
  exact ⟨flat_length 48 _ _, flat_length 56 _ _⟩

theorem same_rows (seed : Transform m n) (steps : List (Phase n)) (cut : Nat)
    (zero : Zeroes (chain seed steps)) (msg : Words) (batches : List (List (Fin n))) :
    stream (chain seed steps) msg blank batches = opened seed steps cut msg batches.flatten := by
  rw [stream_eq _ zero msg blank blank_ready, opened_eq seed steps cut zero]

end Compact.SplitLanes

namespace Compact.SplitLanes

/-! Exact chunk addresses, including partial final tiles. -/

abbrev Slot := Nat × Nat

def size (tile count k : Nat) := min tile (count - k * tile)

def live (tile count : Nat) (s : Slot) := s.2 < size tile count s.1

def atSlot (tile : Nat) (s : Slot) := s.1 * tile + s.2

def locate (tile i : Nat) : Slot := (i / tile, i % tile)

theorem tiles_exact (tile count : Nat) (ht : 0 < tile) :
    Packed.Exact (live tile count) (atSlot tile) (locate tile) count := by
  constructor
  · rintro ⟨k,j⟩ hj
    simp only [live, size, Nat.lt_min] at hj
    have h := hj.1
    refine ⟨show k * tile + j < count by omega, ?_⟩
    simp only [atSlot, locate, Prod.mk.injEq]
    constructor
    · rw [Nat.add_comm, Nat.add_mul_div_right _ _ ht, Nat.div_eq_of_lt h, Nat.zero_add]
    · rw [Nat.mul_add_mod_self_right, Nat.mod_eq_of_lt h]
  · intro i hi
    have h := Nat.div_add_mod' i tile
    simp only [live, size, locate, atSlot, Nat.lt_min]
    exact ⟨⟨Nat.mod_lt i ht, by omega⟩, h⟩

theorem whole_tiles (tile blocks : Nat) (ht : 0 < tile) :
    Packed.Exact (fun s : Slot => s.1 < blocks ∧ s.2 < tile)
      (atSlot tile) (locate tile) (blocks * tile) := by
  have eq : live tile (blocks * tile) = fun s : Slot => s.1 < blocks ∧ s.2 < tile := by
    funext s
    apply propext
    simp only [live, size, Nat.lt_min]
    constructor
    · rintro ⟨h1,h2⟩
      refine ⟨?_, h1⟩
      by_cases h : s.1 < blocks
      · exact h
      have := Nat.mul_le_mul_right tile (Nat.le_of_not_lt h)
      omega
    · rintro ⟨h1,h2⟩
      have h := Nat.mul_le_mul_right tile (Nat.succ_le_of_lt h1)
      rw [Nat.succ_mul] at h
      exact ⟨h2, by omega⟩
  rw [← eq]
  exact tiles_exact tile _ ht

namespace Full

/-- Plan::new for the 48-word body. The candidate smaller L2 budget
    cannot pass its single-gathered-pass guard at depth 21. The argument
    workersLog abstracts the worker subdivision before its 13-bit cap. -/
def fit (budget : Nat) := Nat.log2 (max 2 (budget / 48))

def parallelLog (workersLog : Nat) := min workersLog (21-8)

def maxGather (w : Nat) :=
  let small := fit (2^15)
  if max (21-small) (parallelLog w) ≤ 1+small then small else fit (2^17)

def deepStart (w : Nat) :=
  let deep := if 21-1 ≤ fit (2^18) then fit (2^18) else maxGather w
  max (max (21-deep) (parallelLog w)) 1

def taskLog (w : Nat) :=
  max (21 - deepStart w) (min (maxGather w) (21 - parallelLog w))

theorem plan (w : Nat) :
    maxGather w = 11 ∧ 10 ≤ deepStart w ∧ deepStart w ≤ 13 ∧
    taskLog w = 21 - deepStart w ∧ 8 ≤ taskLog w ∧ taskLog w ≤ 11 := by
  have a : fit (2^15) = 9 := by decide
  have b : fit (2^17) = 11 := by decide
  have c : fit (2^18) = 12 := by decide
  simp only [taskLog, deepStart, maxGather, parallelLog, a, b, c]
  split <;> split <;> omega

theorem task_geometry (w : Nat) :
    2^taskLog w = 2^(taskLog w - 7) * 128 ∧
    2^(21 - taskLog w) * 2^(taskLog w - 7) = 16384 := by
  obtain ⟨_, _, _, _, lo, hi⟩ := plan w
  constructor
  · calc
      2^taskLog w = 2^((taskLog w - 7) + 7) := by congr 1; omega
      _ = _ := by rw [Nat.pow_add]
  · rw [← Nat.pow_add, show 21 - taskLog w + (taskLog w - 7) = 14 by omega]

/-- Every callback block has a single task and local tile. Every
    codeword position has a single callback block and within-block row. -/
theorem callbacks (w : Nat) :
    Packed.Exact (fun s : Slot => s.1 < 2^(21-taskLog w) ∧ s.2 < 2^(taskLog w-7))
      (atSlot (2^(taskLog w-7))) (locate (2^(taskLog w-7))) 16384 ∧
    Packed.Exact (fun s : Slot => s.1 < 16384 ∧ s.2 < 128)
      (atSlot 128) (locate 128) (2^21) := by
  refine ⟨?_, whole_tiles 128 16384 (by decide)⟩
  rw [← (task_geometry w).2]
  exact whole_tiles _ _ (Nat.pow_pos (by decide))

theorem callback_shape (w : Nat) (s : Slot)
    (hs : s.1 < 2^(21-taskLog w) ∧ s.2 < 2^(taskLog w-7)) :
    let first := s.1 * 2^taskLog w + s.2 * 128
    first = atSlot (2^(taskLog w-7)) s * 128 ∧
    size 128 (2^taskLog w) s.2 = 128 ∧ first % 128 = 0 ∧ first + 128 ≤ 2^21 ∧
    128 = 2^7 ∧ 2^4 ≤ 128 ∧ 128 % min 128 256 = 0 := by
  have bound := ((callbacks w).1.forward s hs).1
  have h := Nat.mul_le_mul_right 128 (Nat.succ_le_of_lt hs.2)
  rw [Nat.succ_mul] at h
  dsimp only
  rw [(task_geometry w).1, ← Nat.mul_assoc, ← Nat.add_mul]
  unfold atSlot at *
  simp only [size]
  exact ⟨trivial, by omega, by omega, by omega, by decide⟩

/-- Word and byte counts of the guarded shape, including the 128-row
    scratch tile. These are logical sizes and do not predict peak RSS. -/
theorem dimensions :
    48 * 2^20 = 50331648 ∧ 49 * 2^20 = 51380224 ∧
    48 * 2^21 * 8 = 768 * 2^20 ∧ 2^21 * 8 = 16 * 2^20 ∧
    49 * 2^21 * 8 = 784 * 2^20 ∧ 56 * 2^21 * 8 = 896 * 2^20 ∧
    128 * 56 * 8 = 57344 ∧ 64 * 8 = 512 := by decide

end Full
end Compact.SplitLanes

namespace Compact.SplitLanes

variable {m n : Nat}

/-- WHIR removes the seven alignment words before sending an opening.
    The remaining 49 words are still in reverse message order. -/
theorem active_word (T : Transform m n) (msg : Words) (q : Fin n) (old : Row)
    (ok : Clean 7 old) (j : Nat) (hj : j < 49) :
    split49 T msg q old (7+j) = T (lane m msg (48-j)) q := by
  obtain ⟨_, head, body⟩ := layout T msg q old ok
  match j with
  | 0 => exact head
  | i+1 =>
    rw [show 7 + (i+1) = 8+i by omega, show 48 - (i+1) = 47 - i by omega]
    exact body ⟨i, by omega⟩

/-- The reversed payload and trailing zero lanes consumed by the
    base opening. Field extension is a separate map on these words. -/
def foldOrder (r : Row) (i : Fin 64) : UInt64 :=
  if i.val < 49 then r (7 + (48 - i.val)) else 0

theorem fold_order (T : Transform m n) (msg : Words) (q : Fin n) (old : Row)
    (ok : Clean 7 old) (i : Fin 64) :
    foldOrder (split49 T msg q old) i =
    if i.val < 49 then T (lane m msg i.val) q else 0 := by
  unfold foldOrder
  split
  · rw [active_word T msg q old ok _ (by omega), show 48-(48-i.val) = i.val by omega]
  · rfl

/-- Little-endian byte within the 64-bit word, for the Intel row image. -/
def byte (x : UInt64) (j : Nat) : UInt8 := (x >>> UInt64.ofNat (8*j)).toUInt8

theorem byte_zero (j : Nat) (h : j < 8) : byte 0 j = 0 := by
  have all : ∀ b : Fin 8, byte 0 b.val = 0 := by decide
  exact all ⟨j,h⟩

def image (r : Row) : Packed.Leaf.Image := fun i => byte (r (i.val / 8)) (i.val % 8)

def payload (T : Transform m n) (msg : Words) (q : Fin n) : Packed.Leaf.Row :=
  fun j b => byte (T (lane m msg (48-j)) q) b

/-- The zero-initialized alignment prefix is followed immediately by
    the 49 active columns. No assumption about a hash function is used. -/
theorem image_eq (T : Transform m n) (msg : Words) (q : Fin n) (old : Row)
    (ok : Clean 7 old) :
    image (split49 T msg q old) = Packed.Leaf.direct (payload T msg q) := by
  funext i
  unfold image Packed.Leaf.direct payload
  split
  next h =>
    rw [(layout T msg q old ok).1 _ h]
    exact byte_zero _ (by omega)
  next h =>
    have active := active_word T msg q old ok (i.val/8 - 7) (by omega)
    rw [show 7 + (i.val/8 - 7) = i.val/8 by omega] at active
    rw [active]

/-- Include the hasher's one common zero block. The 512-byte leaf has
    120 leading zero bytes, followed by 392 bytes of active data. -/
theorem full_leaf (T : Transform m n) (msg : Words) (q : Fin n) (old : Row)
    (ok : Clean 7 old) (i : Fin 512) :
    Packed.Leaf.leaf (image (split49 T msg q old)) i =
    if i.val < 120 then 0 else
      byte (T (lane m msg (48 - (i.val - 120)/8)) q) ((i.val - 120) % 8) := by
  rw [image_eq T msg q old ok, ← Packed.Leaf.same_image Packed.Leaf.initialized]
  exact Packed.Leaf.full_prefix Packed.Leaf.initialized (payload T msg q) i

theorem hash_input {A : Type} (hash : Nat → Packed.Leaf.Image → A)
    (T : Transform m n) (zero : Zeroes T) (msg : Words) (q : Fin n) (old : Row)
    (ok : Clean 7 old) :
    hash Packed.Leaf.zeroBlocks (image (split49 T msg q old)) =
    hash 1 (image (encode T 49 7 msg q)) := by
  have same : image (split49 T msg q old) = image (encode T 49 7 msg q) := by
    funext i
    rw [image, image, split49_eq T zero msg q old ok _ (by omega)]
  rw [same, Packed.Leaf.geometry.1]

end Compact.SplitLanes

/-! The independent lead lane in encode_split_lead. The grouped depth
    is d and the original twiddle table has d+3 rows. Values are raw
    64-bit field elements. Addition is XOR. Multiplication is arbitrary
    but identical on both paths, so this does not assume any field laws. -/
namespace Compact.SplitLanes.Octets

abbrev Product := UInt64 → UInt64 → UInt64
abbrev Table := Nat → Nat → UInt64

/-- Scalar butterfly from butterfly_lanes. Keep the original lower word. -/
def butterfly (mul : Product) (u v t : UInt64) : UInt64 × UInt64 :=
  let next := u ^^^ mul v t
  (next, v ^^^ next)

/-- The octet closure writes the lower sum in the opposite operand order. -/
theorem orientation (mul : Product) (u v t : UInt64) :
    (let x := u ^^^ mul v t; (x, x ^^^ v)) = butterfly mul u v t := by
  exact Prod.ext rfl (UInt64.xor_comm _ _)

def top (h p : Nat) := p / h / 2 * 2 * h + p % h

/-- A layer with half-block length h. The table is addressed by global
    block, and both sides read the same pair from the input snapshot. -/
def pass (mul : Product) (h : Nat) (tw : Words) (x : Words) : Words := fun p =>
  let a := top h p
  let y := butterfly mul (x a) (x (a+h)) (tw (p/h/2))
  if p/h % 2 = 0 then y.1 else y.2

def lane8 (x : Words) (i : Fin 8) : Words := fun r => x (r * 8 + i.val)

theorem coords (h r : Nat) (i : Fin 8) :
    (r*8 + i.val) / (h*8) = r/h ∧
    (r*8 + i.val) % (h*8) = r%h * 8 + i.val := by
  have a : (r*8 + i.val) / (h*8) = r/h := by
    rw [Nat.mul_comm h 8, ← Nat.div_div_eq_div_mul, show (r*8+i.val)/8 = r by omega]
  have b := Nat.div_add_mod' (r*8+i.val) (h*8)
  rw [a, ← Nat.mul_assoc] at b
  have := Nat.div_add_mod' r h
  exact ⟨a, by omega⟩

/-- Reinterpreting eight adjacent words as one row preserves the
    global block, upper and lower addresses, and output orientation. -/
theorem pass_lane (mul : Product) (h : Nat) (tw : Words) (x : Words) (i : Fin 8) :
    lane8 (pass mul (h*8) tw x) i = pass mul h tw (lane8 x i) := by
  funext r
  obtain ⟨a,b⟩ := coords h r i
  have hu : top (h*8) (r*8+i.val) = top h r * 8 + i.val := by
    unfold top
    simp only [a, b, Nat.add_mul, Nat.mul_assoc, Nat.add_assoc]
  have hv : top h r * 8 + i.val + h*8 = (top h r + h) * 8 + i.val := by
    rw [Nat.add_mul]
    omega
  simp only [lane8, pass, hu, hv, a]

/-- Keep table depth separate from buffer depth. In particular the
    packed sweep still reads table row (d+3)-layer-1. -/
def sweep (mul : Product) (tw : Table) (domain depth : Nat) :
    List Nat → Words → Words
  | [], x => x
  | l :: ls, x => sweep mul tw domain depth ls
      (pass mul (2^(depth-l-1)) (tw (domain-l-1)) x)

theorem early (mul : Product) (tw : Table) (d : Nat) (ls : List Nat)
    (ok : ∀ l ∈ ls, l < d) (x : Words) (i : Fin 8) :
    lane8 (sweep mul tw (d+3) (d+3) ls x) i =
    sweep mul tw (d+3) d ls (lane8 x i) := by
  induction ls generalizing x with
  | nil => rfl
  | cons l ls ih =>
    have hl := ok l (by simp)
    have hd : 2^(d+3-l-1) = 2^(d-l-1) * 8 := by
      rw [show d+3-l-1 = (d-l-1)+3 by omega, Nat.pow_add]
    rw [sweep, sweep, ih (fun j h => ok j (List.mem_cons_of_mem l h)), hd, pass_lane]

theorem replicas (d rate : Nat) (hr : rate ≤ d) (msg : Words) (i : Fin 8) :
    lane8 (fun p => msg (p % 2^(d+3-rate))) i =
      fun r => lane8 msg i (r % 2^(d-rate)) := by
  funext r
  have e : 2^(d+3-rate) = 2^(d-rate) * 8 := by
    rw [show d+3-rate = (d-rate)+3 by omega, Nat.pow_add]
  simp only [lane8, e, (coords (2^(d-rate)) r i).2]

/-- The last three layers have half-strides 4, 2 and 1. Each output
    depends only on the eight words of its own octet. -/
def localPass (mul : Product) (h : Nat) (tw : Words) (b : Nat) :=
  pass mul h (fun j => tw (b*(4/h)+j))

theorem confined (mul : Product) (h : Nat) (hh : h = 4 ∨ h = 2 ∨ h = 1)
    (tw : Words) (b : Nat) (x row : Words)
    (eq : ∀ i, i < 8 → row i = x (b*8+i)) (i : Nat) (hi : i < 8) :
    localPass mul h tw b row i = pass mul h tw x (b*8+i) := by
  have facts : top h i < 8 ∧ top h i+h < 8 ∧
      top h (b*8+i) = b*8 + top h i ∧
      (b*8+i)/h/2 = b*(4/h)+i/h/2 ∧ (b*8+i)/h % 2 = i/h % 2 := by
    unfold top
    rcases hh with rfl | rfl | rfl <;> omega
  obtain ⟨ha,hv,hu,hb,ho⟩ := facts
  simp only [localPass, pass, hu, hb, ho, eq _ ha, eq _ hv, Nat.add_assoc]

/-- The twelve (upper,lower,twiddle slot) operations in radix8_schedule. -/
abbrev Op := Nat × Nat × Nat

def schedule : List Op :=
  [(0,4,0), (1,5,0), (2,6,0), (3,7,0),
   (0,2,1), (1,3,1), (4,6,2), (5,7,2),
   (0,1,3), (2,3,4), (4,5,5), (6,7,6)]

def update (mul : Product) (ts : Words) (x : Words) (op : Op) : Words := fun i =>
  let (a,b,k) := op
  if i = a then (butterfly mul (x a) (x b) (ts k)).1
  else if i = b then (butterfly mul (x a) (x b) (ts k)).2
  else x i

def finish (mul : Product) (ts x : Words) := schedule.foldl (update mul ts) x

/-- Breadth-first twiddles from the full table. -/
def ordered (tw : Table) (b k : Nat) :=
  if k = 0 then tw 2 b else if k < 3 then tw 1 (b*2+(k-1)) else if k < 7 then tw 0 (b*4+(k-3)) else 0

def localThree (mul : Product) (tw : Table) (b : Nat) (x : Words) :=
  localPass mul 1 (tw 0) b (localPass mul 2 (tw 1) b (localPass mul 4 (tw 2) b x))

theorem scheduled (mul : Product) (tw : Table) (b : Nat) (x : Words)
    (i : Nat) (hi : i < 8) :
    finish mul (ordered tw b) x i = localThree mul tw b x i := by
  have e : (fun j => tw 2 (b*(4/4)+j)) = (fun j => tw 2 (b+j)) := by simp
  unfold localThree localPass
  rw [e]
  rcases (show i=0 ∨ i=1 ∨ i=2 ∨ i=3 ∨ i=4 ∨ i=5 ∨ i=6 ∨ i=7 by omega) with
    rfl | rfl | rfl | rfl | rfl | rfl | rfl | rfl <;> rfl

def finalThree (mul : Product) (tw : Table) (x : Words) :=
  pass mul 1 (tw 0) (pass mul 2 (tw 1) (pass mul 4 (tw 2) x))

theorem finish_eq (mul : Product) (tw : Table) (b : Nat) (x row : Words)
    (eq : ∀ i, i < 8 → row i = x (b*8+i)) (i : Nat) (hi : i < 8) :
    finish mul (ordered tw b) row i = finalThree mul tw x (b*8+i) := by
  rw [scheduled _ _ _ _ i hi]
  exact confined mul 1 (by decide) _ b _ _
    (confined mul 2 (by decide) _ b _ _ (confined mul 4 (by decide) _ b _ _ eq)) i hi


/-- Complete scalar reference, including replicas of one source message.
    The public guard rate ≤ d leaves at least three layers for the tail. -/
def replicated (d rate : Nat) (msg : Words) : Words :=
  fun p => msg (p % 2^(d+3-rate))

def scalar (mul : Product) (tw : Table) (d rate : Nat) (msg : Words) :=
  sweep mul tw (d+3) (d+3) (List.range' rate (d+3-rate)) (replicated d rate msg)

def groupedRow (mul : Product) (tw : Table) (d rate : Nat) (msg : Words) (b : Nat) : Words :=
  fun i => if hi : i < 8 then
    sweep mul tw (d+3) d (List.range' rate (d-rate))
      (fun r => lane8 msg ⟨i,hi⟩ (r % 2^(d-rate))) b
  else 0

theorem sweep_append (mul : Product) (tw : Table) (domain depth : Nat) (ls rs : List Nat)
    (x : Words) :
    sweep mul tw domain depth (ls ++ rs) x =
      sweep mul tw domain depth rs (sweep mul tw domain depth ls x) := by
  induction ls generalizing x with
  | nil => rfl
  | cons l ls ih => rw [List.cons_append, sweep, sweep, ih]

theorem scalar_eq (mul : Product) (tw : Table) (d rate : Nat) (hr : rate ≤ d)
    (msg : Words) :
    scalar mul tw d rate msg =
      finalThree mul tw (sweep mul tw (d+3) (d+3) (List.range' rate (d-rate))
        (replicated d rate msg)) := by
  have levels : List.range' rate (d+3-rate) =
      List.range' rate (d-rate) ++ [d,d+1,d+2] := by
    rw [show d+3-rate = (d-rate)+3 by omega, ← List.range'_append_1,
      show rate + (d-rate) = d by omega]
    rfl
  rw [scalar, levels, sweep_append]
  simp only [sweep, show d+3-d-1 = 2 by omega, show d+3-(d+1)-1 = 1 by omega,
    show d+3-(d+2)-1 = 0 by omega]
  rfl

theorem grouped_finish (mul : Product) (tw : Table) (d rate : Nat) (hr : rate ≤ d)
    (msg : Words) (b : Nat) (i : Fin 8) :
    finish mul (ordered tw b) (groupedRow mul tw d rate msg b) i.val =
      scalar mul tw d rate msg (b*8+i.val) := by
  rw [scalar_eq mul tw d rate hr]
  refine finish_eq mul tw b _ _ ?_ i.val i.isLt
  intro j hj
  have ok : ∀ l ∈ List.range' rate (d-rate), l < d := by
    intro l hl
    obtain ⟨k,hk,h⟩ := List.mem_range'.mp hl
    omega
  have h := early mul tw d _ ok (replicated d rate msg) ⟨j,hj⟩
  unfold replicated at h
  rw [replicas d rate hr] at h
  rw [groupedRow, dite_eq_left hj]
  exact congrFun h.symm b

/-- Global octet number used by the final twiddle lookup is
    sub * 2^(d-start) + i. Both address maps are bijections. -/
theorem subblocks (d start : Nat) (hs : start ≤ d) :
    Packed.Exact (fun s : Slot => s.1 < 2^start ∧ s.2 < 2^(d-start))
      (atSlot (2^(d-start))) (locate (2^(d-start))) (2^d) ∧
    Packed.Exact (fun s : Slot => s.1 < 2^d ∧ s.2 < 8) (atSlot 8) (locate 8) (2^(d+3)) := by
  constructor
  · have a := whole_tiles (2^(d-start)) (2^start) (Nat.pow_pos (by decide))
    rw [← Nat.pow_add, show start + (d-start) = d by omega] at a
    exact a
  · rw [Nat.pow_add]
    exact whole_tiles 8 (2^d) (by decide)


/-! The radix-8 lookup shortcut. A normalized basis row has a leading
    entry at offset zero. The twiddle is the XOR of selected entries
    beginning at offset one. No agreement of the Rust byte tables is assumed
    here. They still need separate correspondence to this specification. -/

def span (basis : Words) : Nat → Nat → UInt64
  | 0, _ => 0
  | n+1, k =>
    let high := span (fun i => basis (i+1)) n (k/2)
    if k%2 = 0 then high else high ^^^ basis 0

def table (d : Nat) (basis : Table) : Table :=
  fun r => span (fun i => basis r (i+1)) (d+3-r-1)

private theorem even (v : Words) (n k : Nat) :
    span v (n+1) (k*2) = span (fun i => v (i+1)) n k := by
  rw [span, show k*2/2 = k by omega, ite_eq_left (by omega)]

private theorem odd (v : Words) (n k : Nat) :
    span v (n+1) (k*2+1) = span v (n+1) (k*2) ^^^ v 0 := by
  rw [even, span, show (k*2+1)/2 = k by omega, ite_eq_right (by omega)]

/-- The three lookups and three row offsets in twiddles.rs::radix8
    at layer d of the original depth d+3. -/
def radix8 (d : Nat) (basis : Table) (b : Nat) : Words :=
  let tw := table d basis
  let a := tw 1 (b*2)
  let c := tw 0 (b*4)
  let u := basis 1 1
  let v := basis 0 1
  let w := basis 0 2
  fun k => match k with
  | 0 => tw 2 b
  | 1 => a
  | 2 => a ^^^ u
  | 3 => c
  | 4 => c ^^^ v
  | 5 => c ^^^ w
  | 6 => c ^^^ v ^^^ w
  | _ => 0

theorem radix8_eq (d : Nat) (basis : Table) (b : Nat) :
    radix8 d basis b = ordered (table d basis) b := by
  let tw := table d basis
  have a : tw 1 (b*2+1) = tw 1 (b*2) ^^^ basis 1 1 :=
    odd (fun i => basis 1 (i+1)) d b
  have c1 : tw 0 (b*4+1) = tw 0 (b*4) ^^^ basis 0 1 := by
    rw [show b*4 = b*2*2 by omega]
    exact odd (fun i => basis 0 (i+1)) (d+1) (b*2)
  have c2 : tw 0 (b*4+2) = tw 0 (b*4) ^^^ basis 0 2 := by
    change span (fun i => basis 0 (i+1)) (d+2) (b*4+2) =
      span (fun i => basis 0 (i+1)) (d+2) (b*4) ^^^ _
    rw [show b*4+2 = (b*2+1)*2 by omega, show b*4 = b*2*2 by omega, even, even]
    exact odd (fun i => basis 0 (i+1+1)) d b
  have c3 : tw 0 (b*4+3) = tw 0 (b*4) ^^^ basis 0 1 ^^^ basis 0 2 := by
    calc
      _ = tw 0 (b*4+2) ^^^ basis 0 1 := by
        rw [show b*4+3 = (b*2+1)*2+1 by omega, show b*4+2 = (b*2+1)*2 by omega]
        exact odd (fun i => basis 0 (i+1)) (d+1) (b*2+1)
      _ = _ := by rw [c2, UInt64.xor_assoc, UInt64.xor_assoc, UInt64.xor_comm (basis 0 2)]
  funext k
  match k with
  | 0 | 1 | 3 => rfl
  | 2 => exact a.symm
  | 4 => exact c1.symm
  | 5 => exact c2.symm
  | 6 => exact c3.symm
  | k+7 =>
    unfold ordered
    rw [ite_eq_right (by omega), ite_eq_right (by omega), ite_eq_right (by omega)]
    rfl

/-- Executable split-lead model. The early sweep has eight independent
    lanes. Each final octet is processed in the given twelve-step order. -/
def lead (mul : Product) (basis : Table) (d rate : Nat) (msg : Words) : Words := fun q =>
  let b := q/8
  finish mul (radix8 d basis b) (groupedRow mul (table d basis) d rate msg b) (q%8)

theorem lead_eq (mul : Product) (basis : Table) (d rate : Nat) (hr : rate ≤ d)
    (msg : Words) : lead mul basis d rate msg = scalar mul (table d basis) d rate msg := by
  funext q
  have h := grouped_finish mul (table d basis) d rate hr msg (q/8) ⟨q%8, by omega⟩
  dsimp only at h
  rw [Nat.div_add_mod'] at h
  unfold lead
  dsimp only
  rw [radix8_eq]
  exact h


def asTransform (m n : Nat) (f : Words → Words) : Transform m n :=
  fun x q => f (fun k => if h : k < m then x ⟨k,h⟩ else 0) q.val

theorem scalar_zero (mul : Product) (hm : ∀ t, mul 0 t = 0)
    (tw : Table) (d rate m n : Nat) :
    Zeroes (asTransform m n (scalar mul tw d rate)) := by
  have hp (h : Nat) (t : Words) : pass mul h t (fun _ => 0) = fun _ => 0 := by
    funext i
    simp [pass, butterfly, hm]
  have hs (ls : List Nat) :
      sweep mul tw (d+3) (d+3) ls (fun _ => 0) = fun _ => 0 := by
    induction ls with
    | nil => rfl
    | cons l ls ih => rw [sweep, hp, ih]
  funext q
  simp [asTransform, scalar]
  exact congrFun (hs (List.range' rate (d+3-rate))) q.val

/-- The optimized last column and 48 ordinary columns produce the
    same 56 words as transforming the seven zeros and 49 active lanes. -/
theorem install_eq (mul : Product) (hm : ∀ t, mul 0 t = 0) (basis : Table)
    (d rate : Nat) (hr : rate ≤ d) (msg : Words) (q : Fin (2^(d+3)))
    (old : Row) (ok : Clean 7 old) :
    let apply := asTransform (2^(d+3-rate)) (2^(d+3))
    let ref := apply (scalar mul (table d basis) d rate)
    let single := apply (lead mul basis d rate)
    words 56 (install old (extra single msg q) (encode ref 48 0 msg q)) =
      words 56 (encode ref 49 7 msg q) := by
  rw [funext (lead_eq mul basis d rate hr)]
  exact row_eq _ (scalar_zero mul hm _ _ _ _ _) msg q old ok

end Compact.SplitLanes.Octets
