module
public import RustPaths
public import ReaderDecode

/-! Enumerate the exact seats read by the v5 bitmap scanner. -/
@[expose] public section
namespace Compact.Portable.PathCount
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP
open FlatSpec

set_option maxHeartbeats 900000

abbrev Bitmap := Aeneas.Std.Array U32 32#usize

def bit (b : Bitmap) (i : Nat) : Bool :=
  if h : i < 1024 then
    (b.val[i/32]'(by rw [b.property]; scalar_tac)).val.testBit (i%32)
  else false

theorem selected (b : Bitmap) (i : Usize) :
    RustPaths.selected b i ⦃ x => x = bit b i.val ⦄ := by
  unfold RustPaths.selected
  split
  · have hi : i.val < 1024 := by scalar_tac
    step as ⟨q,hq⟩
    step as ⟨x,hx⟩
    step as ⟨r,hr⟩
    step as ⟨y,hy⟩
    step as ⟨z,hz⟩
    simp [bit, hi, show z = 1#u32 ↔ z.val = 1 from
      ⟨by rintro rfl; rfl, fun h => UScalar.eq_of_val_eq h⟩,
      hz, UScalar.val_and, Nat.and_one_is_mod, hy, hr, hx, hq,
      Nat.testBit_eq_decide_div_mod_eq, Nat.shiftRight_eq_div_pow]
  · have hi : ¬ i.val < 1024 := by scalar_tac
    simp [spec_ok, bit, hi]

def marked (b : Bitmap) (start stop : Nat) : List Nat :=
  (List.range' start (stop - start)).filter (bit b)

theorem length_le (b : Bitmap) (i n : Nat) :
    (marked b i n).length ≤ n - i := by
  simpa [marked] using List.length_filter_le (bit b) (List.range' i (n-i))

theorem cons (b : Bitmap) (i n : Nat) (h : i < n) :
    marked b i n = if bit b i then i :: marked b (i+1) n else marked b (i+1) n := by
  unfold marked
  rw [show n-i = n-(i+1)+1 by omega, List.range'_succ, List.filter_cons]

theorem loop (b : Bitmap) (n i k : Usize) (hn : n.val ≤ 1024) (hi : i.val ≤ n.val)
    (hk : k.val ≤ i.val) :
    RustPaths.count_loop b n i k ⦃ x => x.val = k.val + (marked b i.val n.val).length ⦄ := by
  rw [RustPaths.count_loop]
  split
  · have lt : i.val < n.val := by scalar_tac
    rw [cons b _ _ lt]
    apply spec_bind (selected b i)
    intro x hx
    subst x
    split
    · step as ⟨k',hk'⟩
      step as ⟨i',hi'⟩
      apply spec_mono (loop b n i' k' hn (by scalar_tac) (by scalar_tac))
      intro a ha
      simp only [List.length_cons, hi'] at *
      omega
    · simp only [bind_ok]
      step as ⟨i',hi'⟩
      apply spec_mono (loop b n i' k hn (by scalar_tac) (by scalar_tac))
      intro a ha
      simp [ha, hi']
  · have eq : n.val = i.val := by scalar_tac
    simp [spec_ok, marked, eq]
termination_by n.val - i.val
decreasing_by all_goals scalar_tac

theorem count (b : Bitmap) (n : Usize) (hn : n.val ≤ 1024) :
    RustPaths.count b n ⦃ x => x.val = (marked b 0 n.val).length ⦄ := by
  simpa [RustPaths.count] using loop b n 0#usize 0#usize hn (by scalar_tac) (by scalar_tac)

/-- The exact seat enumeration used by FlatProtocol.linkMap. -/
def seats (s : Statement) : List (Fin s.seats.val) :=
  (List.finRange s.seats.val).filter fun i => s.selected i.val

theorem enumerate (f : RustDecode.Fields) (s : Statement) (h : ReaderDecode.Matches f s)
    (hs : s.seats.val ≤ 1024) :
    marked f.bitmap 0 s.seats.val = (seats s).map Fin.val := by
  have range : (List.finRange s.seats.val).map Fin.val = List.range s.seats.val := by
    apply List.ext_getElem
    · simp
    · intro i hi hj
      simp
  unfold marked seats
  rw [Nat.sub_zero, ← List.range_eq_range', ← range, List.filter_map]
  have eq : bit f.bitmap ∘ Fin.val = fun i : Fin s.seats.val => s.selected i.val := by
    funext i
    have hi : i.val < 1024 := Nat.lt_of_lt_of_le i.isLt hs
    simpa [bit, hi] using ReaderDecode.bitmap_selected f s h i.val hi
  rw [eq]

theorem cardinality (s : Statement) : (seats s).length = s.signers.card := by
  have nd : (seats s).Nodup := (List.nodup_finRange _).filter _
  have eq : (seats s).toFinset = s.signers := by
    ext
    simp [seats, Statement.signers]
  rw [← eq, List.toFinset_card_of_nodup nd]

end Compact.Portable.PathCount
