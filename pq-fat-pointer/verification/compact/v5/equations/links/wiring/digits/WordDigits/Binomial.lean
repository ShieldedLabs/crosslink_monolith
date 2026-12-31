module
public import WordDigits.Pascal
@[expose] public section
namespace WordDigits
open Aeneas Aeneas.Std Result ScalarBridge RustEval
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 600000

theorem inner (a : Table) (n j : Idx) (hn : n.val < 64) (pn : 0 < n.val)
    (pj : 0 < j.val) (h : Accurate a n.val j.val) :
    ∃ t, BINOMIAL_loop0_loop0 a n j = ok t ∧ Accurate t (n.val+1) 0 := by
  rw [BINOMIAL_loop0_loop0]
  by_cases lt : j < 24#usize
  · have hj : j.val < 24 := lt
    obtain ⟨k,hk,kv⟩ := pred n pn
    obtain ⟨l,hl,lv⟩ := pred j pj
    have kc : k.val < 64 := by omega
    have lc : l.val < 24 := by omega
    obtain ⟨v,hv,ve⟩ := add a ⟨_,hn⟩ ⟨_,kc⟩ ⟨_,hj⟩ ⟨_,lc⟩ kv lv h
    obtain ⟨j',hj',jv⟩ := QuadStep.inc j (by omega)
    have valid : Accurate (update a ⟨n.val,hn⟩ ⟨j.val,hj⟩ v) n.val j'.val := by
      rw [jv]; exact stable _ _ _ _ h ve
    obtain ⟨t,ht,ha⟩ := inner _ n j' hn pn (by omega) valid
    refine ⟨t,?_,ha⟩
    have check : massert (k < 64#usize) = ok () := by
      have kk : k < 64#usize := kc
      simp [massert,kk]
    rw [ite_eq_left lt,hk,bind_ok,check,bind_ok,hl,bind_ok,ix a k kc,bind_ok,
      ix (RustEval.get a ⟨k.val,kc⟩) l lc,bind_ok,bind_ok,ix (RustEval.get a ⟨k.val,kc⟩) j hj,bind_ok,hv,bind_ok,ix_mut a n hn,bind_ok]
    change Std.bind (Std.Array.update (RustEval.get a ⟨n.val,hn⟩) j v) _ = _
    rw [indexed (RustEval.get a ⟨n.val,hn⟩) j v hj,bind_ok,hj',bind_ok]; exact ht
  · refine ⟨a,ite_eq_right lt,?_⟩
    have h' : ¬j.val < 24 := lt
    intro i s hs
    exact h i s (by omega)
termination_by 24-j.val
decreasing_by omega

theorem outer (a : Table) (n : Idx) (hn : 0 < n.val) (h : Accurate a n.val 0) :
    ∃ t, BINOMIAL_loop0 a n = ok t ∧ Accurate t 64 0 := by
  rw [BINOMIAL_loop0]
  by_cases lt : n < 64#usize
  · have ni : n.val < 64 := lt
    have v := stable a ⟨_,ni⟩ ⟨0,by decide⟩ 1#u64 h (by simp)
    obtain ⟨t,ht,ha⟩ := inner _ n 1#usize ni hn (by decide) v
    obtain ⟨n',hn',nv⟩ := QuadStep.inc n (by omega)
    rw [←nv] at ha
    obtain ⟨z,hz,za⟩ := outer t n' (by omega) ha
    refine ⟨z,?_,za⟩
    rw [ite_eq_left lt,ix_mut _ _ ni,bind_ok]
    change Std.bind (Std.Array.update (RustEval.get a ⟨n.val,ni⟩) 0#usize 1#u64) _ = _
    rw [indexed _ _ _ (by decide),bind_ok]
    change Std.bind (BINOMIAL_loop0_loop0 (update a ⟨_,ni⟩ ⟨0,by decide⟩ 1#u64) n 1#usize) _ = _
    rw [ht,bind_ok,hn',bind_ok];exact hz
  · have ge : ¬ n.val < 64 := lt
    exact ⟨a,ite_eq_right lt,fun i j hij => h i j (by omega)⟩
termination_by 64-n.val
decreasing_by omega

def blank : Table := Std.Array.repeat 64#usize (Std.Array.repeat 24#usize 0#u64)
theorem initial : Accurate (update blank 0 0 1#u64) 1 0 := by
  intro i j h
  have he : i = 0 := Fin.ext (by simp;omega)
  subst i
  by_cases hj : j = 0
  · subst j; simp [cell,update,RustEval.get_put]
  · have hp : 0 < j.val := by exact Nat.pos_of_ne_zero (fun e => hj (Fin.ext e))
    simp [cell,update,RustEval.get_put,hj,blank,get_repeated,Nat.choose_eq_zero_of_lt hp]

theorem table_correct : ∃ t, BINOMIAL = ok t ∧ Accurate t 64 0 := by
  obtain ⟨t,ht,ha⟩ := outer _ 1#usize (by decide) initial
  refine ⟨t,?_,ha⟩
  unfold BINOMIAL
  dsimp only
  rw [ix_mut _ _ (by decide),bind_ok]
  change Std.bind (Std.Array.update (RustEval.get blank ⟨0,by decide⟩) 0#usize 1#u64) _ = _
  rw [indexed _ _ _ (by decide),bind_ok]
  exact ht
end
end WordDigits
