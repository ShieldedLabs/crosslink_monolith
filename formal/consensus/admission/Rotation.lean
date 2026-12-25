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

-- The first wave may include started loans, grace, confirmed release,
-- queueing and a service pass. Later waves have a separate stride bound.
-- Both are premises about actual grants, not just requested dials.
theorem batchTime (time : Nat → Nat) (origin initial period c : Nat)
    (first : ∀ g, g < c → time g ≤ origin + initial)
    (stride : ∀ g, time (g + c) ≤ time g + period) :
    ∀ b g, g < (b + 1) * c → time g ≤ origin + initial + b * period := by
  intro b
  induction b with
  | zero => simpa using first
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
    (origin initial period capacity extraWaves dispatch budget : Nat)
    (after : ∀ g, origin ≤ time g)
    (first : ∀ g, g < capacity → time g ≤ origin + initial)
    (stride : ∀ g, time (g + capacity) ≤ time g + period)
    (enough : n ≤ (extraWaves + 1) * capacity)
    (transport : ∀ g, g < n → chosen g = target →
        ∃ t, time g ≤ t ∧ t ≤ time g + dispatch ∧ fresh t)
    (fits : initial + extraWaves * period + dispatch ≤ budget) :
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
  have bound := batchTime time origin initial period capacity first stride extraWaves g (by omega)
  obtain ⟨t, ht, hu, packet⟩ := transport g hg chosenTarget
  have := after g
  exact ⟨t, by omega, by omega, packet⟩

-- For the recurring case the first wave takes at most one stride.
theorem recurringBudget (b period dispatch budget : Nat) :
    period + b * period + dispatch ≤ budget ↔
      (b + 1) * period + dispatch ≤ budget := by
  rw [Nat.succ_mul]
  omega

-- Five through eight eligible keys fit two waves of four. Both the
-- initial wait B and dispatch D reduce the time available to the stride W.
theorem twoWaves (B W D : Nat) :
    (B + W + D ≤ 90 ∧ W + W + D ≤ 90) ↔ max B W + W + D ≤ 90 := by
  omega

example : 0 + 60 + 30 ≤ 90 ∧ ¬ (60 + 60 + 30 ≤ 90) := by decide
example : 60 + 30 + 1 > 90 ∧ 30 + 30 + 1 ≤ 90 := by decide

-- Two successive 60-unit reservations in a single place are already too
-- slow for a 90-unit deadline, even with zero dispatch delay.
example : ¬ (2 * 60 + 0 ≤ 90) := by decide

-- The same cyclic scan underlies the runtime carry. Count actual FIFO pops,
-- excluding ticks spent on cached completions. A target at one-based rank r
-- needs at most 2r turns of its own peer with alternating class preference.
-- Choosing the target class on fallback can only shorten the wait.
def turns (rank : Nat) (preferred : Bool) : Nat :=
  2 * rank - (if preferred then 1 else 0)

