import Std

/- Grant-indexed round robin. A grant is an actual capacity-backed selection,
   not a timer tick, retry, failure, or capacity check. For a continuously eligible
   target, rank counts configured positions ahead of it in the cyclic scan.
   Skipping ineligible positions can only shorten that rank. The policy contract
   below requires selection at rank zero and strict decrease after any other
   selection; it must be established separately for an implementation's cursor.
   Cursor changes on failures or unrelated events are not covered. -/
namespace Rotation

abbrev Eligible (Key : Type) := Key → Nat → Prop

/-- Local round-robin obligation on actual grants. -/
def Policy {Key : Type} (eligible : Eligible Key) (selected : Nat → Key)
    (rank : Key → Nat → Nat) : Prop :=
  ∀ k g, eligible k g → selected g ≠ k → rank k (g + 1) < rank k g

private theorem countdown {selected : Nat → Key} {rank : Key → Nat → Nat}
    {k : Key} (fuel start : Nat) (initial : rank k start < fuel)
    (decreases : ∀ g, start ≤ g → g < start + fuel →
      selected g ≠ k → rank k (g + 1) < rank k g) :
    ∃ g, start ≤ g ∧ g < start + fuel ∧ selected g = k := by
  induction fuel generalizing start with
  | zero => omega
  | succ fuel ih =>
    by_cases h : selected start = k
    · exact ⟨start, by omega, by omega, h⟩
    · have drop := decreases start (by omega) (by omega) h
      obtain ⟨g, hlo, hhi, hg⟩ := ih (start + 1) (by omega)
        (by intro g hlo hhi hne; exact decreases g (by omega) (by omega) hne)
      exact ⟨g, by omega, by omega, hg⟩

/-- For any finite nonempty configured ring, continuous eligibility and the
    cyclic-rank contract give selection within the next `size` actual grants. -/
theorem within_grants {Key : Type} {eligible : Eligible Key}
    {selected : Nat → Key} {rank : Key → Nat → Nat} {size start : Nat} {k : Key}
    (policy : Policy eligible selected rank)
    (configuredRank : rank k start < size)
    (continuous : ∀ g, start ≤ g → g < start + size → eligible k g) :
    ∃ g, start ≤ g ∧ g < start + size ∧ selected g = k := by
  apply countdown size start configuredRank
  intro g hlo hhi hne
  exact policy k g (continuous g hlo hhi) hne

/-- With the same conditions at every grant, each configured key is selected
    again after every starting point. No bound on elapsed time is asserted. -/
theorem recurring {Key : Type} {eligible : Eligible Key}
    {selected : Nat → Key} {rank : Key → Nat → Nat} {size : Nat} {k : Key}
    (policy : Policy eligible selected rank)
    (bounded : ∀ g, rank k g < size)
    (continuous : ∀ g, eligible k g) :
    ∀ start, ∃ g, start ≤ g ∧ g < start + size ∧ selected g = k := by
  intro start
  exact within_grants policy (bounded start) (fun g _ _ => continuous g)

-- Fixed priority may perpetually select A while B remains eligible.
-- Eligibility alone supplies no rotation guarantee.
example : (∀ g : Nat, (fun (_ : Bool) (_ : Nat) => True) false g) ∧
    ¬ (∃ g : Nat, (fun _ => true) g = false) := by
  constructor
  · intro _; trivial
  · rintro ⟨g, h⟩; cases h

-- Infinitely many eligibility occurrences do not suffice: a target eligible
-- only at even grants may always have rank one, then become ineligible at
-- the next grant. Even the local decrease contract permits starvation.
def intermittent (k : Bool) (g : Nat) : Prop := k = true ∨ g % 2 = 0

def alternatingRank (_ : Bool) (g : Nat) : Nat := if g % 2 = 0 then 1 else 0

example : Policy intermittent (fun _ => true) alternatingRank ∧
    (∀ start, ∃ g, start ≤ g ∧ intermittent false g) ∧
    ¬ (∃ g : Nat, (fun _ => true) g = false) := by
  refine ⟨?_, ?_, ?_⟩
  · intro k g he hnKey
    unfold intermittent at he
    have even : g % 2 = 0 := he.resolve_left (Ne.symm hnKey)
    have hn : (g + 1) % 2 ≠ 0 := by omega
    simp [alternatingRank, even, hn]
  · intro start
    exact ⟨2 * start, by omega, by right; omega⟩
  · rintro ⟨g, h⟩; cases h

-- A concrete cyclic scan over a stable, duplicate-free list of positions.
-- Choosing the smallest distance skips missing or ineligible positions.
def distance {n : Nat} (cursor target : Fin n) : Nat :=
  if cursor.val ≤ target.val then target.val - cursor.val
  else n - cursor.val + target.val

