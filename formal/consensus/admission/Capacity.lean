import Std

/- One allocation snapshot for configured keys without a finalizer address.
   A pending ordinary dial consumes BOTH pending and outbound room. Pending
   finalizer addresses use the global pending cap but a different outbound
   test. Keep them fixed here. All live outbound peers count, even those
   protected from eviction. Account for each peer only once. -/
namespace Capacity

structure Snapshot where
  pendingLimit : Nat
  outboundLimit : Nat
  pendingOnly : Nat       -- pending advertised finalizers
  keptPending : Nat       -- outstanding ordinary dials including existing seeds
  keptOrdinary : Nat      -- minimum live ordinary service plus any other fixed live keys
  keptFinalizers : Nat    -- fixed live finalizers
  borrowedPending : Nat   -- ordinary dials with confirmed release available
  borrowedLive : Nat      -- ordinary seats above the retained minimum

def pendingFloor (s : Snapshot) := s.pendingOnly + s.keptPending
def outboundFloor (s : Snapshot) := s.keptOrdinary + s.keptFinalizers + s.keptPending

-- Only count actual release. A cancellation request does not free a seat.
def Fits (s : Snapshot) (grants cancel close : Nat) : Prop :=
  cancel ≤ s.borrowedPending ∧ close ≤ s.borrowedLive ∧
  pendingFloor s + (s.borrowedPending - cancel) + grants ≤ s.pendingLimit ∧
  outboundFloor s + (s.borrowedPending - cancel) + (s.borrowedLive - close) +
    grants ≤ s.outboundLimit

def Feasible (s : Snapshot) (grants : Nat) : Prop :=
  pendingFloor s + grants ≤ s.pendingLimit ∧
  outboundFloor s + grants ≤ s.outboundLimit

def releases (s : Snapshot) (grants : Nat) : Nat :=
  max (pendingFloor s + s.borrowedPending + grants - s.pendingLimit)
      (outboundFloor s + s.borrowedPending + s.borrowedLive + grants - s.outboundLimit)

-- Pending-first minimizes live closures as well as total lost reservations.
def cancelFirst (s : Snapshot) (grants : Nat) := min s.borrowedPending (releases s grants)
def closeRest (s : Snapshot) (grants : Nat) := releases s grants - cancelFirst s grants

theorem construct {s : Snapshot} {k : Nat} (possible : Feasible s k) :
    Fits s k (cancelFirst s k) (closeRest s k) ∧
    cancelFirst s k + closeRest s k = releases s k := by
  unfold Feasible at possible
  unfold Fits closeRest cancelFirst releases
  omega

theorem optimal {s : Snapshot} {k x y : Nat} (fits : Fits s k x y) :
    releases s k ≤ x + y ∧ closeRest s k ≤ y := by
  unfold Fits at fits
  unfold closeRest cancelFirst releases
  omega

theorem feasible_iff (s : Snapshot) (k : Nat) :
    Feasible s k ↔ ∃ x y, Fits s k x y := by
  constructor
  · intro possible
    exact ⟨_, _, (construct possible).1⟩
  · rintro ⟨x, y, fits⟩
    unfold Fits at fits
    unfold Feasible
    omega

-- A capacity deficit counts required confirmed releases. Churn that
-- converts one borrowed pending reservation to one borrowed live seat
-- may leave the deficit unchanged, but cannot increase it.
def establish (s : Snapshot) : Snapshot :=
  {s with borrowedPending := s.borrowedPending - 1, borrowedLive := s.borrowedLive + 1}

theorem establishment {s : Snapshot} (pending : 0 < s.borrowedPending) (k : Nat) :
    releases (establish s) k ≤ releases s k := by
  simp only [releases, pendingFloor, outboundFloor, establish]
  omega

-- Count only the completed release. If the pending dial became live
-- while cancellation was outstanding, recompute before the next decision.
def release (s : Snapshot) : Snapshot :=
  if 0 < s.borrowedPending then {s with borrowedPending := s.borrowedPending - 1}
  else {s with borrowedLive := s.borrowedLive - 1}

