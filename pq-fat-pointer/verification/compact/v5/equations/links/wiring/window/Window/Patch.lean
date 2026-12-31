module
public import Window.Worker
public import Eval.Kernels
@[expose] public section
namespace RustEval.Window
open Aeneas Aeneas.Std Result ScalarBridge FlatTranspose RustEval.Lookup FatPointer Wiring
noncomputable section

abbrev Columns := Own × Coeff

def stride (k : Lane) : Col := ⟨k.val,by omega⟩

def correction (s : Evaluation) (k : Lane) :=
  Deferred.byBase s.key_weight (RustEval.get s.repeated_key k)

def patch (s : Evaluation) (t : Columns) (k : Lane) : Columns :=
  (bump t.1 (stride k) s.key_diagonal,
   put t.2 (stride k) (Deferred.merge (RustEval.get t.2 (stride k)) (correction s k)))

def adjusted (s : Evaluation) := (List.finRange 4).foldl (patch s) (s.own,s.fixed)

def cell (t : Columns) (b : Col) := (RustEval.get t.1 b,RustEval.get t.2 b)

theorem patch_cell (s : Evaluation) (t : Columns) (b : Col) (k : Lane) :
    cell (patch s t k) b = if b = stride k then
      ((cell t b).1+s.key_diagonal,Deferred.merge (cell t b).2 (correction s k))
    else cell t b := by
  by_cases h : b = stride k <;> simp [cell,patch,bump,get_put,h]

theorem unchanged (s : Evaluation) (b : Col) (xs : List Lane)
    (miss : ∀ i ∈ xs, b ≠ stride i) (t : Columns) :
    cell (xs.foldl (patch s) t) b = cell t b := by
  induction xs generalizing t with
  | nil => rfl
  | cons x xs ih =>
    rw [List.foldl_cons,ih (fun i hi => miss i (by simp [hi])),patch_cell,
      ite_eq_right (miss x (by simp))]

theorem visited (s : Evaluation) (k : Lane) (xs : List Lane)
    (inside : k ∈ xs) (nd : xs.Nodup) (t : Columns) :
    cell (xs.foldl (patch s) t) (stride k) =
      ((cell t (stride k)).1+s.key_diagonal,
        Deferred.merge (cell t (stride k)).2 (correction s k)) := by
  induction xs generalizing t with
  | nil => simp at inside
  | cons x xs ih =>
    rw [List.nodup_cons] at nd
    rcases List.mem_cons.mp inside with hx|hx
    · subst x
      have miss (i : Lane) (hi : i ∈ xs) : stride k ≠ stride i :=
        fun h => nd.1 ((show i = k from Fin.ext (congrArg (fun z : Col => z.val) h.symm)) ▸ hi)
      rw [List.foldl_cons,unchanged _ _ _ miss,patch_cell,ite_eq_left rfl]
    · have ne : stride k ≠ stride x := by
        intro he
        have e : k = x := Fin.ext (congrArg (fun z : Col => z.val) he)
        exact nd.1 (e ▸ hx)
      rw [List.foldl_cons,ih hx nd.2,patch_cell,ite_eq_right ne]

theorem adjusted_eq (s : Evaluation) (b : Col) :
    RustEval.get (adjusted s).1 b = (accounts s).own b ∧
    Deferred.finish (RustEval.get (adjusted s).2 b) = (accounts s).fixed b := by
  change (cell (adjusted s) b).1 = _ ∧ Deferred.finish (cell (adjusted s) b).2 = _
  by_cases hb : b.val < 4
  · let k : Lane := ⟨b.val,hb⟩
    have he : b = stride k := rfl
    have hv := visited s k (List.finRange 4) (by simp) (List.nodup_finRange _) (s.own,s.fixed)
    rw [adjusted,he,hv]
    have ek : keyFixed s (stride k) = s.key_weight * embed (RustEval.get s.repeated_key k) := by
      unfold keyFixed
      rw [dite_eq_left (show (stride k).val < 4 from k.isLt)]
      rfl
    have eo : keyOwn s (stride k) = s.key_diagonal := ite_eq_left k.isLt
    simp only [cell,accounts,ek,eo,correction,Deferred.finish_merge,by_base]
    exact ⟨trivial,rfl⟩
  · have miss (i : Lane) (_hi : i ∈ List.finRange 4) : b ≠ stride i := by
      intro h
      exact hb (h.symm ▸ i.isLt)
    rw [adjusted,unchanged _ _ _ miss]
    simp [cell,accounts,keyFixed,keyOwn,hb]
end
end RustEval.Window
