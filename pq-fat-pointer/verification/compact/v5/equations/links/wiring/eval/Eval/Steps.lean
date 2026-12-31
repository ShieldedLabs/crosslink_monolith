module
public import Eval.Ledger
@[expose] public section

namespace RustEval
open Aeneas Aeneas.Std Result ScalarBridge FatPointer Wiring
open scoped FlatTranspose
open Evaluation.Insts.Rust_evalWiring
noncomputable section

variable {r e : Row → E} {xs : Tape} {s : Evaluation}

def batch {n : Nat} (f : Fin n → Word) (k : Nat) (xs : Tape) : Tape :=
  (((List.finRange n).drop k).map f).reverse ++ xs

theorem batch_cons {n : Nat} (f : Fin n → Word) (k : Nat) (h : k < n) (xs : Tape) :
    batch f k xs = batch f (k+1) (f ⟨k,h⟩ :: xs) := by
  unfold batch
  rw [List.drop_eq_getElem_cons (show k < (List.finRange n).length by simpa using h)]
  simp

theorem batch_stop {n : Nat} (f : Fin n → Word) (k : Nat) (h : n ≤ k) (xs : Tape) :
    batch f k xs = xs := by simp [batch,List.drop_eq_nil_of_le (by simpa using h : (List.finRange n).length ≤ k)]

theorem stamp_batch {n : Nat} (f : Fin n → Word) (xs : Tape) (i : Row) (j : Nat)
    (hn : n ≤ 8) (hb : j + n ≤ 18)
    (hf : ∀ k, WireGuard.slot (f k) = (i,⟨j + k.val, by omega⟩)) :
    WireGuard.markSpan (stamped xs) i j n = stamped (batch f 0 xs) := by
  rw [WireGuard.markSpan_fold _ _ _ _ hn (by omega)]
  simp only [stamped, batch,List.drop_zero,List.reverse_append,List.reverse_reverse,
    List.map_append,List.map_map,Function.comp_def,hf,List.foldl_append]

theorem fix_ok (h : Recorded r e xs s) (i j : Idx) (v : U64)
    (hi : i.val < 561) (hj : j.val < 18) :
    ∃ t, apply_fix s i j v = ok t ∧ Recorded r e
      (.fix ⟨i.val,hi⟩ ⟨j.val,hj⟩ (embed v) :: xs) t := by
  obtain ⟨d,hd,gd⟩ := mark_ok s.destinations i j 1#usize hi (by decide) hj
  let a : Row := ⟨i.val,hi⟩
  let b : Col := ⟨j.val,hj⟩
  refine ⟨fixedStep s a b v d,?_,fixed_step h.toAccounts a b v d,?_⟩
  · simp only [apply_fix,Evaluation.Insts.Rust_evalWiring.fix,Destinations.mark,hd,bind_ok,
      ix_mut s.own j hj,ix s.diagonal i hi,ops.F192.Insts.CoreOpsArithAddAssignF192.add_assign,
      ix_mut s.fixed j hj,ix s.random i hi,ops.F192.mul_base_unreduced,
      ops.F192Unreduced.Insts.CoreOpsBitBitXorAssignF192Unreduced.bitxor_assign,
      fixedStep,setFixed]
    split <;> rfl
  · rw [h.tracked] at gd
    have hs := stamp_batch (n := 1) (fun _ => .fix a b (embed v)) xs a j.val (by decide) hj
      (by intro k; have t : k.val = 0 := (by omega); simp only [WireGuard.slot,t,Nat.add_zero]; rfl)
    rw [batch_cons _ _ (by decide),batch_stop _ _ (by decide)] at hs
    exact gd.trans hs

def zeros (i : Row) (first : Nat) (h : first ≤ 12) (k : Fin (12 - first)) : Word :=
  .fix i ⟨first+k.val,by omega⟩ 0

theorem zero_loop_ok {xs : Tape} {s : Evaluation} (h : Accounts r e xs s) (i : Idx) (hi : i.val < 561)
    (first : Nat) (hf : first ≤ 12) (j : Idx) (hj : first ≤ j.val) :
    ∃ a, zero_suffix_loop s.diagonal s.own i j = ok a ∧
      Accounts r e (batch (zeros ⟨i.val,hi⟩ first hf) (j.val-first) xs) {s with own := a} := by
  rw [zero_suffix_loop]
  by_cases c : j < 12#usize
  · have cj : j.val < 12 := c
    have u : j.val < 18 := by omega
    obtain ⟨q,hq,qv⟩ := inc j u
    let b : Col := ⟨j.val,u⟩
    obtain ⟨a,ha,hb⟩ := zero_loop_ok (zero_step h ⟨i.val,hi⟩ b) i hi first hf q (by omega)
    refine ⟨a,?_,?_⟩
    · simp only [ite_eq_left c,ix_mut s.own j u,ix s.diagonal i hi,bind_ok,hq,
        ops.F192.Insts.CoreOpsArithAddAssignF192.add_assign]
      exact ha
    · rw [batch_cons _ _ (by omega)]
      rw [show q.val - first = j.val-first+1 by omega] at hb
      have he : zeros ⟨i.val,hi⟩ first hf ⟨j.val-first, by omega⟩ =
          .fix ⟨i.val,hi⟩ b 0 := by
        unfold zeros
        congr 1
        exact Fin.ext (show first+(j.val-first) = j.val by omega)
      rw [he]
      exact hb
  · have cj : ¬j.val < 12 := c
    rw [batch_stop _ _ (by omega),ite_eq_right c]
    exact ⟨_,rfl,h⟩
