module
public import Std

/-! A sorted vector stores each already visited key once. The binary
    search brackets all keys equal to the next query. -/
@[expose] public section
namespace Compact.Portable.NativeDistinct

abbrev Ordered (xs : List Nat) := xs.Pairwise (· < ·)

structure Band (xs : List Nat) (q lo hi : Nat) : Prop where
  range : lo ≤ hi
  size : hi ≤ xs.length
  lower : ∀ i (h : i < xs.length), i < lo → xs[i] < q
  upper : ∀ i (h : i < xs.length), hi ≤ i → q ≤ xs[i]

theorem Band.start (xs : List Nat) (q : Nat) : Band xs q 0 xs.length :=
  ⟨Nat.zero_le _,Nat.le_refl _,by intros; omega,by intros; omega⟩

theorem Band.raise {xs : List Nat} {q lo hi : Nat} (h : Band xs q lo hi)
    (sorted : Ordered xs) (i : Nat) (inside : i < hi)
    (small : xs[i]'(Nat.lt_of_lt_of_le inside h.size) < q) : Band xs q (i+1) hi := by
  refine ⟨inside,h.size,?_,h.upper⟩
  intro j hj early
  by_cases same : j = i
  · subst j; exact small
  · exact Nat.lt_trans (List.pairwise_iff_getElem.mp sorted j i hj
      (Nat.lt_of_lt_of_le inside h.size) (by omega)) small

theorem Band.lowerTo {xs : List Nat} {q lo hi : Nat} (h : Band xs q lo hi)
    (sorted : Ordered xs) (i : Nat) (early : lo ≤ i) (inside : i < hi)
    (large : q ≤ xs[i]'(Nat.lt_of_lt_of_le inside h.size)) : Band xs q lo i := by
  have ok := Nat.lt_of_lt_of_le inside h.size
  refine ⟨early,Nat.le_of_lt ok,h.lower,?_⟩
  intro j hj late
  by_cases same : j = i
  · subst j; exact large
  · exact Nat.le_trans large (Nat.le_of_lt
      (List.pairwise_iff_getElem.mp sorted i j ok hj (by omega)))

theorem split_insert {α : Type} (xs : List α) (q : α) (i : Nat) (h : i ≤ xs.length) :
    xs.insertIdx i q = xs.take i ++ q :: xs.drop i := by
  induction i generalizing xs with
  | zero => simp
  | succ i ih =>
    cases xs with
    | nil => simp at h
    | cons x xs => simp [ih xs (by simpa using h)]

theorem Band.insert {xs : List Nat} {q i : Nat} (h : Band xs q i i)
    (sorted : Ordered xs) (ne : ∀ hi : i < xs.length, xs[i] ≠ q) :
    Ordered (xs.insertIdx i q) := by
  have before : ∀ a ∈ xs.take i, a < q := by
    intro a ha
    obtain ⟨k,hk,e⟩ := List.mem_iff_getElem.mp ha
    rw [List.getElem_take] at e
    rw [List.length_take] at hk
    rw [← e]
    exact h.lower k _ (by omega)
  have after : ∀ b ∈ xs.drop i, q < b := by
    intro b hb
    obtain ⟨k,hk,e⟩ := List.mem_iff_getElem.mp hb
    rw [List.getElem_drop] at e
    rw [List.length_drop] at hk
    rw [←e]
    have ok : i < xs.length := by omega
    have first : q < xs[i] := by
      have lo := h.upper i ok (Nat.le_refl _)
      have diff := ne ok
      omega
    cases k with
    | zero => exact first
    | succ k =>
      exact Nat.lt_trans first
        (List.pairwise_iff_getElem.mp sorted _ _ ok _ (by omega))
  rw [Ordered,split_insert _ _ _ h.size,List.pairwise_append,List.pairwise_cons]
  refine ⟨List.Pairwise.take sorted,⟨after,List.Pairwise.drop sorted⟩,?_⟩
  intro a ha b hb
  rcases List.mem_cons.mp hb with rfl | other
  · exact before a ha
  · exact Nat.lt_trans (before _ ha) (after _ other)

theorem canonical {xs ys : List Nat} (left : Ordered xs) (right : Ordered ys)
    (same : ∀ q, q ∈ xs ↔ q ∈ ys) : xs = ys :=
  List.Perm.eq_of_pairwise (fun _ _ _ _ l r => Nat.le_antisymm (Nat.le_of_lt l) (Nat.le_of_lt r))
    left right ((List.perm_ext_iff_of_nodup (left.imp (fun lt => Nat.ne_of_lt lt))
      (right.imp (fun lt => Nat.ne_of_lt lt))).mpr same)

end Compact.Portable.NativeDistinct
