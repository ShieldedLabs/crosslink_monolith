module

public import MetalCompression

/-!
# Chaining whole 64-byte blocks

One active thread reads a contiguous row. A nonempty, block-aligned
prefix is represented by its chaining value, with the start bit clear.
The final block of the row carries both the end and root bits.
-/

@[expose] public section
namespace MetalChain
open Blake3Chunk

def flags (first last : Bool) : Word :=
  shader.keyed ||| (if first then shader.start else 0) |||
    (if last then shader.stop ||| shader.root else 0)

def run : Nat → CV → Bool → Bytes → CV
  | 0, cv, _, _ => cv
  | n + 1, cv, first, bytes =>
    let next := runCompress cv (load 16 (bytes.take 64)) (flags first (n == 0))
    run n next false (bytes.drop 64)

private theorem flag_values (first : Bool) :
    flags first false = (if first then 16 ||| 1 else 16) ∧
    flags first true = ((if first then 16 ||| 1 else 16) ||| 2 ||| 8) := by
  cases first <;> decide

private theorem full_block (cv : CV) (bytes : Bytes) (flag : Word)
    (size : bytes.length = 64) :
    runCompress cv (load 16 bytes) flag = block cv bytes 0 flag := by
  rw [compress_eq]
  unfold block
  rw [size]
  rfl

/-- Covers the host range of one through eight blocks. The equality with
the stream function also holds for longer streams of complete blocks. -/
theorem run_eq (n : Nat) (cv : CV) (first : Bool) (bytes : Bytes)
    (positive : 0 < n) (size : bytes.length = n * 64) :
    run n cv first bytes = stream cv 16 first bytes 0 := by
  induction n generalizing cv first bytes with
  | zero => omega
  | succ n ih =>
    rw [run, stream]
    simp only
    have full : (bytes.take 64).length = 64 := by
      rw [List.length_take]
      omega
    rw [full_block _ _ _ full]
    by_cases final : n = 0
    · subst n
      have last : bytes.take 64 = bytes := List.take_of_length_le (by omega)
      simp only [run, last, beq_self_eq_true, (flag_values first).2,
        ite_eq_left (show bytes.length ≤ 64 by omega)]
    · rw [ite_eq_right (show ¬ bytes.length ≤ 64 by omega)]
      have more : (n == 0) = false := by simp [final]
      rw [more, (flag_values first).1]
      exact ih _ _ _ (by omega) (by rw [List.length_drop]; omega)

/-- Reference chaining state before a nonempty suffix. These blocks
have no finalisation flags. -/
def resume : Nat → CV → Bool → Bytes → CV
  | 0, cv, _, _ => cv
  | n + 1, cv, first, pre =>
    let next := block cv (pre.take 64) 0 (if first then 16 ||| 1 else 16)
    resume n next false (pre.drop 64)

theorem resume_eq (k : Nat) (cv : CV) (first : Bool) (pre row : Bytes)
    (size : pre.length = k * 64) (hasRow : 0 < row.length) :
    stream cv 16 first (pre ++ row) 0 =
      stream (resume k cv first pre) 16 (first && k == 0) row 0 := by
  induction k generalizing cv first pre with
  | zero =>
    have empty : pre = [] := List.eq_nil_of_length_eq_zero (by omega)
    simp [resume, empty]
  | succ k ih =>
    have enough : 64 ≤ pre.length := by omega
    have more : ¬ (pre ++ row).length ≤ 64 := by rw [List.length_append]; omega
    rw [stream]
    simp only [ite_eq_right more, List.take_append_of_le_length enough,
      List.drop_append_of_le_length enough, resume]
    rw [ih _ false _ (by rw [List.length_drop]; omega)]
    simp

/-- Byte-level result for any whole-block prefix and a nonempty row
within one BLAKE3 chunk. Starting from the supplied chaining value is
equivalent to hashing the entire message with the original key. -/
theorem keyed_eq (key pre row : Bytes) (k n : Nat)
    (keySize : key.length = 32) (preSize : pre.length = k * 64)
    (rowSize : row.length = n * 64) (positive : 0 < n) (single : k + n ≤ 16) :
    some (write (run n (resume k (load 8 key) true pre) (k == 0) row)) =
      keyed key (pre ++ row) := by
  have fits : (pre ++ row).length ≤ 1024 := by rw [List.length_append]; omega
  rw [run_eq _ _ _ _ positive rowSize, keyed, ite_eq_left ⟨keySize, fits, by decide⟩,
    resume_eq k _ _ _ _ preSize (by omega)]
  simp

/-- A single parent uses the key itself and the two child digests in
left-to-right order. -/
theorem parent_eq (key left right : Bytes)
    (keySize : key.length = 32) (lhs : left.length = 32) (rhs : right.length = 32) :
    some (write (run 1 (load 8 key) true (left ++ right))) = keyed key (left ++ right) := by
  exact keyed_eq key [] (left ++ right) 0 1 keySize rfl
    (by rw [List.length_append]; omega) (by decide) (by decide)

end MetalChain
