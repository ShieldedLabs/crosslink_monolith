module

public import MetalChain

/-!
# Indices for one dispatch of chain

Offsets are relative to the bound input and output regions. The two
regions must be disjoint. Each uint is a little-endian 32-bit word.
-/

@[expose] public section
namespace MetalChain
open Blake3Chunk

structure Grid where
  count : Nat
  blocks : Nat
  start : Bool
  nonempty : 0 < count
  positive : 0 < blocks
  limit : blocks ≤ 8
  capacity : count * blocks * 16 ≤ 2^32

namespace Grid

abbrev u (n : Nat) : Word := BitVec.ofNat 32 n

variable (g : Grid)

theorem count_bound : g.count * 16 ≤ 2^32 := by
  have := Nat.le_mul_of_pos_right g.count g.positive
  have := g.capacity
  omega

private theorem fits (x : Nat) (h : x < 2^32) : (u x).toNat = x :=
  Nat.mod_eq_of_lt h

private theorem product (x y : Nat) (hx : x < 2^32) (hy : y < 2^32)
    (p : x * y < 2^32) :
    (u x * u y).toNat = x * y := by
  rw [BitVec.toNat_mul, fits _ hx, fits _ hy, Nat.mod_eq_of_lt p]

/-- In data + tid * p.blocks * 16, both multiplications use uint. -/
def base (tid : Nat) : Nat := (u tid * u g.blocks * 16).toNat

theorem base_eq (tid : Nat) (live : tid < g.count) :
    g.base tid = tid * g.blocks * 16 ∧
    g.base tid + g.blocks * 16 ≤ g.count * g.blocks * 16 := by
  have room := Nat.mul_le_mul_right g.blocks live
  rw [Nat.succ_mul] at room
  have := g.capacity
  have := g.positive
  have := g.limit
  have := g.count_bound
  have mul : (u tid * u g.blocks).toNat = tid * g.blocks :=
    product _ _ (by omega) (by omega) (by omega)
  have e : g.base tid = tid * g.blocks * 16 := by
    unfold base
    rw [BitVec.toNat_mul, mul, show (16 : Word).toNat = 16 from rfl]
    exact Nat.mod_eq_of_lt (by omega)
  exact ⟨e, by omega⟩

/-- The second offset is computed independently before pointer addition. -/
def readIndex (tid b j : Nat) : Nat := g.base tid + (16 * u b).toNat + j

theorem read_eq (tid b j : Nat) (live : tid < g.count) (bh : b < g.blocks) (jh : j < 16) :
    g.readIndex tid b j = tid * g.blocks * 16 + 16 * b + j ∧
    g.base tid ≤ g.readIndex tid b j ∧
    g.readIndex tid b j < g.base tid + g.blocks * 16 ∧
    g.readIndex tid b j < g.count * g.blocks * 16 := by
  have := g.limit
  have offset : (16 * u b).toNat = 16 * b :=
    product 16 b (by decide) (by omega) (by omega)
  obtain ⟨first, space⟩ := g.base_eq tid live
  unfold readIndex
  rw [offset]
  omega

def writeIndex (tid j : Nat) : Nat := (u tid * 8 + u j).toNat

theorem write_eq (tid j : Nat) (live : tid < g.count) (jh : j < 8) :
    writeIndex tid j = tid * 8 + j ∧ writeIndex tid j < g.count * 8 := by
  have := g.count_bound
  have prod : (u tid * 8).toNat = tid * 8 :=
    product tid 8 (by omega) (by decide) (by omega)
  unfold writeIndex
  rw [BitVec.toNat_add, prod, fits _ (by omega), Nat.mod_eq_of_lt (by omega)]
  exact ⟨rfl, by omega⟩

theorem no_conflict (a b i j : Nat) (ha : a < g.count) (hb : b < g.count)
    (hi : i < 8) (hj : j < 8) (same : writeIndex a i = writeIndex b j) :
    a = b ∧ i = j := by
  rw [(g.write_eq a i ha hi).1, (g.write_eq b j hb hj).1] at same
  omega

theorem covered (q : Nat) (hq : q < g.count * 8) :
    ∃ tid j, tid < g.count ∧ j < 8 ∧ writeIndex tid j = q := by
  have h : q / 8 < g.count := by omega
  have i : q % 8 < 8 := by omega
  exact ⟨q / 8, q % 8, h, i, by rw [(g.write_eq _ _ h i).1]; omega⟩

def row (data : Bytes) (tid : Nat) : Bytes :=
  (data.drop (tid * (g.blocks * 64))).take (g.blocks * 64)

theorem row_size (tid : Nat) (data : Bytes) (live : tid < g.count)
    (size : g.count * (g.blocks * 64) ≤ data.length) :
    (g.row data tid).length = g.blocks * 64 := by
  have room := Nat.mul_le_mul_right (g.blocks * 64) live
  rw [Nat.succ_mul] at room
  unfold row
  rw [List.length_take, List.length_drop, Nat.min_eq_left (by omega)]

/-- No output if the guard returns. Otherwise store the eight words at
the addresses specified by writeIndex. Data is already sliced to the
host's input offset. The output start is relative to the output offset. -/
def thread (tid : Nat) (cv : CV) (data : Bytes) : Option CV :=
  if (u tid).toNat < (u g.count).toNat then
    let bytes := (data.drop (g.base tid * 4)).take ((u g.blocks).toNat * 64)
    some (run (u g.blocks).toNat cv g.start bytes)
  else none

theorem inactive (tid : Nat) (cv : CV) (data : Bytes)
    (representable : tid < 2^32) (past : g.count ≤ tid) :
    g.thread tid cv data = none := by
  have := g.count_bound
  unfold thread
  rw [fits _ representable, fits _ (show g.count < 2^32 by omega), ite_eq_right (by omega)]

theorem active (tid : Nat) (cv : CV) (data : Bytes) (live : tid < g.count) :
    g.thread tid cv data = some (run g.blocks cv g.start (g.row data tid)) := by
  have := g.count_bound
  have := g.limit
  unfold thread row
  rw [fits tid (by omega), fits g.count (by omega), ite_eq_left live, fits g.blocks (by omega),
      (g.base_eq _ live).1]
  simp only [Nat.mul_assoc]

/-- A correct host key, aligned prefix and start bit make each live row
equal to the independent byte-level reference for that message. -/
theorem thread_keyed (key pre data : Bytes) (k tid : Nat)
    (live : tid < g.count) (size : g.count * (g.blocks * 64) ≤ data.length)
    (keySize : key.length = 32) (preSize : pre.length = k * 64)
    (single : k + g.blocks ≤ 16) (start : g.start = (k == 0)) :
    (g.thread tid (resume k (load 8 key) true pre) data).map write =
      keyed key (pre ++ g.row data tid) := by
  rw [g.active _ _ _ live, start]
  exact keyed_eq key pre _ k g.blocks keySize preSize (g.row_size _ _ live size) g.positive single

end Grid
end MetalChain
