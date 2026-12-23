module
public import WordDigits.Scan
@[expose] public section
namespace WordDigits
open Aeneas Aeneas.Std Result ScalarBridge RustEval FatPointer.Wots
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 900000

theorem live_step (xs : List Nat) (d : Nat) :
    live (d+1) xs = remaining d (live d xs) := by
  induction xs with
  | nil => rfl
  | cons x xs ih =>
    rcases lt_trichotomy x d with h|rfl|h
    · simpa [live,Nat.not_le.mpr h,show ¬ d < x by omega] using ih
    · simpa [live,remaining] using ih
    · simpa [live,remaining,h,show d+1 ≤ x by omega,show d ≤ x by omega] using
        congrArg (List.cons x) ih

def Stage (xs rest : List Nat) (d : Nat) (a : Slots) :=
  live d xs = rest ∧ data a = (xs.map (mask d)).reverse

theorem stage (d : U8) (xs rest : List Nat) (a : Slots) (n k : Idx) (r : U64)
    (hd : d.val < 4) (hn : n.val ≤ 64) (hk : k.val < 24) (hx : xs.length = 64)
    (hl : rest.length+k.val = n.val) (hr : r.val < n.val.choose k.val)
    (hv : ∀ y ∈ rest,d.val < y)
    (h : Stage xs (unrank d.val n.val k.val r.val rest) d.val a) :
    ∃ z, place a n d k r = ok z ∧ Stage xs rest (d.val+1) z := by
  obtain ⟨z,hz,zd⟩ := scan d xs a n k 64#usize r rest [] hd hn hk
    (by rw [hx];rfl) hl hr hv h.1 (by rw [List.append_nil];exact h.2)
  refine ⟨z,hz,?_,?_⟩
  · rw [live_step,h.1]
    exact (unrank_correct _ _ _ _ rest hl hv hr).2.2
  · rw [List.append_nil] at zd;exact zd

theorem first (xs : List Nat) (hl : xs.length = 64) :
    Stage xs xs 0 (Std.Array.repeat 64#usize 4#u8) := by
  refine ⟨by simp [live],?_⟩
  have h0 : mask 0 = fun _ => 4 := by funext x;simp [mask]
  simp [h0,data,ChainStep.digits,Std.Array.repeat_val,hl]

theorem finish (xs tail : List Nat) (a : Slots) (h : Stage xs tail 4 a)
    (bound : ∀ d ∈ xs,d ≤ 4) : data a = xs.reverse := by
  rw [h.2]
  have eq : xs.map (mask 4) = xs := by
    refine (List.map_congr_left (g := id) ?_).trans (by simp)
    intro x hx
    have := bound x hx
    rw [mask,id]
    split <;> omega
  rw [eq]

def passes (r0 r1 r2 r3 : U64) : Result Slots := do
  let out := Std.Array.repeat 64#usize 4#u8
  let a ← place out 64#usize 0#u8 23#usize r0
  let b ← place a 41#usize 1#u8 14#usize r1
  let c ← place b 27#usize 2#u8 12#usize r2
  place c 15#usize 3#u8 9#usize r3

theorem passes_correct (x : Nat) (r0 r1 r2 r3 : U64)
    (h0 : r0.val = slice x 0 57) (h1 : r1.val = slice x 57 35)
    (h2 : r2.val = slice x 92 24) (h3 : r3.val = slice x 116 12) :
    ∃ a, passes r0 r1 r2 r3 = ok a ∧ data a = FatPointer.Wots.digits x := by
  let e := List.replicate 6 4
  let d := unrank 3 15 9 r3.val e
  let c := unrank 2 27 12 r2.val d
  let b := unrank 1 41 14 r1.val c
  let a := unrank 0 64 23 r0.val b
  have eq : a.reverse = FatPointer.Wots.digits x := by simp only [a,b,c,d,e,h0,h1,h2,h3,FatPointer.Wots.digits]
  have len : a.length = 64 := by rw [←List.length_reverse,eq]; exact (digits_cost x).1
  obtain ⟨cap0,cap1,cap2,cap3⟩ := capacities
  have hr0 : r0.val < Nat.choose 64 23 := by rw [h0];exact (slice_bound ..).trans_le cap0
  have hr1 : r1.val < Nat.choose 41 14 := by rw [h1];exact (slice_bound ..).trans_le cap1
  have hr2 : r2.val < Nat.choose 27 12 := by rw [h2];exact (slice_bound ..).trans_le cap2
  have hr3 : r3.val < Nat.choose 15 9 := by rw [h3];exact (slice_bound ..).trans_le cap3
  have hv3 : ∀ y ∈ e,3 < y := by simp [e]
  have hl3 : e.length+9 = 15 := by decide
  have h3' : d.Perm (List.replicate 9 3 ++ e) := (unrank_correct 3 _ _ _ _ hl3 hv3 hr3).1
  have hv2 : ∀ y ∈ d,2 < y := by
    intro y hy;have hy' := h3'.mem_iff.mp hy;simp [e] at hy';omega
  have hl2 : d.length+12 = 27 := by rw [h3'.length_eq];decide
  have h2' : c.Perm (List.replicate 12 2 ++ d) := (unrank_correct 2 _ _ _ _ hl2 hv2 hr2).1
  have hv1 : ∀ y ∈ c,1 < y := by
    intro y hy;have hy' := h2'.mem_iff.mp hy;simp at hy'
    rcases hy' with rfl|hy'
    · decide
    · exact Nat.lt_trans (by decide) (hv2 y hy')
  have hl1 : c.length+14 = 41 := by rw [h2'.length_eq,List.length_append,List.length_replicate];omega
  have h1' : b.Perm (List.replicate 14 1 ++ c) := (unrank_correct 1 _ _ _ _ hl1 hv1 hr1).1
  have hv0 : ∀ y ∈ b,0 < y := by
    intro y hy;have hy' := h1'.mem_iff.mp hy;simp at hy'
    rcases hy' with rfl|hy'
    · decide
    · exact Nat.lt_trans (by decide) (hv1 y hy')
  have hl0 : b.length+23 = 64 := by rw [h1'.length_eq,List.length_append,List.length_replicate];omega
  obtain ⟨z0,hz0,s0⟩ := stage 0#u8 a b _ 64#usize 23#usize r0
    (by decide) (by decide) (by decide) len hl0 hr0 hv0 (first a len)
  obtain ⟨z1,hz1,s1⟩ := stage 1#u8 a c z0 41#usize 14#usize r1
    (by decide) (by decide) (by decide) len hl1 hr1 hv1 s0
  obtain ⟨z2,hz2,s2⟩ := stage 2#u8 a d z1 27#usize 12#usize r2
    (by decide) (by decide) (by decide) len hl2 hr2 hv2 s1
  obtain ⟨z3,hz3,s3⟩ := stage 3#u8 a e z2 15#usize 9#usize r3
    (by decide) (by decide) (by decide) len hl3 hr3 hv3 s2
  refine ⟨z3,?_,(finish a e z3 s3 ?_).trans eq⟩
  · simp only [passes,hz0,hz1,hz2,hz3,bind_ok]
  · intro j hj
    exact ChainStep.digit_bound x j (by rw [←eq,List.mem_reverse];exact hj)
end
end WordDigits
