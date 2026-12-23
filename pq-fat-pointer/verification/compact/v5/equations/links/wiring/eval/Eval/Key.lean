module
public import Eval.Steps
@[expose] public section

namespace RustEval
open Aeneas Aeneas.Std Result ScalarBridge FatPointer Wiring
open scoped FlatTranspose
open Evaluation.Insts.Rust_evalWiring
noncomputable section

variable {r e : Row → E} {xs : Tape} {s : Evaluation}

def keys (i : Row) (key : Key) (k : Fin 4) : Word :=
  .fix i ⟨k.val,by omega⟩ (embed (get key k))

theorem all_eq (a b : List U64) (h : a.length = b.length) :
    List.allM (fun (x,y) => do let q ← core.cmp.PartialEqU64.ne x y; ok (¬ q)) (a.zip b) =
    ok (decide (a = b)) := by
  induction a generalizing b with
  | nil => cases b <;> simp_all; rfl
  | cons x xs ih =>
    cases b with
    | nil => simp at h
    | cons y ys =>
      have hs : xs.length = ys.length := by simpa using h
      have ih' := ih ys hs
      by_cases he : x = y
      · subst y
        simpa [List.allM_cons, Bind.bind, bind_ok] using ih'
      · have hv : x.val ≠ y.val := fun h => he (UScalar.eq_of_val_eq h)
        simp [List.allM_cons,Bind.bind,bind_ok,he,hv]
        rfl

theorem key_ne (a b : Key) :
    core.array.equality.PartialEqArray.ne core.cmp.PartialEqU64 a b =
    ok (decide (a.val ≠ b.val)) := by
  have h : a.val.length = b.val.length := a.property.trans b.property.symm
  have t := all_eq a.val b.val h
  simp at t
  simp [core.array.equality.PartialEqArray.ne,core.array.equality.PartialEqArray.eq,
    t,Bind.bind,bind_ok]

def splitState (s : Evaluation) := (s.key_weight,s.key_diagonal,s.repeated_key,s.random,
  s.eq,s.diagonal,s.fixed,s.own,s.copies,s.destinations)

theorem key_loop_ok {s : Evaluation} {xs : Tape} (h : Recorded r e xs s) (i : Idx)
    (hi : i.val < 561) (key : Key) (j : Idx) :
    ∃ t, fix_key_loop s.key_weight s.key_diagonal s.repeated_key s.random s.eq s.diagonal
      s.fixed s.own s.copies s.destinations i key j = ok (splitState t) ∧
      Recorded r e (batch (keys ⟨i.val,hi⟩ key) j.val xs) t := by
  rw [fix_key_loop]
  by_cases c : j < 4#usize
  · have cj : j.val < 4 := c
    have u : j.val < 18 := by omega
    obtain ⟨q,hq,qv⟩ := inc j u
    obtain ⟨a,ha,aa⟩ := fix_ok h i j (get key ⟨j.val,cj⟩) hi u
    obtain ⟨t,ht,at'⟩ := key_loop_ok aa i hi key q
    refine ⟨t,?_,?_⟩
    · unfold apply_fix at ha
      simp only [ite_eq_left c,ix key j cj,bind_ok,ha,hq,ht]
    · rw [batch_cons _ _ cj]
      rw [qv] at at'
      exact at'
  · have cj : ¬j.val < 4 := c
    rw [batch_stop _ _ (by omega),ite_eq_right c]
    exact ⟨_,rfl,h⟩
termination_by 4 - j.val
decreasing_by omega

def shared (s : Evaluation) (i : Row) (d : Destinations) :=
  {s with
    key_weight := s.key_weight + get s.random i
    key_diagonal := s.key_diagonal + get s.diagonal i
    destinations := d}