termination_by 12 - j.val
decreasing_by omega

theorem zero_ok (h : Recorded r e xs s) (i j : Idx)
    (hi : i.val < 561) (lo : 4 ≤ j.val) (hj : j.val ≤ 12) :
    ∃ t, apply_zero s i j = ok t ∧ Recorded r e
      (batch (zeros ⟨i.val,hi⟩ j.val hj) 0 xs) t := by
  obtain ⟨n,hn,nv,_⟩ := RustYmm.of_spec (UScalar.sub_spec (x := 12#usize) (y := j) hj)
  change n.val = 12 - j.val at nv
  obtain ⟨d,hd,gd⟩ := mark_ok s.destinations i j n hi (by omega) (by omega)
  obtain ⟨a,ha,hb⟩ := zero_loop_ok h.toAccounts i hi j.val hj j le_rfl
  rw [Nat.sub_self] at hb
  refine ⟨{s with own := a, destinations := d},?_,?_,?_⟩
  · simp only [apply_zero,zero_suffix,hn,bind_ok,hd,ha]
  · exact ⟨hb.random,hb.eq,hb.diag,hb.fixed,hb.own,hb.copies⟩
  · rw [h.tracked,nv] at gd
    exact gd.trans (stamp_batch _ _ _ _ (by omega) (by omega) (by intro k; rfl))

def copiesOf (i src : Row) (j n : Nat) (hn : n ≤ 4) (hb : j+n ≤ 18)
    (k : Fin n) : Word :=
  .copy i ⟨j+k.val,by omega⟩ src ⟨k.val,by omega⟩

theorem copy_loop_ok {xs : Tape} {s : Evaluation} (h : Accounts r e xs s)
    (i : Idx) (hi : i.val < 561) (src : Row) (j n : Idx) (hn : n.val ≤ 4)
    (hb : j.val + n.val ≤ 18) (k : Idx) :
    ∃ a b, copy_loop s.diagonal s.own s.copies i j n
      (ops.product (get s.random ⟨i.val,hi⟩) (get s.eq src)) k = ok (a,b) ∧
      Accounts r e (batch (copiesOf ⟨i.val,hi⟩ src j.val n.val hn hb) k.val xs)
        {s with own := a, copies := b} := by
  rw [copy_loop]
  by_cases c : k < n
  · have ck : k.val < n.val := c
    have u : k.val < 4 := by omega
    have ck' : k < 4#usize := u
    have bound : j.val + k.val ≤ UScalar.max .Usize := by scalar_tac
    obtain ⟨l,hl,lv⟩ := RustYmm.of_spec (UScalar.add_spec bound)
    have lj : l.val < 18 := by omega
    obtain ⟨q,hq,qv⟩ := inc k (by omega)
    let col : Col := ⟨j.val+k.val,by omega⟩
    let lane : Lane := ⟨k.val,u⟩
    obtain ⟨a,b,ha,ab⟩ := copy_loop_ok (copy_step h ⟨i.val,hi⟩ col src lane)
      i hi src j n hn hb q
    refine ⟨a,b,?_,?_⟩
    · simp only [ite_eq_left c,hl,bind_ok,ix_mut s.own l lj,ix s.diagonal i hi,
        ops.F192.Insts.CoreOpsArithAddAssignF192.add_assign,(massert_ok _).mpr ck',
        ix_mut s.copies k u,ix_mut (n := 18#usize) (T := Deferred.Acc) _ l lj,
        ops.F192Unreduced.Insts.CoreOpsBitBitXorAssignF192Unreduced.bitxor_assign,hq]
      have lc : (⟨l.val,lj⟩ : Col) = col := Fin.ext lv
      rw [lc]
      exact ha
    · rw [batch_cons _ _ ck]
      rw [qv] at ab
      exact ab
  · have ck : ¬ k.val < n.val := c
    rw [batch_stop _ _ (by omega),ite_eq_right c]
    exact ⟨_,_,rfl,h⟩
termination_by n.val - k.val
decreasing_by omega

theorem copy_ok (h : Recorded r e xs s) (i j src n : Idx)
    (hi : i.val < 561) (hs : src.val < 561) (hn : n.val ≤ 4) (hb : j.val+n.val ≤ 18) :
    ∃ t, apply_copy s i j src n = ok t ∧ Recorded r e
      (batch (copiesOf ⟨i.val,hi⟩ ⟨src.val,hs⟩ j.val n.val hn hb) 0 xs) t := by
  obtain ⟨d,hd,gd⟩ := mark_ok s.destinations i j n hi (by omega) hb
  obtain ⟨a,b,ha,ab⟩ := copy_loop_ok h.toAccounts i hi ⟨src.val,hs⟩ j n hn hb 0#usize
  refine ⟨{s with own := a, copies := b, destinations := d},?_,?_,?_⟩
  · simp only [apply_copy,Evaluation.Insts.Rust_evalWiring.copy,ix s.random i hi,
      ix s.eq src hs,bind_ok,hd,ops.F192.mul_unreduced,ha]
    rfl
  · exact ⟨ab.random,ab.eq,ab.diag,ab.fixed,ab.own,ab.copies⟩
  · rw [h.tracked] at gd
    exact gd.trans (stamp_batch _ _ _ _ (by omega) hb (by intro k; rfl))

end
end RustEval
