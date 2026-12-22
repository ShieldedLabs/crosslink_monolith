import NttGrid
import NttField

/-!
# `ntt_transpose`: the lane-major message into block 0

A threadgroup turns 32 rows through a tile. Phase one writes tile slot `i` from lane
`i / 32`, row `i % 32`; after the barrier phase two writes row `i / row_words`, lane
`i % row_words` of the output from tile slot `lane * 32 + r`.
-/

namespace MetalNtt

/-- A `for (i = tid; i < n; i += threads)` loop visits each `i < n` from exactly one thread. -/
theorem strided (threads : Nat) (pos : 0 < threads) (i : Nat) :
    ∃ tid k, tid < threads ∧ i = tid + k * threads ∧
      ∀ tid' k', tid' < threads → i = tid' + k' * threads → tid' = tid ∧ k' = k := by
  refine ⟨i % threads, i / threads, Nat.mod_lt i pos, ?_, ?_⟩
  · have := Nat.div_add_mod i threads
    rw [Nat.mul_comm] at this
    omega
  · intro tid' k' lt e
    have m := Nat.mod_lt i pos
    have d := Nat.div_add_mod i threads
    rw [Nat.mul_comm] at d
    have := @pair_inj threads k' tid' (i / threads) (i % threads) lt m (by omega)
    exact ⟨this.2, this.1⟩

/-- Phase one, slot `i` of the tile of threadgroup `tg`. -/
def tile (msg : Nat → W) (rows rowWords pad tg : Nat) (i : Nat) : W :=
  if i / 32 < pad then 0#64 else msg ((rowWords - 1 - i / 32) * rows + tg * 32 + i % 32)

/-- Phase two, step `i`: the output index and the value stored there. -/
def outIndex (rowWords tg i : Nat) : Nat := (tg * 32 + i / rowWords) * rowWords + i % rowWords
def outValue (msg : Nat → W) (rows rowWords pad tg i : Nat) : W :=
  tile msg rows rowWords pad tg ((i % rowWords) * 32 + i / rowWords)

/-- The slot phase two reads was written in phase one (given the barrier): it is below
`row_words * 32`, the range of the first loop, and inside the 128 * 32 tile exactly when
the host's check `row_words <= 128` holds. -/
theorem tile_slot {rowWords i : Nat} (hi : i < rowWords * 32) :
    (i % rowWords) * 32 + i / rowWords < rowWords * 32 ∧
    (rowWords ≤ 128 → (i % rowWords) * 32 + i / rowWords < 128 * 32) := by
  have pos : 0 < rowWords := by
    apply Nat.pos_of_ne_zero; intro z; rw [z] at hi; omega
  have r : i / rowWords < 32 := Nat.div_lt_of_lt_mul hi
  have l : i % rowWords < rowWords := Nat.mod_lt i pos
  have := Nat.mul_le_mul_right 32 (show i % rowWords + 1 ≤ rowWords from l)
  rw [Nat.add_mul] at this
  constructor
  · omega
  · intro cap; omega

/-- What lands in the output: zero in the pad lanes, else message block
`row_words - 1 - lane` at the row, as `transpose_lane_major` in stage.rs writes. -/
theorem out_value (msg : Nat → W) (rows rowWords pad tg : Nat) {i : Nat} (hi : i < rowWords * 32) :
    outValue msg rows rowWords pad tg i =
      if i % rowWords < pad then 0#64
      else msg ((rowWords - 1 - i % rowWords) * rows + (tg * 32 + i / rowWords)) := by
  have r : i / rowWords < 32 := Nat.div_lt_of_lt_mul hi
  have d : ((i % rowWords) * 32 + i / rowWords) / 32 = i % rowWords := by
    rw [Nat.mul_comm, Nat.mul_add_div (by omega), Nat.div_eq_of_lt r, Nat.add_zero]
  have m : ((i % rowWords) * 32 + i / rowWords) % 32 = i / rowWords := by
    rw [Nat.mul_comm, Nat.mul_add_mod_self_left, Nat.mod_eq_of_lt r]
  unfold outValue tile
  rw [d, m, Nat.add_assoc]

/-- The output index is `tg * (32 * row_words) + i`: row `tg * 32 + i / row_words`. -/
theorem out_index (rowWords tg i : Nat) : outIndex rowWords tg i = tg * (32 * rowWords) + i := by
  have := Nat.div_add_mod i rowWords
  unfold outIndex
  rw [Nat.add_mul, Nat.mul_assoc, Nat.mul_comm (i / rowWords)]
  omega

/-- With `rows % 32 = 0` (the host's check) the `rows / 32` threadgroups write every
output word exactly once. -/
theorem out_cover {rows rowWords : Nat} (pos : 0 < rowWords) (whole : rows % 32 = 0) :
    (∀ tg i, tg < rows / 32 → i < rowWords * 32 → outIndex rowWords tg i < rowWords * rows) ∧
    (∀ tg i tg' i', i < rowWords * 32 → i' < rowWords * 32 →
      outIndex rowWords tg i = outIndex rowWords tg' i' → tg = tg' ∧ i = i') ∧
    (∀ w, w < rowWords * rows → ∃ tg i, tg < rows / 32 ∧ i < rowWords * 32 ∧
      outIndex rowWords tg i = w) := by
  obtain ⟨k, hk⟩ := Nat.dvd_of_mod_eq_zero whole
  have kd : rows / 32 = k := by rw [hk, Nat.mul_div_cancel_left _ (by omega)]
  have sz : rowWords * rows = k * (32 * rowWords) := by
    rw [hk, Nat.mul_comm 32 k, Nat.mul_comm rowWords, Nat.mul_assoc]
  have c : 32 * rowWords = rowWords * 32 := Nat.mul_comm ..
  refine ⟨?_, ?_, ?_⟩
  · intro tg i ht hi
    rw [out_index, sz, kd] at *
    have := Nat.mul_le_mul_right (32 * rowWords) (show tg + 1 ≤ k from ht)
    rw [Nat.add_mul, Nat.one_mul] at this
    omega
  · intro tg i tg' i' hi hi' e
    rw [out_index, out_index] at e
    exact pair_inj (by omega) (by omega) e
  · intro w hw
    have p : 0 < 32 * rowWords := by omega
    refine ⟨w / (32 * rowWords), w % (32 * rowWords), ?_, ?_, ?_⟩
    · rw [kd]; apply Nat.div_lt_of_lt_mul; rw [Nat.mul_comm, ← sz]; exact hw
    · rw [← c]; exact Nat.mod_lt w p
    · rw [out_index]
      have := Nat.div_add_mod w (32 * rowWords)
      rw [Nat.mul_comm] at this
      exact this

/-- Every message read is inside the `n_lanes * rows` words of the message, where
`pad = row_words - n_lanes`. -/
theorem msg_read {rows rowWords nLanes lane row : Nat} (hn : nLanes ≤ rowWords)
    (hl : lane < rowWords) (np : ¬lane < rowWords - nLanes) (hr : row < rows) :
    (rowWords - 1 - lane) * rows + row < nLanes * rows := by
  have := Nat.mul_le_mul_right rows (show rowWords - 1 - lane + 1 ≤ nLanes by omega)
  rw [Nat.add_mul, Nat.one_mul] at this
  omega

end MetalNtt
