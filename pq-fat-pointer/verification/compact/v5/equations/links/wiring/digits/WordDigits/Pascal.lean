module
public import WordDigits.Funs
public import NativePlan.Signature
@[expose] public section
namespace WordDigits
open Aeneas Aeneas.Std Result ScalarBridge RustEval
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

abbrev Line := Vec 24#usize U64
abbrev Table := Vec 64#usize Line
abbrev I := Fin 64
abbrev K := Fin 24

def cell (a : Table) (i : I) (j : K) := (RustEval.get (RustEval.get a i) j).val
def Accurate (a : Table) (n k : Nat) :=
  ∀ i : I, ∀ j : K, i.val < n ∨ i.val = n ∧ j.val < k → cell a i j = i.val.choose j.val

def update (a : Table) (i : I) (j : K) (v : U64) : Table :=
  put a i (put (RustEval.get a i) j v)

theorem stable (a : Table) (i : I) (j : K) (v : U64) (h : Accurate a i.val j.val)
    (hv : v.val = i.val.choose j.val) :
    Accurate (update a i j v) i.val (j.val+1) := by
  intro r s hr
  by_cases e : r = i
  · subst r
    by_cases e' : s = j
    · subst s;simpa [cell,update,get_put] using hv
    · have b : s.val ≠ j.val := fun h => e' (Fin.ext h)
      have hp := h i s (by omega)
      simpa [cell,update,get_put,e'] using hp
  · have b : r.val ≠ i.val := fun h => e (Fin.ext h)
    have hp := h r s (by omega)
    simpa [cell,update,get_put,e] using hp

theorem indexed {T : Type} {n : Idx} (a : Vec n T) (i : Idx) (v : T) (hi : i.val < n.val) :
    Std.Array.update a i v = ok (put a ⟨i.val,hi⟩ v) := by
  obtain ⟨t,ht,rfl⟩ := RustYmm.of_spec (Std.Array.update_spec a i v
    (by change i.val < a.val.length; rw [a.property];exact hi))
  rw [ht]
  exact congrArg Result.ok (Std.Array.ext _ _ (by rw [Std.Array.set_val_eq,put,Std.Array.from_val]))

theorem pred (i : Idx) (h : 0 < i.val) :
    ∃ v, i - 1#usize = ok v ∧ i.val = v.val+1 := by
  obtain ⟨t,ht,tv,_⟩ := RustYmm.of_spec (UScalar.sub_spec
    (show (1#usize:Idx).val ≤ i.val from h))
  change t.val = i.val - 1 at tv
  exact ⟨t,ht,by omega⟩

theorem add (a : Table) (n k : I) (j l : K)
    (hn : n.val = k.val+1) (hj : j.val = l.val+1)
    (h : Accurate a n.val j.val) :
    ∃ v, RustEval.get (RustEval.get a k) l + RustEval.get (RustEval.get a k) j = ok v ∧
      v.val = n.val.choose j.val := by
  have hsum : (RustEval.get (RustEval.get a k) l).val +
      (RustEval.get (RustEval.get a k) j).val = n.val.choose j.val := by
    change cell a k l + cell a k j = _
    rw [h _ _ (by omega),h _ _ (by omega),hn,hj,Nat.choose_succ_succ']
  have lim := (Nat.choose_le_two_pow n.val j.val).trans (Nat.pow_le_pow_right
    (by decide) (by omega : n.val ≤ 63))
  obtain ⟨v,hv,ve⟩ := RustYmm.of_spec (UScalar.add_spec
    (show (RustEval.get (RustEval.get a k) l).val + (RustEval.get (RustEval.get a k) j).val
      ≤ UScalar.max .U64 by rw [hsum];exact lim.trans (by scalar_tac)))
  exact ⟨v,hv,ve.trans hsum⟩
end
end WordDigits
