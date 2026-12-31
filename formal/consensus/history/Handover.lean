import Std

namespace Handover

inductive Source where
  | archive
  | engine
deriving DecidableEq

def owner (cut h : Nat) : Source := if h ≤ cut then .archive else .engine

/-- One turn can apply only the next height from its designated source. -/
def step (target cut t h : Nat) (a : Source → Nat → Nat → Bool) (s : Nat → Bool) : Nat :=
  if h < target ∧ s t = true ∧ a (owner cut (h + 1)) (h + 1) t = true then h + 1 else h

def heightAt (target cut : Nat) (a : Source → Nat → Nat → Bool) (s : Nat → Bool) : Nat → Nat
  | 0 => 0
  | t + 1 => step target cut t (heightAt target cut a s t) a s

theorem stepBounds (target cut t h : Nat) (a : Source → Nat → Nat → Bool)
    (s : Nat → Bool) (hbound : h ≤ target) :
    h ≤ step target cut t h a s ∧ step target cut t h a s ≤ target := by
  unfold step
  split <;> omega

theorem bounded (target cut : Nat) (a : Source → Nat → Nat → Bool) (s : Nat → Bool)
    (t : Nat) : heightAt target cut a s t ≤ target := by
  induction t with
  | zero => simp [heightAt]
  | succ t ih => exact (stepBounds target cut t _ a s ih).2

theorem monotoneHeight (target cut : Nat) (a : Source → Nat → Nat → Bool) (s : Nat → Bool)
    {t u : Nat} (htu : t ≤ u) : heightAt target cut a s t ≤ heightAt target cut a s u := by
  induction htu with
  | refl => exact Nat.le_refl _
  | step _ ih =>
    exact Nat.le_trans ih (stepBounds target cut _ _ a s (bounded target cut a s _)).1

/-- Any finite target is reached if each required decision eventually stays
    available from its designated source and actual service turns recur. -/
theorem eventuallyComplete (target cut : Nat) (a : Source → Nat → Nat → Bool) (s : Nat → Bool)
    (retained : ∀ h, 0 < h → h ≤ target → ∃ start, ∀ t, start ≤ t →
      a (owner cut h) h t = true)
    (fair : ∀ start, ∃ t, start ≤ t ∧ s t = true) :
    ∃ t, heightAt target cut a s t = target := by
  have reaches : ∀ h, h ≤ target → ∃ t, h ≤ heightAt target cut a s t := by
    intro h
    induction h with
    | zero => exact fun _ => ⟨0, Nat.zero_le _⟩
    | succ h ih =>
      intro hbound
      obtain ⟨t, ht⟩ := ih (by omega)
      obtain ⟨start, ready⟩ := retained (h + 1) (by omega) hbound
      obtain ⟨u, hu, turn⟩ := fair (max t start)
      have htu : t ≤ u := Nat.le_trans (Nat.le_max_left _ _) hu
      have hsu : start ≤ u := Nat.le_trans (Nat.le_max_right _ _) hu
      have prior := Nat.le_trans ht (monotoneHeight target cut a s htu)
      by_cases eq : heightAt target cut a s u = h
      · refine ⟨u + 1, ?_⟩
        simp [heightAt, step, eq, show h < target by omega, turn, ready u hsu]
      · exact ⟨u, by omega⟩
  obtain ⟨t, lower⟩ := reaches target (Nat.le_refl _)
  exact ⟨t, Nat.le_antisymm (bounded target cut a s t) lower⟩

/-- A missing decision prevents progress past the preceding height even if
    every other decision arrives. -/
theorem missingBoundary (target cut k : Nat) (a : Source → Nat → Nat → Bool)
    (s : Nat → Bool) (absent : ∀ t, a (owner cut (k + 1)) (k + 1) t = false)
    (t : Nat) : heightAt target cut a s t ≤ k := by
  induction t with
  | zero => simp [heightAt]
  | succ t ih =>
    simp only [heightAt, step]
    split
    next advancing =>
      by_cases same : heightAt target cut a s t = k
      · simp [same, absent] at advancing
      · omega
    next => exact ih

/-- An available input alone cannot complete any positive target. -/
theorem noService (target cut : Nat) (a : Source → Nat → Nat → Bool) (t : Nat) :
    heightAt target cut a (fun _ => false) t = 0 := by
  induction t with
  | zero => rfl
  | succ t ih => simp [heightAt, step, ih]

#print axioms eventuallyComplete
#print axioms missingBoundary
#print axioms noService
end Handover
