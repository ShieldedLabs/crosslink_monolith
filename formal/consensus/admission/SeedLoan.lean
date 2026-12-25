import Std

/- Standalone safety model. Events are serialized atomic transitions. A reservation
   succeeds at local admission, even if the STP control ring is full.
   `reserve false` represents local refusal. `needRecall` means a live
   eviction is required and eligible after checking unsent dials, direction,
   grace and protected tiers. For fixed configuration only a configured
   seed connection ends the episode. Retry/transport failure never refunds its
   claim. No eventual connection, victim selection, or implementation refinement
   is assumed/proved here. The positive floor is a fixed configuration value. -/
namespace SeedLoan

structure State where
  ordinary : Nat
  claimed : Bool := false
  evictions : Nat := 0
  deriving DecidableEq, Repr

inductive Event where
  | reserve (success needRecall : Bool)
  | retry
  | failure
  | arrival
  | churn
  | configuredSeedConnect
  deriving DecidableEq, Repr

-- The claim is charged on *every* first successful reservation, including one
-- using a free place. At most that reservation may evict a live ordinary peer.
def step (floor : Nat) (s : State) : Event → State
  | .reserve success needRecall =>
      if success && !s.claimed then
        if needRecall && decide (floor < s.ordinary) then
          { ordinary := s.ordinary - 1, claimed := true,
            evictions := s.evictions + 1 }
        else { s with claimed := true }
      else s
  | .retry | .failure => s
  | .arrival => { s with ordinary := s.ordinary + 1 }
  | .churn => { s with ordinary := s.ordinary - 1 }
  | .configuredSeedConnect => { s with claimed := false, evictions := 0 }

def Safe (s : State) : Prop :=
  s.evictions ≤ 1 ∧ (s.claimed = false → s.evictions = 0)

theorem step_safe (floor : Nat) (s : State) (e : Event) (h : Safe s) :
    Safe (step floor s e) := by
  rcases h with ⟨hbound, hfree⟩
  cases e <;> simp only [step]
  case reserve success needRecall =>
    split
    next h =>
      have hc : s.claimed = false := by
        cases hc : s.claimed <;> simp_all
      have hz := hfree hc
      split <;> simp_all [Safe]
    next => exact ⟨hbound, hfree⟩
  all_goals simp_all [Safe]

def run (floor : Nat) (s : State) (events : List Event) : State :=
  events.foldl (step floor) s

theorem run_safe (floor : Nat) (s : State) (events : List Event) (h : Safe s) :
    Safe (run floor s events) := by
  induction events generalizing s with
  | nil => exact h
  | cons e es ih => exact ih _ (step_safe floor s e h)

-- The counter counts actual live evictions since the last configured seed
-- connection; ordinary arrivals and arbitrarily many retries cannot reset it.
theorem at_most_one_per_episode (floor ordinary : Nat) (events : List Event) :
    (run floor { ordinary := ordinary } events).evictions ≤ 1 :=
  (run_safe floor _ events (by simp [Safe])).1

theorem claimed_blocks_recall (floor : Nat) (s : State) (success need : Bool)
    (h : s.claimed = true) : step floor s (.reserve success need) = s := by
  simp [step, h]

-- Even an already depleted population cannot be decreased by recall.
theorem below_floor_unchanged (floor : Nat) (s : State) (success need : Bool)
    (h : s.ordinary ≤ floor) :
    (step floor s (.reserve success need)).ordinary = s.ordinary := by
  simp [step, show ¬ floor < s.ordinary by omega]
  split <;> rfl

-- A policy step preserves the floor; external churn is explicitly excluded.
theorem policy_preserves_floor (floor : Nat) (_positive : 0 < floor)
    (s : State) (e : Event) (h : floor ≤ s.ordinary) (external : e ≠ .churn) :
    floor ≤ (step floor s e).ordinary := by
  cases e <;> simp_all [step]
  case arrival => omega
  split
  next => split <;> simp_all <;> omega
  next => exact h

theorem run_preserves_floor (floor : Nat) (positive : 0 < floor)
    (s : State) (events : List Event) (h : floor ≤ s.ordinary)
    (noChurn : Event.churn ∉ events) :
    floor ≤ (run floor s events).ordinary := by
  induction events generalizing s with
  | nil => exact h
  | cons e es ih =>
    apply ih
    · exact policy_preserves_floor floor positive s e h (by intro he; subst e; simp_all)
    · simp_all

-- Negative controls: these are closed computations, not extra assumptions.
-- Refunding the claim on failure permits a second live eviction in one episode.
def badFailure (s : State) : State := { s with claimed := false }
example :
    let s := step 1 { ordinary := 4 } (.reserve true true)
    (step 1 (badFailure s) (.reserve true true)).evictions = 2 := by decide

-- Removing the floor guard depletes an ordinary population at its floor.
def badRecall (s : State) : State :=
  { ordinary := s.ordinary - 1, claimed := true, evictions := s.evictions + 1 }
example : (badRecall { ordinary := 1 }).ordinary < 1 := by decide

-- External churn can violate the floor, so the policy theorem does not promise
-- population preservation against disconnection by an independent peer.
example : (step 1 { ordinary := 1 } .churn).ordinary < 1 := by decide

-- Successful reservation without eviction still consumes the episode's claim.
example :
    let s := step 1 { ordinary := 4 } (.reserve true false)
    (step 1 s (.reserve true true)).evictions = 0 := by decide
example :
    let s := step 1 { ordinary := 4 } (.reserve false true)
    (step 1 s (.reserve true true)).evictions = 1 := by decide
end SeedLoan
