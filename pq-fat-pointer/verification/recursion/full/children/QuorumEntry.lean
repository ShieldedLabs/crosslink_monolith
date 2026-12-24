module
public import QuorumRows

@[expose] public section
namespace RustFullQuorum
open Aeneas Aeneas.Std Result WP
open Compact.Full.Quorum (word comparator)
set_option maxRecDepth 2700
set_option maxHeartbeats 1500000

private theorem stake_room (rs : List Row) (wide : ∀ r ∈ rs, stake r < 2^64) :
    total rs ≤ rs.length * (2^64 - 1) := by
  induction rs with
  | nil => simp [total]
  | cons r rs ih =>
    have one := wide r (by simp)
    have rest := ih fun r h => wide r (by simp [h])
    change stake r + total rs ≤ (rs.length+1) * (2^64-1)
    rw [Nat.add_mul]
    omega

def required (st : ops.Statement) (rows : List Row) : Prop :=
  (∀ r ∈ rows, stake r ≠ 0) ∧ 2 * total rows < 3 * selected st 0 rows

open Classical in
/-- Exact success and rejection of the source-projected quorum loop with
    checked arithmetic gates. This covers a single child's own bitmap and
    all its enrolled seats, including zero stake and exactly two thirds. -/
theorem verifies (b : ops.Builder) (st : ops.Statement) (rows : Slice Row)
    (seats : rows.val.length ≤ 1024) (wide : ∀ r ∈ rows.val, stake r < 2^64) :
    quorum b st rows = (if required st rows.val then ok () else fail .panic) := by
  let init := List.replicate 74 false
  let empty : Array ops.W 74#usize := Array.repeat 74#usize 0
  let it : Rows := ⟨⟨rows,0⟩,0#usize⟩
  have itRest : remaining it = rows.val := by simp [remaining,it]
  have view : empty.val = init.map Bool.toNat := by
    simp only [empty,init,Array.repeat_val,List.map_replicate,Bool.toNat_false]
    rfl
  have room := stake_room rows.val wide
  have fits : word init + word init + total (remaining it) < 2^74 := by
    simp only [init,Compact.Full.Quorum.zeros,itRest,Nat.zero_add]
    omega
  have checked := rows_checked b st it empty empty init init view view rfl seats
    (by simpa only [itRest] using wide) fits
  rw [itRest] at checked
  have initIter :
      core.iter.traits.iterator.Iterator.enumerate.trait_default iterator
        ⟨rows,0⟩ = ok it := rfl
  unfold quorum
  rw [ops.Builder.zero,bind_ok,core.slice.Slice.iter,bind_ok,initIter,bind_ok]
  change (do
    let (yes,no) ← quorum_loop0 it b st empty empty
    let borrow ← ops.Builder.zero b
    let answer ← quorum_loop1 b yes no borrow 0#usize
    let one ← ops.Builder.one b
    ops.W.equal answer one) = _
  simp only [bind_tc_eq]
  by_cases positive : ∀ r ∈ rows.val, stake r ≠ 0
  · rw [ite_eq_left positive] at checked
    obtain ⟨a,c,ys,ns,run,av,cv,ysEq,nsEq⟩ := checked
    change word ys = word init + selected st 0 rows.val at ysEq
    change word ns = word init + unselected st 0 rows.val at nsEq
    simp only [init,Compact.Full.Quorum.zeros,Nat.zero_add] at ysEq nsEq
    rw [run,bind_ok,ops.Builder.zero,bind_ok]
    have compare := borrow_loop b a c ys ns av cv 0#usize false
    simp only [show (0#usize).val = 0 by rfl,List.drop_zero,Bool.toNat_false] at compare
    rw [compare,bind_ok,ops.Builder.one,bind_ok,ops.W.equal]
    have yl : ys.length = 74 := by simpa [av] using a.property
    have nl : ns.length = 74 := by simpa [cv] using c.property
    have law := comparator ys ns (yl.trans nl.symm)
    rw [ysEq,nsEq,partition] at law
    have equivalent :
        (Compact.Full.Quorum.borrow (false::ns) (ys ++ [false]) false).toNat = 1 ↔
          required st rows.val := by
      constructor
      · intro h
        exact ⟨positive,law.mp (Bool.toNat_eq_one.mp h)⟩
      · intro h
        exact Bool.toNat_eq_one.mpr (law.mpr h.2)
    simp [equivalent]
  · rw [ite_eq_right positive] at checked
    rw [checked]
    have no : ¬required st rows.val := fun all => positive all.1
    rw [ite_eq_right no]
    simp

end RustFullQuorum
