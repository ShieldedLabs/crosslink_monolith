module
import all TapeBufferReader
public import WhirDomainInverse

/-! Every native row is the next root paired with its computed inverse.
    The table includes the last cardinality slot at index mu. -/
@[expose] public section
namespace Compact.Portable.WhirDomain
open Aeneas Aeneas.Std Result WP alloc.vec WhirGlue RustCheckedDomain
set_option maxHeartbeats 1400000
set_option maxRecDepth 2200
noncomputable section

abbrev Row := U64 × U64
abbrev Rows := Vec Row
def cell (x : U64) : Row := (x,WhirGlue.inverse x)
def cells (n : Nat) : List Row := (roots n).map cell

theorem size (n : Nat) : (cells n).length = n := by
  simp only [cells,List.length_map,roots_size]

theorem shift (i : Usize) (small : i.val < 64) :
    (1#u64 <<< i) = ok (power i.val) := by
  obtain ⟨x,sh,h⟩ := TapeBufferReader.found (U64.ShiftLeft_spec 1#u64 i small)
  have eq : x = power i.val := by
    apply UScalar.eq_of_val_eq
    rw [h.1,Nat.shiftLeft_eq,power_eq _ small]
    change 1 * 2^i.val % U64.size = _
    rw [Nat.one_mul,U64.size,U64.numBits,UScalarTy.U64_numBits_eq,
      Nat.mod_eq_of_lt (Nat.pow_lt_pow_right (by decide) small)]
  rw [sh,eq]

theorem sweep (rows : Rows) (x : U64) (j : Usize) :
    checked_domain.normalizers_loop0_loop0 rows x j =
      ok (((rows.val.drop j.val).map Prod.fst).foldl advance x) := by
  rw [checked_domain.normalizers_loop0_loop0]
  split
  · have pos : j.val < rows.val.length := by assumption
    obtain ⟨z,idx,eq⟩ := TapeBufferReader.found (Vec.index_usize_spec rows j pos)
    obtain ⟨k,inc,hk⟩ := TapeBufferReader.found
      (Usize.add_spec (x := j) (y := 1#usize) (by scalar_tac))
    change k.val = j.val + 1 at hk
    rcases z with ⟨r,u⟩
    rw [List.drop_eq_getElem_cons pos,List.map_cons,List.foldl_cons,←eq,←hk]
    simp only [square_ok,Vec.index_slice_index,idx,bind_ok,uncurry_apply_pair,k_mul,k_add,inc]
    exact sweep rows (advance x r) k
  · have done : rows.val.length ≤ j.val := by scalar_tac
    simp [List.drop_eq_nil_of_le done]
termination_by rows.val.length - j.val
decreasing_by omega

theorem generate (mu : Usize) (rows : Rows) (i : Usize)
    (small : mu.val < 64) (bound : i.val ≤ mu.val + 1) (old : rows.val = cells i.val) :
    ∃ ys, checked_domain.normalizers_loop0 mu rows i = ok ys ∧ ys.val = cells (mu.val+1) := by
  rw [checked_domain.normalizers_loop0]
  split
  · have used : i.val ≤ mu.val := by scalar_tac
    have len : rows.val.length = i.val := by rw [old,size]
    let x := (roots i.val).foldl advance (power i.val)
    have row : checked_domain.normalizers_loop0_loop0 rows (power i.val) 0#usize = ok x := by
      rw [sweep,old,cells]
      simp [cell,List.map_map,Function.comp_def,x]
    obtain ⟨ys,push,eq⟩ := TapeBufferReader.found (Vec.push_spec rows (cell x) (by scalar_tac))
    obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    change j.val = i.val + 1 at hj
    have next : ys.val = cells j.val := by
      rw [eq,old,hj,cells,cells,roots_succ,List.map_append,List.map_singleton]
    obtain ⟨zs,call,done⟩ := generate mu ys j small (by omega) next
    refine ⟨zs,?_,done⟩
    simp only [shift i (by omega),row,chain,bind_ok,← show cell x = (x,WhirGlue.inverse x) from rfl,
      push,inc,call]
  · have done : i.val = mu.val + 1 := by scalar_tac
    exact ⟨rows,rfl,done ▸ old⟩
termination_by mu.val + 1 - i.val
decreasing_by omega

theorem normalizers (mu : Usize) (small : mu.val < 64) :
    ∃ rows, checked_domain.normalizers mu = ok rows ∧ rows.val = cells (mu.val+1) := by
  obtain ⟨n,inc,_⟩ := TapeBufferReader.found
    (Usize.add_spec (x := mu) (y := 1#usize) (by scalar_tac))
  obtain ⟨rows,run,eq⟩ := generate mu (Vec.with_capacity _ n) 0#usize small (Nat.zero_le _) (by
    simp [Vec.with_capacity,cells,roots,triangular])
  refine ⟨rows,?_,eq⟩
  have okWidth : mu < 64#usize := small
  simp only [checked_domain.normalizers,okWidth,massert_True,inc,bind_ok,run]

end
end Compact.Portable.WhirDomain
