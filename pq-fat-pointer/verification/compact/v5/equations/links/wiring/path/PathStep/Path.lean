module
public import PathStep.Walk
@[expose] public section
namespace PathStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol
noncomputable section
set_option maxRecDepth 1500

theorem walk_ok {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (prev : Idx) (index base : U64) (shift : U32)
    (key : FlatSpec.Bytes) (hk : matchesKey b.key key)
    (origin h n : Nat) (hx : index.val = origin >>> h)
    (align : 2^(shift.val+4) ∣ base.val) (hs : shift.val ≤ 14) (hh : h+n < 16)
    (hi : index.val < 2^shift.val) (hn : b.next.val+n ≤ 561)
    (hp : prev.val < 561) (record : Recorded r e xs b.sink) :
    ∃ last t, ∃ cs : List Command,
      walk b prev index base shift h n = ok (last,t) ∧
      t.next.val = b.next.val+n ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (remaining key prev.val origin base.val shift.val h n).run (planned b.next xs) =
        (last.val,planned t.next (cs.foldl emit xs)) := by
  induction n generalizing b prev index h xs with
  | zero =>
    refine ⟨prev,b,[],rfl,rfl,rfl,rfl,record,?_⟩
    simp [remaining]; rfl
  | succ n ih =>
    have hn' : b.next.val < 561 := by omega
    have hstep := number_eq (h+1) (by omega)
    obtain ⟨u,as',hu,un,uk,ua,ur,up⟩ := layer_ok b prev index base shift
      (number (h+1)) key hk align hs (by omega) hi hn' hp record
    have hy : (half index).val = origin >>> (h+1) := by
      rw [half_val,hx,Nat.shiftRight_add]
    have bound : (half index).val < 2^shift.val := by
      rw [half_val]
      exact lt_of_le_of_lt (Nat.shiftRight_le _ _) hi
    have keyOk : matchesKey u.key key := uk.symm ▸ hk
    obtain ⟨last,t,bs,ht,tn,tk,ta,tr,tp⟩ := ih u b.next (half index) keyOk
      (h+1) hy (by omega) bound (by omega) hn' ur
    refine ⟨last,t,as' ++ bs,?_,by omega,tk.trans uk,?_,?_,?_⟩
    · rw [walk,hu,bind_ok]; exact ht
    · rw [run_append,ua,bind_ok]; exact ta
    · rw [List.foldl_append]; exact tr
    · rw [hstep,hx,Nat.testBit_shiftRight,Nat.add_zero,← Nat.shiftRight_add] at up
      rw [remaining_cons,up,List.foldl_append]
      exact tp

theorem path_correct {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (prev : Idx) (index base : U64) (shift height : U32)
    (key : FlatSpec.Bytes) (hk : matchesKey b.key key)
    (align : 2^(shift.val+4) ∣ base.val) (hs : shift.val ≤ 14) (hh : height.val < 16)
    (hi : index.val < 2^shift.val) (hn : b.next.val+height.val ≤ 561)
    (hp : prev.val < 561) (record : Recorded r e xs b.sink) :
    ∃ last t, ∃ cs : List Command,
      walk b prev index base shift 0 height.val = ok (last,t) ∧
      t.next.val = b.next.val+height.val ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (Algebra.path key prev.val index.val base.val shift.val height.val).run (planned b.next xs) =
        (last.val,planned t.next (cs.foldl emit xs)) := by
  rw [path_eq]
  exact walk_ok b prev index base shift key hk index.val 0 height.val
    (by simp) align hs (by omega) hi hn hp record
end
end PathStep