theorem batch_keys (i : Row) (key : Key) (xs : Tape) :
    batch (keys i key) 0 xs =
      keys i key 3 :: keys i key 2 :: keys i key 1 :: keys i key 0 :: xs := by
  rw [batch_cons _ _ (by decide),batch_cons _ _ (by decide),batch_cons _ _ (by decide),
    batch_cons _ _ (by decide),batch_stop _ _ (by decide)]
  rfl

theorem shared_ok (h : Accounts r e xs s) (i : Row) (d : Destinations) :
    Accounts r e (batch (keys i s.repeated_key) 0 xs) (shared s i d) := by
  rw [batch_keys]
  refine ⟨h.random,h.eq,h.diag,?_,?_,h.copies⟩
  · intro b
    have eq := h.fixed b
    by_cases hb : b.val < 4
    · have bb : b = 0 ∨ b = 1 ∨ b = 2 ∨ b = 3 := by simp only [Fin.ext_iff]; norm_num; omega
      rcases bb with rfl|rfl|rfl|rfl <;>
        simp only [stream,keys,←eq,hit,shared,accounts,keyFixed,Fin.ext_iff,h.random,add_mul] <;> norm_num <;>
        rw [← add_assoc, add_comm (_ + _) _] <;> rfl
    · have ne0 : b.val ≠ 0 := by omega
      have ne1 : b.val ≠ 1 := by omega
      have ne2 : b.val ≠ 2 := by omega
      have ne3 : b.val ≠ 3 := by omega
      simp only [stream,keys,←eq,hit,shared,accounts,keyFixed,Fin.ext_iff]; norm_num [hb,ne0,ne1,ne2,ne3]
  · intro b
    have eq := h.own b
    by_cases hb : b.val < 4
    · have bb : b = 0 ∨ b = 1 ∨ b = 2 ∨ b = 3 := by simp only [Fin.ext_iff]; norm_num; omega
      rcases bb with rfl|rfl|rfl|rfl <;>
        simp only [stream,keys,←eq,hit,shared,accounts,keyOwn,Fin.ext_iff,h.diag] <;> norm_num <;> rw [← add_assoc, add_comm (_ + _) _]
    · have ne0 : b.val ≠ 0 := by omega
      have ne1 : b.val ≠ 1 := by omega
      have ne2 : b.val ≠ 2 := by omega
      have ne3 : b.val ≠ 3 := by omega
      simp only [stream,keys,←eq,hit,shared,accounts,keyOwn,Fin.ext_iff]; norm_num [hb,ne0,ne1,ne2,ne3]

theorem key_ok (h : Recorded r e xs s) (i : Idx) (hi : i.val < 561) (key : Key) :
    ∃ t, apply_key s i key = ok t ∧ Recorded r e (batch (keys ⟨i.val,hi⟩ key) 0 xs) t := by
  simp only [apply_key,fix_key,key_ne,bind_ok,decide_eq_true_eq]
  by_cases b : key.val = s.repeated_key.val
  · have eq := Std.Array.ext key s.repeated_key b
    subst key
    obtain ⟨d,hd,gd⟩ := mark_ok s.destinations i 0#usize 4#usize hi (by decide) (by decide)
    refine ⟨shared s ⟨i.val,hi⟩ d,?_,shared_ok h.toAccounts _ _,?_⟩
    · simp only [ne_eq,not_true_eq_false,ite_false,ix s.random i hi,ix s.diagonal i hi,
        ops.F192.Insts.CoreOpsArithAddAssignF192.add_assign,bind_ok,hd]
      rfl
    · rw [h.tracked] at gd
      apply gd.trans
      apply stamp_batch _ _ _ _ (by decide) (by decide)
      intro k
      simp only [show (0#usize : Idx).val = 0 by rfl,Nat.zero_add]
      rfl
  · obtain ⟨t,ht,ta⟩ := key_loop_ok h i hi key 0#usize
    refine ⟨t,?_,ta⟩
    rw [ite_eq_left b,ht,bind_ok]
    rfl

end
end RustEval
