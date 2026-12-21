module

public import Launch
public import MetalGrid

/-!
# Numeric arguments of a chain dispatch

Launch is the Aeneas translation of a checked projection of the two
call sites. Buffer identities are abstract handles. The projection
does not execute foreign calls, registration or synchronization.
-/

@[expose] public section
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP
open Launch

namespace MetalChain.Host

set_option maxHeartbeats 1000000

/-- All offsets are bytes. The one-dimensional grid has one thread per row. -/
def binds (c : CommandBuffer) (g : Grid) (input output : U64)
    (src dst : Nat) (cv : Std.Array U32 8#usize) : Prop :=
  c.input = input ∧ c.output = output ∧ c.input_offset.val = src ∧ c.output_offset.val = dst ∧
  c.cv = cv ∧ c.params.blocks.val = g.blocks ∧
  c.params.start.val = (if g.start then 1 else 0) ∧
  c.params.count.val = g.count ∧ c.threads.val = g.count

theorem dispatch (g : Grid) (ctx : Context) (input output : U64)
    (src dst : Usize) (cv : Std.Array U32 8#usize) (blocks : Usize) (start : Bool)
    (count : Usize) (hb : blocks.val = g.blocks) (hs : start = g.start)
    (hc : count.val = g.count) :
    Context.dispatch ctx input src output dst cv blocks start count
      ⦃ c => binds c g input output src.val dst.val cv ⦄ := by
  have hn := g.count_bound
  have hw := g.limit
  have narrow : Usize.max ≤ U64.max := by
    rcases Usize.bounds_eq with h | h <;> scalar_tac
  unfold Context.dispatch
  apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
  intro b hb'
  apply spec_bind (Aeneas.Step.spec_lift _ (fun s => s = core.convert.num.FromU32Bool.from start) rfl)
  intro s hs'
  apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
  intro n hn'
  apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
  intro src' hsrc
  apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
  intro dst' hdst
  apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
  intro len hlen
  simp [binds, hb', hb, hs', hs, hc, hn', hsrc, hdst, hlen,
    core.convert.num.FromU32Bool.from]
  split <;> rfl

/-- A batch starting at leaf first writes that subsection of the digest
buffer while preserving the input view selected by its caller. -/
theorem leaves (g : Grid) (t : Tree) (input : U64) (offset first n : Usize)
    (len : t.leaf.bytes.val = g.blocks * 64) (start : t.leaf.start = g.start)
    (count : n.val = g.count) (fits : first.val * 32 ≤ Usize.max) :
    t.leaves input offset first n
      ⦃ c => binds c g input t.buffers.val[0] offset.val (first.val * 32) t.leaf.cv ⦄ := by
  unfold Tree.leaves
  step as ⟨buf, hbuf⟩
  step as ⟨dst, hdst⟩
  step as ⟨blocks, hb⟩
  have hblocks : blocks.val = g.blocks := by scalar_tac
  have in0 : buf = t.buffers.val[0] := by simpa using hbuf
  have out : dst.val = first.val * 32 := by simpa using hdst
  rw [in0, ← out]
  exact dispatch g _ _ _ _ _ _ _ _ _ hblocks start count

/-- At a parent level the two children are adjacent digests in the first
buffer. Thread count is exactly half the number of children. -/
theorem parents (g : Grid) (t : Tree) (cv : Std.Array U32 8#usize) (nodes : Usize)
    (one : g.blocks = 1) (start : g.start = true) (pairs : nodes.val = g.count * 2) :
    t.parents cv nodes
      ⦃ c => binds c g t.buffers.val[0] t.buffers.val[1] 0 0 cv ⦄ := by
  unfold Tree.parents
  step as ⟨src, hsrc⟩
  step as ⟨dst, hdst⟩
  step as ⟨n, hn⟩
  have count : n.val = g.count := by scalar_tac
  have in0 : src = t.buffers.val[0] := by simpa using hsrc
  have out1 : dst = t.buffers.val[1] := by simpa using hdst
  rw [in0, out1]
  exact dispatch g _ _ _ _ _ _ _ _ _ (by simp [one]) start.symm count

open Blake3Chunk

/-- Read the supplied chaining value in array order. -/
def words (cv : Std.Array U32 8#usize) : CV :=
  Vector.ofFn fun i => cv.val[i.val]'(by simp) |>.bv

/-- Interpretation of the observed command relative to the entire input
buffer. The caller supplies the bytes held by the input handle. -/
def launched (c : CommandBuffer) (data : Bytes) (tid : Nat) : Option CV :=
  if tid < c.threads.val ∧ (Grid.u tid).toNat < c.params.count.val then
    let m := (Grid.u tid * c.params.blocks.bv * 16).toNat
    let row := (data.drop (c.input_offset.val + m * 4)).take (c.params.blocks.val * 64)
    some (run c.params.blocks.val (words c.cv) (c.params.start.val == 1) row)
  else none

theorem execution {c : CommandBuffer} {g : Grid} {input output : U64}
    {src dst : Nat} {cv : Std.Array U32 8#usize}
    (bound : binds c g input output src dst cv) (data : Bytes) (tid : Nat)
    (live : tid < g.count) :
    launched c data tid = g.thread tid (words cv) (data.drop src) := by
  obtain ⟨_, _, hsrc, _, hcv, hb, hs, hn, ht⟩ := bound
  have := g.count_bound
  have rep : (Grid.u tid).toNat = tid := Nat.mod_eq_of_lt (by omega)
  have blocks : c.params.blocks.bv = Grid.u g.blocks := by
    apply BitVec.eq_of_toNat_eq
    change c.params.blocks.val = g.blocks % 2^32
    rw [hb, Nat.mod_eq_of_lt (by have := g.limit; omega)]
  have bit : ((if g.start then 1 else 0 : Nat) == 1) = g.start := by cases g.start <;> decide
  unfold launched
  rw [ht, hn, rep, ite_eq_left ⟨live, live⟩, hcv, blocks, hs, bit, hb, hsrc,
    g.active _ _ _ live]
  change some (run _ _ _ ((data.drop (src + g.base tid * 4)).take _)) = _
  rw [(g.base_eq _ live).1]
  simp only [Grid.row, List.drop_drop, Nat.mul_assoc]

/-- One command has the required outputs for all active threads and
writes no results for inactive threads. The proof is conditional on the
actual input contents, layout and supplied chaining state. -/
def correct (c : CommandBuffer) (g : Grid) (key pre data : Bytes) (src : Nat) : Prop :=
  (∀ tid, tid < g.count → (launched c data tid).map write =
      keyed key (pre ++ g.row (data.drop src) tid)) ∧
  (∀ tid, g.count ≤ tid → launched c data tid = none)

theorem justified {c : CommandBuffer} {g : Grid} {input output : U64}
    {src dst : Nat} {cv : Std.Array U32 8#usize}
    (bound : binds c g input output src dst cv) (key pre data : Bytes) (k : Nat)
    (size : src + g.count * (g.blocks * 64) ≤ data.length)
    (keySize : key.length = 32) (preSize : pre.length = k * 64)
    (single : k + g.blocks ≤ 16) (start : g.start = (k == 0))
    (seed : words cv = resume k (load 8 key) true pre) :
    correct c g key pre data src := by
  constructor
  · intro tid live
    rw [execution bound data tid live, seed]
    apply g.thread_keyed _ _ _ k _ live _ keySize preSize single start
    rw [List.length_drop]
    omega
  · intro tid past
    obtain ⟨_, _, _, _, _, _, _, _, ht⟩ := bound
    unfold launched
    rw [ite_eq_right (by omega)]

/-- The full byte interval of each four-byte store is within the output. -/
def placed (c : CommandBuffer) (g : Grid) (first capacity : Nat) : Prop :=
  ∀ tid j, tid < g.count → j < 8 →
    let addr := c.output_offset.val + Grid.writeIndex tid j * 4
    addr = (first + tid) * 32 + j * 4 ∧ addr + 4 ≤ capacity

theorem write_position {c : CommandBuffer} {g : Grid} {input output : U64}
    {src first capacity : Nat} {cv : Std.Array U32 8#usize}
    (bound : binds c g input output src (first * 32) cv)
    (room : (first + g.count) * 32 ≤ capacity) :
    placed c g first capacity := by
  obtain ⟨_, _, _, offset, _⟩ := bound
  intro tid j live valid
  rw [offset, (g.write_eq _ _ live valid).1]
  simp only
  omega

/-- The projected Rust leaf launch yields the reference output on every
row of a well-shaped, fully backed batch. The output byte capacity keeps
the multiplication by 32 in range for Rust usize. -/
theorem leaves_agree (g : Grid) (t : Tree) (input : U64) (offset first n : Usize)
    (key pre data : Bytes) (k capacity : Nat)
    (len : t.leaf.bytes.val = g.blocks * 64) (start : t.leaf.start = g.start)
    (count : n.val = g.count) (inputSize : offset.val + g.count * (g.blocks * 64) ≤ data.length)
    (room : (first.val + g.count) * 32 ≤ capacity) (fits : capacity ≤ Usize.max)
    (keySize : key.length = 32) (preSize : pre.length = k * 64)
    (single : k + g.blocks ≤ 16) (bit : g.start = (k == 0))
    (seed : words t.leaf.cv = resume k (load 8 key) true pre) :
    t.leaves input offset first n
      ⦃ c => binds c g input t.buffers.val[0] offset.val (first.val * 32) t.leaf.cv ∧
          correct c g key pre data offset.val ∧ placed c g first.val capacity ⦄ := by
  apply spec_mono (leaves g t input offset first n len start count (by omega))
  intro c h
  exact ⟨h, justified h key pre data k inputSize keySize preSize single bit seed,
    write_position h room⟩

/-- The projected Rust parent launch hashes each successive pair of
child digests under the supplied 32-byte node key, with no prefix. -/
theorem parents_agree (g : Grid) (t : Tree) (cv : Std.Array U32 8#usize) (nodes : Usize)
    (key data : Bytes) (capacity : Nat)
    (one : g.blocks = 1) (start : g.start = true) (pairs : nodes.val = g.count * 2)
    (inputSize : nodes.val * 32 ≤ data.length) (room : g.count * 32 ≤ capacity)
    (keySize : key.length = 32) (seed : words cv = load 8 key) :
    t.parents cv nodes
      ⦃ c => binds c g t.buffers.val[0] t.buffers.val[1] 0 0 cv ∧
          correct c g key [] data 0 ∧ placed c g 0 capacity ⦄ := by
  apply spec_mono (parents g t cv nodes one start pairs)
  intro c h
  refine ⟨h, justified h key [] data 0 ?_ keySize rfl (by omega) start seed,
    write_position (first := 0) h (by omega)⟩
  rw [one]
  omega

end MetalChain.Host