theorem peerService {n : Nat} (target : Fin n)
    (cursor chosen : Nat → Fin n) (rank : Nat → Nat)
    (preferred takeClass : Nat → Bool)
    (nearest : ∀ t, 0 < rank t →
      distance (cursor t) (chosen t) ≤ distance (cursor t) target)
    (advance : ∀ t, cursor (t + 1) = successor (chosen t))
    (otherPeer : ∀ t, chosen t ≠ target →
      rank (t + 1) = rank t ∧ preferred (t + 1) = preferred t)
    (ownPeer : ∀ t, chosen t = target → 0 < rank t →
      (preferred t = true → takeClass t = true) ∧
      preferred (t + 1) = !takeClass t ∧
      rank (t + 1) = rank t - (if takeClass t then 1 else 0)) :
    ∃ t, t ≤ 2 * rank 0 * n ∧ rank t = 0 := by
  let cost := fun t => (turns (rank t) (preferred t) - 1) * n + distance (cursor t) target
  have distBound : ∀ t, distance (cursor t) target < n := by
    intro t
    unfold distance
    split <;> omega
  have decreases : ∀ t, 0 < rank t → 0 < rank (t+1) → cost (t+1) < cost t := by
    intro t waiting still
    by_cases own : chosen t = target
    · obtain ⟨force, pref, r⟩ := ownPeer t own waiting
      have less : turns (rank (t+1)) (preferred (t+1)) - 1 + 1 ≤
          turns (rank t) (preferred t) - 1 := by
        cases a : preferred t <;> cases b : takeClass t <;>
          simp [turns, a, b, pref, r] at * <;> omega
      have smaller := Nat.mul_le_mul_right n less
      rw [Nat.add_mul, Nat.one_mul] at smaller
      have d := distBound (t+1)
      unfold cost
      omega
    · obtain ⟨r, pref⟩ := otherPeer t own
      have d := closer (cursor t) (chosen t) target own (nearest t waiting)
      unfold cost
      rw [r, pref, advance]
      omega
  by_cases started : rank 0 = 0
  · exact ⟨0, by omega, started⟩
  have initial : cost 0 < 2 * rank 0 * n := by
    have h : turns (rank 0) (preferred 0) - 1 + 1 ≤ 2 * rank 0 := by
      unfold turns
      split <;> omega
    have limit := Nat.mul_le_mul_right n h
    rw [Nat.add_mul, Nat.one_mul] at limit
    have d := distBound 0
    unfold cost
    omega
  have walk : ∀ fuel t, cost t < fuel → ∃ u, u ≤ t + fuel ∧ rank u = 0 := by
    intro fuel
    induction fuel with
    | zero => intro t h; omega
    | succ fuel ih =>
      intro t h
      by_cases here : rank t = 0
      · exact ⟨t, by omega, here⟩
      by_cases next : rank (t+1) = 0
      · exact ⟨t+1, by omega, next⟩
      have := decreases t (by omega) (by omega)
      obtain ⟨u, bound, zero⟩ := ih (t+1) (by omega)
      exact ⟨u, by omega, zero⟩
  simpa using walk _ 0 initial

def total (f : Nat → Nat) : Nat → Nat
  | 0 => 0
  | n + 1 => total f n + f n

-- Receive accounting before the first pop of a retained target. At entry
-- cached work is bounded by K. A completion consumes one pending entry and
-- each popped frame can add at most one new entry. Expiry only helps.
theorem cached_budget (budget : Nat) (pending pops cached : Nat → Nat)
    (calls : Nat)
    (busy : ∀ t, t < calls → cached t + pops t = budget)
    (charge : ∀ t, t < calls →
        pending (t+1) + cached t ≤ pending t + pops t) :
    calls * budget + pending calls ≤ pending 0 + 2 * total pops calls := by
  induction calls with
  | zero => simp [total]
  | succ t ih =>
    have old := ih (by intro i hi; exact busy i (by omega))
                   (by intro i hi; exact charge i (by omega))
    have step := charge t (by omega)
    have full := busy t (by omega)
    rw [Nat.succ_mul]
    simp only [total] at old ⊢
    omega

-- P is the one-based service bound supplied by peerService. Before the
-- target pop, no more than P-1 other messages can have been popped.
theorem receive_calls (budget K P : Nat) (pending pops cached : Nat → Nat)
    (calls : Nat) (positive : 0 < budget) (initial : pending 0 ≤ K)
    (busy : ∀ t, t < calls → cached t + pops t = budget)
    (charge : ∀ t, t < calls → pending (t+1) + cached t ≤ pending t + pops t)
    (waiting : total pops calls < P) :
    calls < (K + 2 * (P - 1)) / budget + 1 := by
  have h := cached_budget budget pending pops cached calls busy charge
  exact Nat.lt_succ_of_le ((Nat.le_div_iff_mul_le positive).2 (by omega))

