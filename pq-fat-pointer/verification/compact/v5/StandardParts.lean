module

public import StandardRoster

/-! Input bytes can straddle the statement, roster or hint boundaries.
The implementation copies at most one block at a time. -/

@[expose] public section
namespace Compact.Portable.Standard
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol

set_option maxHeartbeats 2000000
set_option maxRecDepth 4096

abbrev Parts := Slice U8 × Slice U8 × Slice U8

def contents (p : Parts) : Bytes := bytes p.1 ++ (bytes p.2.1 ++ bytes p.2.2)

@[simp] theorem total (a b c : Slice U8) :
    (contents (a,b,c)).length = a.val.length + (b.val.length + c.val.length) := by
  simp [contents]

def span (p : Parts) (start len : Nat) : Bytes := ((contents p).drop start).take len

theorem span_size (p : Parts) (start len : Nat)
    (fits : start + len ≤ (contents p).length) : (span p start len).length = len := by
  simp [span, Nat.min_eq_left (by omega : len ≤ (contents p).length - start)]

private theorem left_loop (len n : Usize) (cap : len.val ≤ 1048576)
    (j : Nat) (pow : n.val = 2^j) (valid : 1024 * n.val < len.val) :
    RustRoster.left_chunks_loop len n ⦃ v => v.val = 2^((len.val - 1)/1024).log2 ⦄ := by
  rw [RustRoster.left_chunks_loop]
  step as ⟨twice,eq⟩
  split
  · have small : 2048 * n.val < len.val := by scalar_tac
    step as ⟨k,hk⟩
    apply left_loop len k cap (j+1) (by rw [hk, pow_succ, pow])
    omega
  · have large : len.val ≤ 2048 * n.val := by scalar_tac
    have exact_log : ((len.val-1)/1024).log2 = j := by
      rw [Nat.log2_eq_iff (by omega), pow_succ, ← pow]
      omega
    rw [spec_ok, exact_log, pow]
termination_by len.val - n.val
decreasing_by
  have := Nat.two_pow_pos j
  scalar_decr_tac

theorem left_chunks (len : Usize) (cap : len.val ≤ 1048576) (big : 1024 < len.val) :
    RustRoster.left_chunks len ⦃ v => v.val = 2^((len.val - 1)/1024).log2 ⦄ :=
  left_loop len 1#usize cap 0 rfl big

private def getByte (a b c : Slice U8) (j : Usize) : Result U8 := do
  if j < a.len then Slice.index_usize a j
  else
    let endRows ← a.len + b.len
    if j < endRows then
      let k ← j - a.len
      Slice.index_usize b k
    else
      let k ← j - a.len
      let m ← k - b.len
      Slice.index_usize c m

private theorem getByte_spec (a b c : Slice U8) (j : Usize)
    (cap : (contents (a,b,c)).length ≤ 1048576)
    (hj : j.val < (contents (a,b,c)).length) :
    getByte a b c j ⦃ x => UInt8.ofBitVec x.bv = (contents (a,b,c))[j.val] ⦄ := by
  have range := hj
  rw [total] at cap range
  unfold contents at hj ⊢
  unfold getByte
  split
  · have h : j.val < a.val.length := by scalar_tac
    step as ⟨x,hx⟩
    rw [List.getElem_append_left (by simpa using h)]
    simp [bytes, hx]
  · have ge : a.val.length ≤ j.val := by scalar_tac
    step as ⟨k,hk⟩
    rw [List.getElem_append_right (by simpa using ge)]
    split
    · have h : j.val - a.val.length < b.val.length := by scalar_tac
      step as ⟨i,hi⟩
      step as ⟨x,hx⟩
      rw [List.getElem_append_left (by simpa using h)]
      simp [bytes, hx, hi]
    · have h : b.val.length ≤ j.val - a.val.length := by scalar_tac
      step as ⟨i,hi⟩
      step as ⟨l,hl⟩
      step as ⟨x,hx⟩
      rw [List.getElem_append_right (by simpa using h)]
      simp [bytes, hx, hi, hl]

private def Copied (p : Parts) (start : Nat) (buf : Children) (i : Nat) : Prop :=
  ∀ j, j < i → ∀ (left : j < (bytes buf.to_slice).length)
    (right : start + j < (contents p).length), (bytes buf.to_slice)[j] = (contents p)[start + j]

private theorem block_loop (a b c : Slice U8) (start len : Usize) (buf : Children) (i : Usize)
    (cap : (contents (a,b,c)).length ≤ 1048576)
    (fits : start.val + len.val ≤ (contents (a,b,c)).length)
    (size : len.val ≤ 64) (cur : i.val ≤ len.val)
    (done : Copied (a,b,c) start.val buf i.val) :
    RustRoster.block_bytes_loop a b c start len buf i ⦃ z =>
      (bytes z.to_slice).take len.val = span (a,b,c) start.val len.val ⦄ := by
  rw [RustRoster.block_bytes_loop]
  split
  · have hi : i.val < len.val := by scalar_tac
    step as ⟨j,hj⟩
    apply spec_bind (getByte_spec a b c j cap (by omega))
    intro x hx
    apply spec_bind (Array.update_spec _ _ _ (by scalar_tac))
    rintro _ rfl
    step as ⟨next,hn⟩
    apply block_loop a b c start len _ next cap fits size (by omega)
    intro t ht h e
    by_cases eq : t = i.val
    · subst t
      simpa [bytes,Array.set_val_eq,hj] using hx
    · have prev := done t (by omega) (by simp; omega) e
      simpa [bytes,Array.set_val_eq,List.getElem_set,Ne.symm eq] using prev
  · have endAt : i.val = len.val := by scalar_tac
    rw [spec_ok]
    apply List.ext_getElem (by rw [span_size _ _ _ fits]; simp; omega)
    intro j hj _
    have bound : j < len.val := by simp at hj; omega
    simp only [span, List.getElem_take, List.getElem_drop]
    exact done j (by omega) _ _
termination_by len.val - i.val
decreasing_by scalar_decr_tac

theorem block_bytes (p : Parts) (start len : Usize)
    (cap : (contents p).length ≤ 1048576)
    (fits : start.val + len.val ≤ (contents p).length)
    (size : len.val ≤ 64) :
    RustRoster.block_bytes p start len ⦃ z =>
      (bytes z.to_slice).take len.val = span p start.val len.val ⦄ := by
  rcases p with ⟨a,b,c⟩
  apply block_loop a b c start len _ 0#usize cap fits size (Nat.zero_le _)
  intro j h
  exact False.elim (Nat.not_lt_zero _ h)

end Compact.Portable.Standard
