import Std

/-!
RX-timeout redundancy in an explicit metadata transition relation, not a proof
of Rust semantics. The relation admits PC occupancy growth, unchanged timers,
PC-timer arming with positive increment, positive-round start/clear, and round-0
height start without clearing rows. The report lists the Rust connection duties.
No constructor assumes the final redundancy claim, no-Expired invariant, or
absence of a quorum. `driveExit` is the negation of the actual bottom guard.
-/
namespace TenderlinkRxTimeout

variable {Signer Value : Type}
abbrev Row (Signer Value : Type) := Signer → Option Value

def Occupied (row : Row Signer Value) (p : Signer) : Prop := ∃ v, row p = some v

def put [DecidableEq Signer] (row : Row Signer Value) (p : Signer) (v : Value) : Row Signer Value :=
  fun q => if q = p then some v else row q

/-- `own` is the current OWN-protection predicate. `replace` abstracts both
    content-equality and same-frame-quorum permission: neither affects occupancy. -/
noncomputable def mergeOne [DecidableEq Signer] (row : Row Signer Value)
    (own : Signer → Prop) (p : Signer) (v : Value) (replace : Prop) : Row Signer Value := by
  classical
  exact if own p then row else if row p = none ∨ replace then put row p v else row

theorem mergeOne_mono [DecidableEq Signer] (row : Row Signer Value)
    (own : Signer → Prop) (p : Signer) (v : Value) (replace : Prop) :
    ∀ q, Occupied row q → Occupied (mergeOne row own p v replace) q := by
  classical
  intro q hq
  by_cases hp : own p
  · simpa [mergeOne, hp] using hq
  · by_cases hw : row p = none ∨ replace
    · by_cases heq : q = p
      · subst q
        exact ⟨v, by simp [mergeOne, hp, hw, put]⟩
      · simpa [Occupied, mergeOne, hp, hw, put, heq] using hq
    · simpa [mergeOne, hp, hw] using hq

theorem mergeOne_covers [DecidableEq Signer] (row : Row Signer Value)
    (own : Signer → Prop) (p : Signer) (v : Value) (replace : Prop)
    (ownOccupied : own p → Occupied row p) :
    Occupied (mergeOne row own p v replace) p := by
  classical
  by_cases hp : own p
  · simpa [mergeOne, hp] using ownOccupied hp
  · cases hrow : row p with
    | none => exact ⟨v, by simp [mergeOne, hp, hrow, put]⟩
    | some old => exact mergeOne_mono row own p v replace p ⟨old, hrow⟩

/-- The input list contains only the already accepted, current-round PC records;
    all other source-loop positions are occupancy stutters. Permission may depend
    arbitrarily on the current row, record, or the enclosing frame. -/
noncomputable def mergeAll [DecidableEq Signer] (row : Row Signer Value)
    (own : Signer → Prop) (permission : Row Signer Value → Signer → Value → Prop) :
    List (Signer × Value) → Row Signer Value
  | [] => row
  | (p, v) :: rest => mergeAll (mergeOne row own p v (permission row p v)) own permission rest

theorem mergeAll_mono [DecidableEq Signer] (own : Signer → Prop)
    (permission : Row Signer Value → Signer → Value → Prop)
    (inputs : List (Signer × Value)) (row : Row Signer Value) :
    ∀ p, Occupied row p → Occupied (mergeAll row own permission inputs) p := by
  induction inputs generalizing row with
  | nil => exact fun _ h => h
  | cons input rest ih =>
      intro p hp
      apply ih
      exact mergeOne_mono row own input.1 input.2 (permission row input.1 input.2) p hp

theorem mergeAll_covers [DecidableEq Signer] (own : Signer → Prop)
    (permission : Row Signer Value → Signer → Value → Prop)
    (inputs : List (Signer × Value)) (row : Row Signer Value)
    (ownOccupied : ∀ p, own p → Occupied row p) :
    ∀ p v, (p, v) ∈ inputs → Occupied (mergeAll row own permission inputs) p := by
  induction inputs generalizing row with
  | nil => simp
  | cons input rest ih =>
      intro p v member
      let next := mergeOne row own input.1 input.2 (permission row input.1 input.2)
      have ownNext : ∀ q, own q → Occupied next q := by
        intro q hq
        exact mergeOne_mono row own input.1 input.2 (permission row input.1 input.2) q (ownOccupied q hq)
      rcases List.mem_cons.mp member with same | tail
      · subst input
        exact mergeAll_mono own permission rest (mergeOne row own p v (permission row p v)) p
          (mergeOne_covers row own p v (permission row p v) (ownOccupied p))
      · exact ih next ownNext p v tail

structure State (Signer : Type) where
  round : Nat
  pc : Signer → Prop
  active : Bool
  remaining : Nat

abbrev RX (Signer : Type) := Nat → Signer → Prop

def Covered (rx : RX Signer) (s : State Signer) : Prop := ∀ p, rx s.round p → s.pc p

def Fresh (s : State Signer) : Prop := 0 < s.round ∧ (s.active = false ∨ 0 < s.remaining)

def Expired (s : State Signer) : Prop := s.active = true ∧ s.remaining = 0

def Inv (rx : RX Signer) (s : State Signer) : Prop := Covered rx s ∨ Fresh s

/-- Successful, non-elapsing metadata microsteps. `keep` allows arbitrary PC
    insertions/replacements and unrelated descriptor work; it cannot drop an
    occupied PC. `advance` is strictly increasing and resets timers and rows.
    Height start preserves rows, unlike ordinary round start. -/
