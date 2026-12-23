module
import all TapeBufferReader
public import LinksTape.Reverse
/-! Chronological arithmetic starts from the caller's supplied claim,
    which may have been computed only after reversing the point. -/
@[expose] public section
namespace RustLinksTape
open Aeneas Aeneas.Std Result WP alloc.vec FlatProtocol
open Compact.Portable
open FlatProtocol.Algebra (Round fold)
open RustPackDot (value)
open RustWide (ofE toE)
noncomputable section
set_option maxHeartbeats 1500000
set_option maxRecDepth 2300

def advance (s a c r : ops.F192) :=
  ofE (ScalarBridge.roundStep (toE s) ⟨toE a,toE c,toE r⟩)

theorem advance_eq (s a c r : ops.F192) :
    value (advance s a c r) = fold [decoded (a,c,r)] (value s) := by
  rw [advance,value,RustGkrLayer.canonical]
  exact ScalarBridge.fold_correct [⟨toE a,toE c,toE r⟩] (toE s)

theorem fold_more (v : Slice LinkRound) (n : Nat) (i : Usize) (s : ops.F192)
    (count : i.val + n = v.val.length) :
    fold_rounds_loop v s i ⦃ out =>
      value out = fold ((v.val.drop i.val).map decoded) (value s) ⦄ := by
  induction n generalizing i s with
  | zero =>
    have end_ : v.val.length = i.val := by omega
    have stop : ¬ i < v.len := by
      change ¬ i.val < v.len.val
      rw [Slice.len_val]
      change ¬ i.val < v.val.length
      omega
    rw [fold_rounds_loop.eq_def,ite_eq_right stop,spec_ok,← end_,List.drop_length]
    rfl
  | succ n ih =>
    have inside : i.val < v.val.length := by omega
    have go : i < v.len := by
      change i.val < v.len.val
      rw [Slice.len_val]
      exact inside
    obtain ⟨⟨a,c,r⟩,read,selected⟩ := TapeBufferReader.found (Slice.index_usize_spec v i inside)
    obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (by
        have max := v.property
        change i.val + 1 ≤ _
        omega))
    change j.val = i.val + 1 at hj
    rw [fold_rounds_loop.eq_def,ite_eq_left go,read,bind_ok]
    simp only [ops.F192.Insts.CoreOpsArithAddF192F192.add,
      ops.F192.Insts.CoreOpsArithMulF192F192.mul,RustWide.add_ok,RustWide.times_ok,
      bind_ok,RustGkrLayer.canonical,inc]
    apply spec_mono (ih j (advance s a c r) (by omega))
    intro out eq
    rw [eq,hj,advance_eq,List.drop_eq_getElem_cons inside,← selected,List.map_cons]
    rfl

theorem fold_checked (v : Slice LinkRound) (s : ops.F192) :
    fold_rounds v s ⦃ out => value out = fold (v.val.map decoded) (value s) ⦄ := by
  unfold fold_rounds
  exact fold_more v v.val.length 0#usize s (by simp)

end
end RustLinksTape