theorem progress {s : Snapshot} {k : Nat} (possible : Feasible s k)
    (needed : 0 < releases s k) : releases (release s) k + 1 = releases s k := by
  unfold release
  split <;> simp only [Feasible, releases, pendingFloor, outboundFloor] at * <;> omega

-- One completed opportunity per step. Arbitrary intervening churn is
-- allowed if the resulting deficit is no larger than after that release.
-- In particular, a refill cannot take the released place back.
theorem bounded (s : Nat → Snapshot) (k : Nat)
    (possible : ∀ t, Feasible (s t) k)
    (service : ∀ t, 0 < releases (s t) k →
      releases (s (t + 1)) k ≤ releases (release (s t)) k) :
    ∃ t, t ≤ releases (s 0) k ∧ Fits (s t) k 0 0 := by
  suffices walk : ∀ fuel start, releases (s start) k ≤ fuel →
      ∃ t, t ≤ start + fuel ∧ Fits (s t) k 0 0 by
    simpa using walk _ 0 (Nat.le_refl _)
  intro fuel
  induction fuel with
  | zero =>
    intro start none
    refine ⟨start, by omega, ?_⟩
    unfold releases at none
    unfold Fits
    omega
  | succ fuel ih =>
    intro start h
    by_cases need : 0 < releases (s start) k
    · have next := service start need
      have step := progress (possible start) need
      obtain ⟨t, ht, fits⟩ := ih (start + 1) (by omega)
      exact ⟨t, by omega, fits⟩
    · refine ⟨start, by omega, ?_⟩
      unfold releases at need
      unfold Fits
      omega

-- One replenishing ordinary reservation during recall can consume exactly
-- the intended grant. Excluding refill of reclaimed capacity is necessary
-- for this particular example. The theorem is for a fixed snapshot.
example :
    let s : Snapshot := ⟨2, 4, 0, 1, 1, 1, 1, 0⟩
    Fits s 1 1 0 ∧ ¬ Fits s 1 0 0 := by
  simp [Fits, pendingFloor, outboundFloor]

-- Sufficient room in just one resource cannot substitute for the other.
example : ¬ Feasible ⟨2, 3, 0, 1, 1, 1, 0, 0⟩ 1 ∧
          ¬ Feasible ⟨1, 4, 0, 1, 1, 1, 0, 0⟩ 1 := by
  simp [Feasible, pendingFloor, outboundFloor]


-- Maximum simultaneous grant count after reclaimable loans are released.
-- Infeasible retained floors must be checked separately from saturating subtraction.
def room (s : Snapshot) : Nat :=
  min (s.pendingLimit - pendingFloor s) (s.outboundLimit - outboundFloor s)

-- Exactly when a capacity and number of batches exist for Rotation.deadline's
-- arithmetic premises. This does not supply release latency or grant service.
theorem provisioning (s : Snapshot) (keys period dispatch budget : Nat)
    (positive : 0 < period) :
    (∃ c b, Feasible s c ∧ keys ≤ b * c ∧ b * period + dispatch ≤ budget) ↔
    Feasible s 0 ∧ dispatch ≤ budget ∧
      keys ≤ ((budget - dispatch) / period) * room s := by
  constructor
  · rintro ⟨c, b, feasible, cover, fits⟩
    have cap : c ≤ room s := by
      unfold Feasible at feasible
      unfold room
      omega
    have batches : b ≤ (budget - dispatch) / period :=
      (Nat.le_div_iff_mul_le positive).2 (by omega)
    refine ⟨?_, by omega, Nat.le_trans cover (Nat.mul_le_mul batches cap)⟩
    unfold Feasible at *
    omega
  · rintro ⟨base, fits, cover⟩
    refine ⟨room s, (budget - dispatch) / period, ?_, cover, ?_⟩
    · unfold Feasible at *
      unfold room
      omega
    · have := Nat.div_mul_le_self (budget - dispatch) period
      omega

