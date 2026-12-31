module
public import Window.Lanes
@[expose] public section
namespace RustEval.Window
open Aeneas Aeneas.Std Result ScalarBridge FlatTranspose FatPointer
noncomputable section

theorem weight_basis (p : List E) (i : Nat) :
    Wiring.eqWeight p i = basis p i := by
  change _ = weight p i
  induction p generalizing i with
  | nil => rfl
  | cons x xs ih =>
    rw [Wiring.eqWeight,ih,weight_cons]
    rfl

theorem low_len (p : List E) (h : 10 ≤ p.length) :
    (weights (p.take 10)).length = 1024 := by
  rw [weights_length,List.length_take_of_le h]
  rfl

theorem high_bound (p : List E) (h : 10 ≤ p.length) (i : Nat) (b : i < 2^p.length) :
    i / 1024 < 2^(p.drop 10).length := by
  have pow : 2^p.length = 2^(p.drop 10).length * 1024 := by
    rw [List.length_drop,show 1024 = 2^10 by rfl,←pow_add,Nat.sub_add_cancel h]
  rw [pow] at b
  omega

def width (s n : Nat) := min (1024 - s%1024) n

theorem indices (s n i : Nat) (h : i ∈ List.range' s (width s n)) :
    s/1024 = i/1024 ∧ s%1024 + (i-s) = i%1024 ∧ i < s+n := by
  obtain ⟨d,hd,e⟩ := List.mem_range'.mp h
  simp only [width,Nat.one_mul] at hd e
  omega

def entry (p : List E) (i : Nat) := (weights p)[i]?.getD zero

def segment (m : Backend) (p : List E) (s n : Nat) :=
  let hi := entry (p.drop 10) (s/1024)
  let low := entry (p.take 10)
  chunks m (fun _ => hi) (fun i => low (s%1024+(i-s))) s (width s n)

theorem segment_ok (m : Backend) (p : List E) (s n : Nat)
    (h : 10 ≤ p.length) (b : s+n ≤ 2^p.length) :
    segment m p s n = ok ((List.range' s (width s n)).map (basis p)) := by
  rw [segment,chunks_eq]
  apply congrArg Result.ok
  apply List.map_congr_left
  intro i hi
  obtain ⟨e1,e2,e3⟩ := indices _ _ _ hi
  have low : i%1024 < 2^(p.take 10).length := by
    rw [←weights_length,low_len p h]; omega
  rw [e1,e2,entry,entry,basis_exact _ _ low,basis_exact _ _ (high_bound p h i (lt_of_lt_of_le e3 b))]
  rw [← weight_basis,← weight_basis]
  exact (Wiring.tiled_correct p h i).trans (weight_basis p i)

def window (m : Backend) (p : List E) (s n : Nat) : Result (List E) :=
  if n = 0 then ok [] else do
    let here ← segment m p s n
    let rest ← window m p (s + width s n) (n - width s n)
    ok (here ++ rest)
termination_by n
decreasing_by unfold width; omega

theorem window_ok (m : Backend) (p : List E) (s n : Nat)
    (h : 10 ≤ p.length) (b : s+n ≤ 2^p.length) :
    window m p s n = ok ((List.range' s n).map (basis p)) := by
  rw [window]
  split
  · subst n; rfl
  · have hw : width s n ≤ n := Nat.min_le_right _ _
    have ih := window_ok m p (s+width s n) (n-width s n) h (by omega)
    rw [segment_ok m p s n h b,bind_ok,ih,bind_ok,←List.map_append,List.range'_append_1,
      Nat.add_sub_of_le hw]
termination_by n
decreasing_by unfold width; omega
end
end RustEval.Window
