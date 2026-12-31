module
public import FlatProtocol
@[expose] public section
namespace ScalarBridge
open FlatProtocol

/-- In the rate-one flat profile every lane fold is at most six bits;
the terminal multilinear polynomial is at most five bits. -/
theorem level_widths (g : Shape) (v : Level) (hv : v ∈ levels g) :
    v.folds ≤ 6 ∧ (v.final = true → v.remaining ≤ 5) := by
  by_cases h : 18 ≤ g.mu ∧ g.mu ≤ 30
  · unfold levels at hv
    generalize g.mu = m at hv h
    rcases h with ⟨lo,hi⟩
    interval_cases m <;> simp [queries, List.zipIdx] at hv <;>
      (repeat' first | subst v; simp | rcases hv with h|hv)
  · have e : queries g.mu = [] := by
      unfold queries
      split <;> first | rfl | omega
    simp [levels, e] at hv

/-- Number of products in a call of eq_kernel's inner loop.
Standalone WHIR does not need this loop, but the inequality also
holds for the word_weights call in request-producing modes. -/
theorem eq_kernel_plain (g : Shape) (v : Level) (hv : v ∈ levels g)
    (k : Nat) (hk : k < v.folds) :
    2^k ≤ 32 ∧ 2^k < 256 := by
  have bound := (level_widths g v hv).1
  have le : 2^k ≤ 2^5 := Nat.pow_le_pow_right (by decide) (by omega)
  omega

/-- Each call to Scaler::new in the terminal multilinear_eval receives
at most sixteen uses. The input size decreases after each round. -/
theorem residual_plain (g : Shape) (v : Level) (hv : v ∈ levels g)
    (hf : v.final = true) (len : Nat) (hlen : len ≤ 2^v.remaining) :
    len / 2 ≤ 16 ∧ len / 2 < 256 := by
  have le : 2^v.remaining ≤ 2^5 :=
    Nat.pow_le_pow_right (by decide) ((level_widths g v hv).2 hf)
  omega

end ScalarBridge