-- One initial completion can fill the first call. Allowing uncharged
-- replenishment would permit this indefinitely, with no FIFO pops.
example : (1 + 2 * (1 - 1)) / 1 + 1 = 2 := by decide
example : (∀ t : Nat, (fun _ => 1) t + (fun _ => 0) t = 1) ∧
    ¬ (1 + 1 ≤ 1 + 0) := by simp

-- Only passes with two eligible recent samples and at least one eligible
-- gossip sample contend for the second request. Other passes leave the
-- cursor unchanged. Count requests on contested passes only.
def contestedTurns : List Bool → Bool → Nat × Bool
  | [], owed => (0, owed)
  | false :: rest, owed => contestedTurns rest owed
  | true :: rest, owed =>
      let later := contestedTurns rest (!owed)
      (owed.toNat + later.1, later.2)

-- Each owed turn is exactly half a pair carried across the boundary.
-- Consequently two contests anywhere in a run give one gossip request,
-- and three recent requests, regardless of which table starts.
theorem tableBalance (passes : List Bool) (owed : Bool) :
    2 * (contestedTurns passes owed).1 + (contestedTurns passes owed).2.toNat =
    passes.countP id + owed.toNat := by
  induction passes generalizing owed with
  | nil => simp [contestedTurns]
  | cons head rest ih =>
    cases head with
    | false => simpa [contestedTurns, List.countP_cons] using ih owed
    | true =>
      have next := ih (!owed)
      cases owed <;> simp [contestedTurns, Bool.toNat] at * <;> omega

theorem threeToOne (passes : List Bool) (owed : Bool) (pair : passes.countP id = 2) :
    (contestedTurns passes owed).1 = 1 := by
  have h := tableBalance passes owed
  rw [pair] at h
  have bit (x : Bool) : x.toNat ≤ 1 := by cases x <;> decide
  have initial := bit owed
  have final := bit (contestedTurns passes owed).2
  omega

-- Resetting on every service call (or restarting between the two passes)
-- removes this guarantee.
example : (contestedTurns [true] false).1 + (contestedTurns [true] false).1 = 0 := by decide

end Rotation

namespace AdmissionOrder

-- Follow one continuously rostered session in one class. Label every
-- predecessor by whether it remains ahead through the next opportunity.
-- Successful borrowers and departures leave this prefix. Entrants append.
-- A visible head fits its reservation, so a miss requires at least one
-- predecessor to have spent reservation capacity and moved behind it.
theorem shrinks (ahead : List Bool) (spent : false ∈ ahead) :
    (ahead.filter id).length < ahead.length := by
  induction ahead with
  | nil => simp at spent
  | cons head tail ih =>
    cases head with
    | false =>
      have h := List.length_filter_le id tail
      simpa using Nat.lt_succ_of_le h
    | true =>
      simp at spent
      simpa using ih spent

-- Index only windows where this session offers a fitting head. Other
-- windows must not insert predecessors. No visibility premise for peers
-- that remain silent, and no claim about time or processing after admission.
theorem withinOpportunities (ahead : Nat → List Bool) (served : Nat → Prop)
    (miss : ∀ t, ¬ served t → false ∈ ahead t ∧
      (ahead (t+1)).length ≤ ((ahead t).filter id).length)
    (start : Nat) : ∃ t, start ≤ t ∧ t ≤ start + (ahead start).length ∧ served t := by
  suffices ∀ n s, (ahead s).length ≤ n →
      ∃ t, s ≤ t ∧ t ≤ s + n ∧ served t from this _ start (Nat.le_refl _)
  intro n
  induction n with
  | zero =>
    intro s h
    by_cases hs : served s
    · exact ⟨s, by omega, by omega, hs⟩
    · have := shrinks _ (miss s hs).1
      omega
  | succ n ih =>
    intro s h
    by_cases hs : served s
    · exact ⟨s, by omega, by omega, hs⟩
    · obtain ⟨spent, remaining⟩ := miss s hs
      have := shrinks _ spent
      obtain ⟨t, hlo, hhi, ht⟩ := ih (s+1) (by omega)
      exact ⟨t, by omega, by omega, ht⟩

end AdmissionOrder
