import NttField

/-!
# Where `ntt_twiddle` reads the eval table

The table holds rows of `l`, `l - 1`, ..., `1` words end to end (`evals_len` in ntt.rs).
Row `i` starts at `i*l - i*(i-1)/2`; the kernel computes that in 32-bit arithmetic, where
`i - 1` wraps at `i = 0`. The statements are checked for every `l <= 32`, the host's
assertion, by evaluation.
-/

namespace MetalNtt

/-- Start of row `i` in a table for `l` layers. -/
def rowStart (l i : Nat) : Nat := i * l - i * (i - 1) / 2

/-- `uint start = i * l - (i * (i - 1)) / 2;` as the shader evaluates it. -/
def rowStart32 (l i : BitVec 32) : BitVec 32 := i * l - (i * (i - 1#32)) / 2#32

/-- `uint i = l - layer - 1;` -/
def rowOf32 (l layer : BitVec 32) : BitVec 32 := l - layer - 1#32

/-- The 32-bit expressions give the mathematical row and its start, including at row 0. -/
theorem start32_exact : ∀ l, l < 33 → ∀ layer, layer < l →
    (rowOf32 (BitVec.ofNat 32 l) (BitVec.ofNat 32 layer)).toNat = l - layer - 1 ∧
    (rowStart32 (BitVec.ofNat 32 l) (BitVec.ofNat 32 (l - layer - 1))).toNat =
      rowStart l (l - layer - 1) := by decide +kernel

/-- Rows follow one another: row `i` has `l - i` words, and the last ends the table. -/
theorem rows_chain : ∀ l, l < 33 → ∀ i, i < l →
    rowStart l (i + 1) = rowStart l i + (l - i) := by decide +kernel

theorem rows_end : ∀ l, l < 33 → rowStart l 0 = 0 ∧ rowStart l l = l * (l + 1) / 2 := by
  decide +kernel

/-- Different rows do not overlap. -/
theorem rows_disjoint : ∀ l, l < 33 → ∀ i', i' < l → ∀ i, i < i' →
    rowStart l i + (l - i) ≤ rowStart l i' := by decide +kernel

/-- Every row lies in the table. -/
theorem row_in_table : ∀ l, l < 33 → ∀ i, i < l →
    rowStart l i + (l - i) ≤ l * (l + 1) / 2 := by decide +kernel

/-- The reads of `ntt_twiddle` at `layer`: `evals[start + 1 + j]` for `j < layer`, all in
row `l - layer - 1` after its first word, so inside the `l*(l+1)/2` words the host uploads. -/
theorem twiddle_reads {l layer j : Nat} (hl : l < 33) (hlayer : layer < l) (hj : j < layer) :
    rowStart l (l - layer - 1) < rowStart l (l - layer - 1) + 1 + j ∧
    rowStart l (l - layer - 1) + 1 + j < rowStart l (l - layer - 1) + (l - (l - layer - 1)) ∧
    rowStart l (l - layer - 1) + 1 + j < l * (l + 1) / 2 := by
  have := row_in_table l hl (l - layer - 1) (by omega)
  omega

/-- `ntt_twiddle`: the subset sum of the row's basis values over the bits of `block`. -/
def twiddle (evals : Nat → W) (l layer block : Nat) : W :=
  (List.range layer).foldl
    (fun t j => if block.testBit j then t ^^^ evals (rowStart l (l - layer - 1) + 1 + j) else t) 0#64

end MetalNtt