def successor {n : Nat} (i : Fin n) : Fin n :=
  ⟨if i.val + 1 < n then i.val + 1 else 0, by split <;> omega⟩

private theorem closer {n : Nat} (atPos pick target : Fin n)
    (miss : pick ≠ target) (best : distance atPos pick ≤ distance atPos target) :
    distance (successor pick) target < distance atPos target := by
  have distinct : pick.val ≠ target.val := fun h => miss (Fin.ext h)
  simp only [distance, successor] at best ⊢
  repeat' first | split at best | split
  all_goals omega

theorem scan {n : Nat} (eligible : Eligible (Fin n))
    (cursor chosen : Nat → Fin n)
    (nearest : ∀ g i, eligible i g →
        distance (cursor g) (chosen g) ≤ distance (cursor g) i)
    (advance : ∀ g, cursor (g + 1) = successor (chosen g))
    (target : Fin n) (continuous : ∀ g, eligible target g) :
    ∀ start, ∃ g, start ≤ g ∧ g < start + n ∧ chosen g = target := by
  apply recurring (rank := fun k g => distance (cursor g) k) (eligible := eligible)
  · intro k g active missed
    have best := nearest g k active
    simpa only [advance] using closer (cursor g) (chosen g) k missed best
  · intro g
    unfold distance
    split <;> omega
  · exact continuous

-- Each batch of c actual grants completes within one additional period.
-- The first period includes any previous reservation, expiry, queueing and
-- the wait for a service pass. Availability of these grants is a premise.
theorem batchTime (time : Nat → Nat) (origin period c : Nat)
    (first : ∀ g, g < c → time g ≤ origin + period)
    (stride : ∀ g, time (g + c) ≤ time g + period) :
    ∀ b g, g < b * c → time g ≤ origin + b * period := by
  intro b
  induction b with
  | zero => simp
  | succ b ih =>
    intro g within
    rw [Nat.succ_mul] at within ⊢
    by_cases early : g < c
    · have := first g early
      omega
    · have prior := ih (g - c) (by omega)
      have next := stride (g - c)
      rw [Nat.sub_add_cancel (by omega : c ≤ g)] at next
      omega

-- The first n grants suffice only if the target stays eligible until
-- selected. No claim is made that command acceptance implies a fresh send.
theorem deadline {n : Nat} (target : Fin n)
    (eligible : Eligible (Fin n)) (cursor chosen : Nat → Fin n)
    (nearest : ∀ g i, eligible i g →
        distance (cursor g) (chosen g) ≤ distance (cursor g) i)
    (advance : ∀ g, cursor (g + 1) = successor (chosen g))
    (waiting : ∀ g, g < n → (∀ j, j < g → chosen j ≠ target) → eligible target g)
    (time : Nat → Nat) (fresh : Nat → Prop)
    (origin period capacity batches dispatch budget : Nat)
    (after : ∀ g, origin ≤ time g)
    (first : ∀ g, g < capacity → time g ≤ origin + period)
    (stride : ∀ g, time (g + capacity) ≤ time g + period)
    (enough : n ≤ batches * capacity)
    (transport : ∀ g, g < n → chosen g = target →
        ∃ t, time g ≤ t ∧ t ≤ time g + dispatch ∧ fresh t)
    (fits : batches * period + dispatch ≤ budget) :
    ∃ t, origin ≤ t ∧ t ≤ origin + budget ∧ fresh t := by
  have hit : ∃ g, g < n ∧ chosen g = target := by
    by_cases existsGrant : ∃ g, g < n ∧ chosen g = target
    · exact existsGrant
    exfalso
    have bounded : distance (cursor 0) target < n := by
      unfold distance
      split <;> omega
    obtain ⟨g, _, hg, chosenTarget⟩ := countdown (rank := fun k g => distance (cursor g) k)
      (selected := chosen) (k := target) n 0 bounded (by
        intro g _ limit missed
        have active := waiting g (by omega) (by
          intro j hj matchKey
          exact existsGrant ⟨j, by omega, matchKey⟩)
        have best := nearest g target active
        simpa only [advance] using closer (cursor g) (chosen g) target missed best)
    exact existsGrant ⟨g, by omega, chosenTarget⟩
  obtain ⟨g, hg, chosenTarget⟩ := hit
  have bound := batchTime time origin period capacity first stride batches g (by omega)
  obtain ⟨t, ht, hu, packet⟩ := transport g hg chosenTarget
  have := after g
  exact ⟨t, by omega, by omega, packet⟩

-- Two successive 60-unit reservations in a single place are already too
-- slow for a 90-unit deadline, even with zero dispatch delay.
example : ¬ (2 * 60 + 0 ≤ 90) := by decide

end Rotation