-- Two protected live seats, one outstanding ordinary request, and a pending
-- finalizer. Each extra seed needs one place in both dimensions.
example : room ⟨4, 5, 1, 1, 1, 1, 0, 0⟩ = 2 := by decide
example : room ⟨3, 5, 1, 1, 1, 1, 0, 0⟩ = 1 := by decide
example : room ⟨4, 4, 1, 1, 1, 1, 0, 0⟩ = 1 := by decide
example : ((90 - 30) / 60) * 2 = 2 ∧ ((90 - 31) / 60) * 2 = 0 := by decide

end Capacity

namespace JointDials

-- A dial or visible outbound session has one class, even for an overlap.
-- Slots here include trial room. Apply separately to pending and outbound
-- with their respective counts and budgets.
def WithinShares (seeds finalizers seedMin finalizerMin shared : Nat) : Prop :=
  (seeds - seedMin) + (finalizers - finalizerMin) ≤ shared

-- Under stable class labels, extra protected peers cannot consume ordinary
-- minima or trial places. Unused protected minima can still have borrowers.
theorem remaining {slots trial ordinary seedMin finalizerMin shared seeds finalizers : Nat}
    (budget : slots = trial + ordinary + seedMin + finalizerMin + shared)
    (bounded : WithinShares seeds finalizers seedMin finalizerMin shared) :
    ordinary + trial + seeds + finalizers ≤ slots := by
  unfold WithinShares at bounded
  omega

theorem grantSeed {seedMin finalizerMin shared seeds finalizers : Nat}
    (bounded : WithinShares seeds finalizers seedMin finalizerMin shared)
    (eligible : seeds < seedMin ∨
      (seeds - seedMin) + (finalizers - finalizerMin) < shared) :
    WithinShares (seeds + 1) finalizers seedMin finalizerMin shared := by
  unfold WithinShares at *
  omega

theorem grantFinalizer {seedMin finalizerMin shared seeds finalizers : Nat}
    (bounded : WithinShares seeds finalizers seedMin finalizerMin shared)
    (eligible : finalizers < finalizerMin ∨
      (seeds - seedMin) + (finalizers - finalizerMin) < shared) :
    WithinShares seeds (finalizers + 1) seedMin finalizerMin shared := by
  unfold WithinShares at *
  omega

-- One disjoint local withdrawal or a live close before handoff suffices.
-- A live close does not release pending capacity.
theorem release {used pending limit cap ordinary floor queued closed : Nat}
    (valid : used ≤ limit ∧ pending ≤ cap)
    (surplus : floor < ordinary)
    (one : queued + closed = 1)
    (real : queued ≤ pending ∧ ordinary ≤ used)
    (room : pending < cap ∨ queued = 1) :
    used - queued - closed + 1 ≤ limit ∧ pending - queued + 1 ≤ cap ∧
    floor ≤ ordinary - queued - closed := by
  omega

-- Conditional startup arithmetic for the public preset. The first loan
-- may occupy 60 seconds before becoming a session with 20 seconds of
-- eviction grace. The loss clock runs concurrently. Extra includes all
-- unaccounted delay through the first fresh packet, not only handoff.
-- Reserve positive margin. Flexible places are not guaranteed.
theorem publicProvision (keys places grace extra : Nat) :
    (∃ later : Nat, keys ≤ (later + 1) * places ∧
      max 80000 grace + later * 60000 + extra ≤ 90000 ∧
      (later + 1) * 60000 + extra ≤ 90000) ↔
      keys ≤ places ∧ max 80000 grace + extra ≤ 90000 := by
  constructor
  · rintro ⟨later, covers, first, recurring⟩
    have zero : later = 0 := by omega
    subst later
    simp at covers
    omega
  · rintro ⟨covers, fits⟩
    refine ⟨0, ?_, ?_, ?_⟩
    · simpa using covers
    · omega
    · omega

end JointDials
