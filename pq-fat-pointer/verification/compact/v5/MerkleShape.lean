module
public import MerkleFrontier

/-! The stronger root guard in the independent reader follows from the
    nonempty, bounded query domain and sparse pairing at every level. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier
open FlatSpec

set_option maxHeartbeats 1000000

def positions (qs : List Nat) : List Nat :=
  (qs.mergeSort (· ≤ ·)).eraseDups

theorem mem_positions (q : Nat) (qs : List Nat) : q ∈ positions qs ↔ q ∈ qs := by
  simp [positions]

private theorem distinct (xs : List Nat) (h : xs.Pairwise (· ≤ ·)) :
    xs.eraseDups.Pairwise (· < ·) := by
  match xs with
  | [] => simp
  | x :: xs =>
    rw [List.eraseDups_cons, List.pairwise_cons]
    obtain ⟨first,rest⟩ := List.pairwise_cons.mp h
    refine ⟨?_,distinct _ (rest.filter _)⟩
    intro y hy
    rw [List.mem_eraseDups, List.mem_filter] at hy
    have ne : y ≠ x := by simpa using hy.2
    exact lt_of_le_of_ne (first y hy.1) (Ne.symm ne)
termination_by xs.length
decreasing_by exact Nat.lt_succ_of_le (List.length_filter_le _ _)

theorem positions_strict (qs : List Nat) :
    (positions qs).Pairwise (· < ·) := by
  apply distinct
  simpa using List.pairwise_mergeSort (le := fun a b : Nat => decide (a ≤ b))
    (by simp; omega) (by simp; omega) qs

def indices (xs : List Node) : List Nat := xs.map Prod.fst

theorem sorted_iff (xs : List Node) :
    Sorted xs ↔ (indices xs).Pairwise (· < ·) := by
  simp [Sorted, indices, List.pairwise_map]

def parentKeys (xs : List Node) : List Nat :=
  (scan xs).map (fun p => p.number / 2)

theorem parent_mem (xs : List Node) (p : Nat) :
    p ∈ parentKeys xs ↔ ∃ i ∈ indices xs, i / 2 = p := by
  match xs with
  | [] => simp [parentKeys, scan, indices]
  | [(i,x)] => simp [parentKeys, scan, indices, eq_comm]
  | (i,x) :: (j,y) :: rest =>
    by_cases eq : j = i ^^^ 1
    · have same : j/2 = i/2 := by simp [eq, Nat.xor_div_two]
      have step : parentKeys ((i,x) :: (j,y) :: rest) = i/2 :: parentKeys rest := by
        simp [parentKeys,scan,eq]
      rw [step, List.mem_cons, parent_mem rest p]
      simp [indices, same, eq_comm]
    · have step : parentKeys ((i,x) :: (j,y) :: rest) = i/2 :: parentKeys ((j,y) :: rest) := by
        rw [parentKeys, scan, ite_eq_right (by simpa using eq)]
        rfl
      rw [step, List.mem_cons, parent_mem ((j,y) :: rest) p]
      simp [indices, eq_comm]
termination_by xs.length
decreasing_by all_goals simp

theorem parent_strict (xs : List Node) (order : Sorted xs) :
    (parentKeys xs).Pairwise (· < ·) := by
  match xs with
  | [] => simp [parentKeys,scan]
  | [(i,x)] => simp [parentKeys,scan]
  | (i,x) :: (j,y) :: rest =>
    obtain ⟨first,more⟩ := List.pairwise_cons.mp order
    obtain ⟨second,tail⟩ := List.pairwise_cons.mp more
    have lt : i < j := first _ (List.mem_cons_self ..)
    by_cases eq : j = i ^^^ 1
    · have step : parentKeys ((i,x) :: (j,y) :: rest) = i/2 :: parentKeys rest := by
        simp [parentKeys,scan,eq]
      rw [step, List.pairwise_cons]
      refine ⟨?_, parent_strict rest tail⟩
      intro p hp
      obtain ⟨k,hk,rfl⟩ := (parent_mem _ _).mp hp
      obtain ⟨z,hz,rfl⟩ := List.mem_map.mp hk
      have gt : j < z.1 := second z hz
      omega
    · have step : parentKeys ((i,x) :: (j,y) :: rest) = i/2 :: parentKeys ((j,y) :: rest) := by
        rw [parentKeys, scan, ite_eq_right (by simpa using eq)]
        rfl
      rw [step, List.pairwise_cons]
      refine ⟨?_, parent_strict ((j,y) :: rest) more⟩
      intro p hp
      obtain ⟨k,hk,rfl⟩ := (parent_mem _ _).mp hp
      obtain ⟨z,hz,rfl⟩ := List.mem_map.mp hk
      have ge : j ≤ z.1 := by
        rcases List.mem_cons.mp hz with rfl | hz
        · exact Nat.le_refl _
        · exact Nat.le_of_lt (second _ hz)
      have diff := mt (paired lt).mpr eq
      omega
termination_by xs.length
decreasing_by all_goals simp

structure Frontier (d : Nat) (xs : List Node) : Prop where
  strict : Sorted xs
  nonempty : (indices xs) ≠ []
  inside : ∀ i ∈ indices xs, i < 2^d

theorem selected {d : Nat} {xs : List Node} {qs : List Nat}
    (eq : indices xs = positions qs) (nonempty : qs ≠ [])
    (inside : ∀ i ∈ qs, i < 2^d) : Frontier d xs := by
  constructor
  · rw [sorted_iff,eq]
    exact positions_strict qs
  · intro empty
    obtain ⟨q,hq⟩ := List.exists_mem_of_ne_nil qs nonempty
    have mem := (mem_positions q qs).mpr hq
    rw [← eq, empty] at mem
    contradiction
  · rw [eq]
    exact fun i hi => inside i ((mem_positions ..).mp hi)

theorem next {d : Nat} {xs ys : List Node}
    (h : Frontier (d+1) xs) (eq : indices ys = parentKeys xs) : Frontier d ys := by
  constructor
  · rw [sorted_iff,eq]
    exact parent_strict xs h.strict
  · intro empty
    obtain ⟨i,hi⟩ := List.exists_mem_of_ne_nil _ h.nonempty
    have mem := (parent_mem xs (i/2)).mpr ⟨i, hi, rfl⟩
    rw [← eq, empty] at mem
    contradiction
  · rw [eq]
    intro p hp
    obtain ⟨i,hi,rfl⟩ := (parent_mem xs p).mp hp
    have lt := h.inside i hi
    rw [pow_succ] at lt
    omega

theorem singleton {xs : List Node} (h : Frontier 0 xs) : ∃ x, xs = [(0,x)] := by
  obtain ⟨ord,nonempty,inside⟩ := h
  cases xs with
  | nil => contradiction
  | cons a xs =>
    obtain ⟨i,x⟩ := a
    have small : i < 1 := inside i (by simp [indices])
    cases xs with
    | nil => exact ⟨x, by rw [show i = 0 by omega]⟩
    | cons b rest =>
      have small' : b.1 < 1 := inside b.1 (by simp [indices])
      have lt : i < b.1 := (List.pairwise_cons.mp ord).1 _ (List.mem_cons_self ..)
      omega

/-- Native checked mode compares every remaining digest. For the actual
    final frontier this is exactly the singleton-zero test. -/
theorem root_guard {xs : List Node} (h : Frontier 0 xs) (root : Bytes) :
    xs.all (fun p => p.2 == root) = (xs == [(0,root)]) := by
  obtain ⟨x,rfl⟩ := singleton h
  simp

end Compact.Portable.MerkleFrontier