inductive Step : State Signer → State Signer → Prop where
  | keep (s t : State Signer) (round : t.round = s.round)
      (rows : ∀ p, s.pc p → t.pc p)
      (active : t.active = s.active) (remaining : t.remaining = s.remaining) : Step s t
  | arm (s : State Signer) (base inc : Nat) (positive : 0 < inc) :
      Step s { s with active := true, remaining := base + inc * s.round }
  | advance (s : State Signer) (r : Nat) (increasing : s.round < r) :
      Step s ⟨r, fun _ => False, false, 0⟩
  | heightStart (s : State Signer) (zero : s.round = 0) :
      Step s { s with active := false, remaining := 0 }

theorem duration_positive {base inc round : Nat} (hi : 0 < inc) (hr : 0 < round) :
    0 < base + inc * round := by
  have hm := Nat.mul_pos hi hr
  omega

theorem invariant_step {rx : RX Signer} {s t : State Signer}
    (inv : Inv rx s) (step : Step s t) : Inv rx t := by
  cases step with
  | keep t hr rows ha ht =>
      rcases inv with cov | fresh
      · left
        intro p hp
        apply rows p
        apply cov p
        simpa [hr] using hp
      · right
        rcases fresh with ⟨positive, off | rem⟩
        · exact ⟨by simpa [hr] using positive, Or.inl (ha.trans off)⟩
        · exact ⟨by simpa [hr] using positive, Or.inr (by simpa [ht] using rem)⟩
  | arm base inc hi =>
      rcases inv with cov | fresh
      · exact Or.inl cov
      · exact Or.inr ⟨fresh.1, Or.inr (duration_positive hi fresh.1)⟩
  | advance r increasing =>
      exact Or.inr ⟨Nat.lt_of_le_of_lt (Nat.zero_le s.round) increasing, Or.inl rfl⟩
  | heightStart zero =>
      rcases inv with cov | fresh
      · exact Or.inl cov
      · exact Or.inr ⟨fresh.1, Or.inl rfl⟩

inductive Trace : State Signer → State Signer → Prop where
  | refl (s : State Signer) : Trace s s
  | cons {s t u : State Signer} (step : Step s t) (tail : Trace t u) : Trace s u

theorem invariant_trace {rx : RX Signer} {s t : State Signer}
    (trace : Trace s t) (inv : Inv rx s) : Inv rx t := by
  induction trace with
  | refl => exact inv
  | cons step tail ih => exact ih (invariant_step inv step)

theorem fresh_not_expired {s : State Signer} (fresh : Fresh s) : ¬ Expired s := by
  intro ex
  rcases ex with ⟨active, remaining⟩
  rcases fresh.2 with off | positive
  · rw [off] at active
    cases active
  · omega

def UnionPC (rx : RX Signer) (s : State Signer) (p : Signer) : Prop := s.pc p ∨ rx s.round p

theorem union_eq_of_covered {rx : RX Signer} {s : State Signer} (cov : Covered rx s) :
    UnionPC rx s = s.pc := by
  funext p
  apply propext
  exact ⟨fun h => h.elim id (cov p), Or.inl⟩

/-- Exact logical decomposition used at a successful nonterminal bottom return:
    either all RX signers are already occupied, or a newly started positive-round
    timer is unexpired. The exit premise is the actual row-only drive guard,
    not the desired union guard. `Q` needs no safety/intersection assumption. -/
theorem post_drive_union_disabled {rx : RX Signer} {before after : State Signer}
    (Q : (Signer → Prop) → Prop)
    (merged : Covered rx before)
    (trace : Trace before after)
    (driveExit : ¬ (Expired after ∧ Q after.pc)) :
    ¬ (Expired after ∧ Q (UnionPC rx after)) := by
  intro enabled
  rcases invariant_trace trace (Or.inl merged) with cov | fresh
  · apply driveExit
    exact ⟨enabled.1, by simpa [union_eq_of_covered cov] using enabled.2⟩
  · exact fresh_not_expired fresh enabled.1

/-- Integrated batch-merge/call corollary. RX coverage is derived, not assumed:
    every accepted current PC occurs in the eligible merge list, and protected
    own columns were occupied at entry. Later RX rounds may be arbitrary. -/
theorem merged_call_union_disabled [DecidableEq Signer]
    (Q : (Signer → Prop) → Prop) (rx : RX Signer)
    (row : Row Signer Value) (own : Signer → Prop)
    (permission : Row Signer Value → Signer → Value → Prop)
    (inputs : List (Signer × Value)) (r : Nat) (active : Bool) (remaining : Nat)
    (ownOccupied : ∀ p, own p → Occupied row p)
    (rxListed : ∀ p, rx r p → ∃ v, (p, v) ∈ inputs)
    (after : State Signer)
    (trace : Trace ⟨r, Occupied (mergeAll row own permission inputs), active, remaining⟩ after)
    (driveExit : ¬ (Expired after ∧ Q after.pc)) :
    ¬ (Expired after ∧ Q (UnionPC rx after)) := by
  apply post_drive_union_disabled Q ?_ trace driveExit
  intro p hp
  obtain ⟨v, member⟩ := rxListed p hp
  exact mergeAll_covers own permission inputs row ownOccupied p v member

#print axioms merged_call_union_disabled
#print axioms mergeOne_mono
#print axioms mergeOne_covers
#print axioms mergeAll_mono
#print axioms mergeAll_covers
#print axioms invariant_trace
#print axioms post_drive_union_disabled
end TenderlinkRxTimeout
