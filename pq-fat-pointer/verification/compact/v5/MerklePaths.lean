module
public import MerklePath
public import MerkleRows

/-! Reconstruct every per-occurrence path from the shared leaf table
    and ordered pair levels saved by the native traversal. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier
open FlatSpec

set_option maxHeartbeats 1200000

def siblings (levels : List (List Node)) (q : Nat) : List Bytes :=
  levels.zipIdx.map fun (nodes,h) => pick nodes ((q >>> h) ^^^ 1)

theorem siblings_cons (nodes : List Node) (rest : List (List Node)) (q : Nat) :
    siblings (nodes :: rest) q = pick nodes (q ^^^ 1) :: siblings rest (q/2) := by
  unfold siblings
  rw [List.zipIdx_cons, List.map_cons, List.zipIdx_succ, List.map_map]
  simp only [Nat.shiftRight_zero, List.cons.injEq, true_and]
  apply List.map_congr_left
  rintro ⟨ns,h⟩ _
  have eq : q >>> (h+1) = (q/2) >>> h := by
    rw [Nat.add_comm, Nat.shiftRight_add, Nat.shiftRight_eq_div_pow q 1, pow_one]
  simp [eq]

theorem siblings_length (levels : List (List Node)) (q : Nat) :
    (siblings levels q).length = levels.length := by simp [siblings]

def paths (words width : Nat) (rows : List Node) (levels : List (List Node))
    (qs : List Nat) : List Path :=
  qs.map fun q => ⟨q,leafWords words width (pick rows q),siblings levels q⟩

theorem order (words width : Nat) (rows : List Node) (levels : List (List Node))
    (qs : List Nat) : (paths words width rows levels qs).map Path.leafIndex = qs := by
  simp [paths, Function.comp_def]

theorem path_at (words width : Nat) (rows : List Node) (levels : List (List Node))
    (qs : List Nat) (k : Nat) (hk : k < qs.length) :
    (paths words width rows levels qs)[k]'(by simp [paths,hk]) =
      ⟨qs[k],leafWords words width (pick rows qs[k]),siblings levels qs[k]⟩ := by
  simp [paths]

theorem images (words width : Nat) (rows : List Node) (levels : List (List Node))
    (qs : List Nat) (wide : Bool) (padding : width = if wide then 64 else words)
    (fits : words ≤ width) (keys : indices rows = positions qs)
    (size : ∀ a ∈ rows, a.2.length = 8*words) :
    (paths words width rows levels qs).map (fun p => encodeWords p.leaf) =
      qs.map (fun q => padded wide words (pick rows q)) := by
  rw [paths,List.map_map]
  apply List.map_congr_left
  intro i hi
  have sorted : Sorted rows := (sorted_iff _).mpr (keys.symm ▸ positions_strict qs)
  have mem : i ∈ indices rows := by rw [keys, mem_positions]; exact hi
  exact (padded_exact words width wide _ (size _ (chosen sorted mem)) padding fits).2

/-- A concrete saved pair uses the already known sibling whenever one
    was available. Only omitted siblings are free inputs. -/
def Fills (r : Request) (p : Branch) : Prop :=
  ∃ y, (r.peer = none ∨ r.peer = some y) ∧ p = orderPair r.number r.value y

theorem filled_keys {rs : List Request} {pairs : List Branch}
    (h : List.Forall₂ Fills rs pairs) :
    pairs.map Branch.index = rs.map (fun r => r.number/2) := by
  induction h with
  | nil => rfl
  | cons h _ ih =>
    obtain ⟨y,_,rfl⟩ := h
    simp only [List.map_cons, ih, orderPair]
    split <;> rfl

private theorem contains (i : Nat) (x y : Bytes) :
    (i,x) ∈ entries (orderPair i x y) ∧ (i ^^^ 1,y) ∈ entries (orderPair i x y) := by
  rw [entries_order]
  split <;> simp

/-- Each known node, including a consumed right sibling, is saved verbatim. -/
theorem saved (xs : List Node) (pairs : List Branch)
    (filled : List.Forall₂ Fills (scan xs) pairs) :
    ∀ a ∈ xs, a ∈ pairs.flatMap entries := by
  match xs with
  | [] => simp
  | [(i,x)] =>
    rw [scan, List.forall₂_cons_left_iff] at filled
    obtain ⟨p,ps,⟨y,_,rfl⟩,_,rfl⟩ := filled
    simp only [List.mem_singleton, forall_eq, List.flatMap_cons, List.mem_append]
    exact Or.inl (contains i x y).1
  | (i,x) :: (j,y) :: rest =>
    rw [scan] at filled
    split at filled
    · rename_i eq
      rw [List.forall₂_cons_left_iff] at filled
      obtain ⟨p,ps,⟨z,hz,rfl⟩,tail,rfl⟩ := filled
      have e : y = z := by simpa using hz
      have pair : j = i ^^^ 1 := by simpa using eq
      subst j
      subst z
      intro a ha
      rw [List.flatMap_cons, List.mem_append]
      rcases List.mem_cons.mp ha with rfl|ha
      · exact Or.inl (contains i x y).1
      rcases List.mem_cons.mp ha with rfl|ha
      · exact Or.inl (contains i x y).2
      exact Or.inr (saved rest ps tail a ha)
    · rw [List.forall₂_cons_left_iff] at filled
      obtain ⟨p,ps,⟨z,_,rfl⟩,tail,rfl⟩ := filled
      intro a ha
      rw [List.flatMap_cons, List.mem_append]
      rcases List.mem_cons.mp ha with rfl|ha
      · exact Or.inl (contains i x z).1
      exact Or.inr (saved ((j,y) :: rest) ps tail a ha)
termination_by xs.length
decreasing_by all_goals simp

end Compact.Portable.MerkleFrontier
