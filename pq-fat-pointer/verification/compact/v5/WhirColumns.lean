module
public import WhirSubspace
public import WhirBatch

/-! Agreement of the induced_weight loop with the polynomial of
    independently specified opening columns. Each query keeps its own
    weight. The point zip truncates the host's one extra subspace value. -/
@[expose] public section
namespace Compact.Portable.WhirGlue
open Aeneas Aeneas.Std ScalarBridge FlatProtocol FlatProtocol.Algebra
open WhirReads WhirBatch WhirPowers
set_option maxHeartbeats 1500000
noncomputable section

def factors (n : Nat) (q : U64) (xs : List E) : List E :=
  List.zipWith (fun x b => plus one (times x (word (1#u64 ^^^ b))))
    xs (coordinates (roots (n+1)) q)

private theorem part {A B C : Type} (f : A → B → C) (xs : List A) (ys : List B) :
    List.zipWith f xs ys = List.zipWith f xs (ys.take xs.length) := by
  induction xs generalizing ys with
  | nil => rfl
  | cons x xs ih =>
    cases ys with
    | nil => rfl
    | cons y ys => exact congrArg (List.cons (f x y)) (ih ys)

private theorem terms (xs : List E) (ys : List U64) :
    (List.zipWith (fun x b => plus one (times x (word (1#u64 ^^^ b)))) xs ys).map scalar =
      List.zipWith (fun x b => 1 ^^^ mul x (1 ^^^ b)) (xs.map scalar) (ys.map (·.val)) := by
  induction xs generalizing ys with
  | nil => rfl
  | cons x xs ih =>
    cases ys with
    | nil => rfl
    | cons y ys =>
      simp only [List.zipWith_cons_cons,List.map_cons,plus_eq,times_scalar,
        word_eq,val_xor,one_scalar,ih]
      rfl

def atColumn (n : Nat) (q : U64) (xs : List E) : E := (factors n q xs).foldl times one

theorem atColumn_eq (n : Nat) (small : n < 64) (q : U64) (xs : List E)
    (len : xs.length = n) :
    scalar (atColumn n q xs) = column (normalizers n) q.val (xs.map scalar) := by
  rw [atColumn,prod_eq,factors,part,terms,len,domain n small]
  rfl

private theorem move (ys : List E) (w x : E) :
    ys.foldl times (times w x) = times w (ys.foldl times x) := by
  induction ys generalizing x with
  | nil => rfl
  | cons a ys ih => rw [List.foldl_cons,List.foldl_cons,times_assoc,ih]

def weighted (n : Nat) (xs : List E) (w : E) (q : U64) : E :=
  (factors n q xs).foldl times w

theorem weighted_eq (n : Nat) (xs : List E) (w : E) (q : U64) :
    weighted n xs w q = times w (atColumn n q xs) := by
  unfold weighted atColumn
  rw [←move,times_one]

def induced (n : Nat) (qs : List U64) (ws xs : List E) : E :=
  (List.zipWith (weighted n xs) ws qs).foldl plus zero

private theorem weighted_sum (n : Nat) (qs : List U64) (xs : List E) (t w acc : E) :
    (List.zipWith (weighted n xs) (series t w qs.length) qs).foldl plus acc =
      plus acc (times w (horner (qs.map (atColumn n · xs)) t)) := by
  induction qs generalizing w acc with
  | nil =>
    change acc = plus acc (times w zero)
    rw [times_zero,plus_zero]
  | cons q qs ih =>
    rw [List.length_cons,series,List.zipWith_cons_cons,List.foldl_cons,weighted_eq,ih,List.map_cons]
    have h (y : E) (ys : List E) : horner (y::ys) t = plus y (times t (horner ys t)) := by
      rw [horner,List.reverse_cons,List.foldl_append,List.foldl_cons,List.foldl_nil,
        plus_comm,times_comm]
      rfl
    rw [h,plus_assoc,times_assoc,times_plus]

theorem induced_eq (n : Nat) (small : n < 64) (qs : Indices) (ws : VectorE) (q : Query)
    (same : indices qs = q.indices) (powers : Powers ws q) (xs : List E) (len : xs.length = n) :
    scalar (induced n qs.val ws.val xs) =
      poly (q.indices.map (column (normalizers n) · (xs.map scalar))) q.mix := by
  obtain ⟨t,ht,hw⟩ := powers
  have size : q.indices.length = qs.val.length := by simp [←same,indices]
  rw [size] at hw
  rw [induced,hw,weighted_sum,one_times,plus_comm,plus_zero,horner_correct,ht,←same]
  simp only [indices,List.map_map,Function.comp_def,atColumn_eq n small _ xs len]

end
end Compact.Portable.WhirGlue
