import unbounded_protocol

/-!
Replay a single height of signed events in the existing agreement kernel.
The input includes all correct signers, in execution order. The faulty seats
can supply any vote. The parser, authentication, and completeness of the log
remain outside Lean. This checker covers signing choices and decision quorums,
not authorization to enter a particular round, host validity or persistence.
-/
namespace Tenderlink.Replay

structure Roster where
  weights : List Nat
  faulty : List Nat

def power (ns : List Nat) (w : Nat → Nat) (p : Nat → Bool) : Nat :=
  ns.foldr (fun n s => (if p n then w n else 0) + s) 0

theorem power_mass (ns : List Nat) (w : Nat → Nat) (p : Nat → Bool) :
    power ns w p = mass ns w (fun n => p n = true) := by
  induction ns with
  | nil => rfl
  | cons n ns ih =>
    simp only [power, mass, List.foldr_cons] at *
    by_cases h : p n = true <;> simp [h, ih]

namespace Roster

def seats (c : Roster) := List.range c.weights.length
def weight (c : Roster) (n : Nat) := c.weights[n]?.getD 0
def total (c : Roster) := power c.seats c.weight (fun _ => true)
def correct (c : Roster) (n : Nat) := decide (n ∈ c.seats ∧ n ∉ c.faulty)
def bound (c : Roster) :=
  decide (3 * power c.seats c.weight (fun n => decide (n ∈ c.faulty)) ≤ c.total)
def quorum (c : Roster) (p : Nat → Bool) :=
  decide (2 * c.total < 3 * power c.seats c.weight (fun n => !c.correct n || p n))

noncomputable def network (c : Roster) (h : c.bound) : Network Nat where
  roster := c.seats
  weight := c.weight
  faulty := fun n => n ∈ c.faulty
  faultBound := by simpa [bound, total, power_mass] using h

theorem correct_iff {c : Roster} {n : Nat} (h : c.bound) :
    c.correct n ↔ (c.network h).toQuorums.correct n := by
  simp [correct, network, Network.toQuorums, Network.correct]

theorem quorum_iff {c : Roster} (h : c.bound) (p : Nat → Bool) :
    c.quorum p ↔ (c.network h).toQuorums.quorum (fun n =>
        ¬ (c.network h).toQuorums.correct n ∨ p n) := by
  have splitImp (a b : Prop) : (a → b) ↔ ¬a ∨ b := by by_cases ha : a <;> simp [ha]
  simp [quorum, total, power_mass, correct, network, Network.toQuorums,
    Network.correct, Network.quorum, Network.total, splitImp]

end Roster

abbrev Votes := List (Nat × Nat × Option Nat)

def seen (votes : Votes) (n r : Nat) : Bool :=
  votes.any fun b => b.1 == n && b.2.1 == r

theorem seen_iff {votes : Votes} {n r : Nat} :
    seen votes n r ↔ ∃ v, (n, r, v) ∈ votes := by
  simp [seen, List.any_eq_true]

structure History where
  pv : Votes := []
  pc : Votes := []
  round : Nat → Nat := fun _ => 0
  locked : Nat → Option Nat := fun _ => none
  lockRound : Nat → Nat := fun _ => 0

inductive Event where
  | enter (n r : Nat)
  | prevote (n r : Nat) (v prior : Option Nat)
  | precommit (n r : Nat) (v : Option Nat)
  | output (r v : Nat)

def polka (c : Roster) (s : History) (r v : Nat) :=
  c.quorum (fun i => decide ((i, r, some v) ∈ s.pv))

def allowed (c : Roster) (s : History) (n : Nat) (v prior : Option Nat) :=
  decide (v = none ∨ s.locked n = none ∨ s.locked n = v) ||
    match v, prior with
    | some x, some t => decide (s.lockRound n ≤ t ∧ t < s.round n) && polka c s t x
    | _, _ => false

def enabled (c : Roster) (s : History) : Event → Bool
  | .enter n r => c.correct n && decide (s.round n < r)
  | .prevote n r v t => c.correct n && (s.round n == r) && !seen s.pv n r && allowed c s n v t
  | .precommit n r v =>
    c.correct n && (s.round n == r) && seen s.pv n r && !seen s.pc n r &&
      match v with
      | none => true
      | some x => polka c s r x
  | .output r v => c.quorum (fun i => decide ((i, r, some v) ∈ s.pc))

def advance (s : History) : Event → History
  | .enter n r => { s with round := fun m => if m = n then r else s.round m }
  | .prevote n r v _ => { s with pv := (n, r, v) :: s.pv }
  | .precommit n r v => { s with
      pc := (n, r, v) :: s.pc
      locked := fun m => if m = n then (if v = none then s.locked m else v) else s.locked m
      lockRound := fun m => if m = n then (if v = none then s.lockRound m else r) else s.lockRound m }
  | .output _ _ => s

def run (c : Roster) (s : History) : List Event → Bool
  | [] => true
  | e :: es => enabled c s e && run c (advance s e) es

def accepts (c : Roster) (events : List Event) := c.bound && run c {} events

noncomputable section
variable {c : Roster} {s : History} {n r v : Nat}

def project (q : Quorums Nat) (s : History) : State Nat Nat where
  pv := fun i t x => ¬ q.correct i ∨ (i, t, x) ∈ s.pv
  pc := fun i t x => ¬ q.correct i ∨ (i, t, x) ∈ s.pc
  round := s.round
  locked := s.locked
  lockRound := s.lockRound

theorem polka_ok (h : c.bound) (hp : polka c s r v) :
    (project (c.network h).toQuorums s).polka (c.network h).toQuorums r v := by
  rw [polka, Roster.quorum_iff h] at hp
  simpa [State.polka, project] using hp

theorem output_ok (h : c.bound) (ho : enabled c s (.output r v)) :
    (project (c.network h).toQuorums s).decision (c.network h).toQuorums r v := by
  rw [enabled, Roster.quorum_iff h] at ho
  simpa [State.decision, project] using ho

theorem allowed_ok {x t : Option Nat} (h : c.bound) (ha : allowed c s n x t) :
    (project (c.network h).toQuorums s).mayPV (c.network h).toQuorums n x := by
  simp only [allowed, Bool.or_eq_true, decide_eq_true_eq] at ha
  unfold State.mayPV
  rcases ha with (nil | empty | same) | justified
  · exact .inl nil
  · exact .inr (.inl empty)
  · exact .inr (.inr (.inl same))
  · cases x <;> cases t <;> simp at justified
    exact .inr (.inr (.inr ⟨_, _, rfl, justified.1.1, justified.1.2, polka_ok h justified.2⟩))

private theorem first_vote {q : Quorums Nat} {votes : Votes}
    (hc : q.correct n) (fresh : seen votes n r = false) :
    ∀ x, ¬ (¬ q.correct n ∨ (n, r, x) ∈ votes) := by
  intro x hx
  have hit := (seen_iff.mpr ⟨x, hx.resolve_left (fun h => h hc)⟩)
  simp [fresh] at hit

private theorem record_enter {q : Quorums Nat} :
    project q (advance s (.enter n r)) = (project q s).enter n r := by
  simp [project, advance, State.enter]
  funext m
  by_cases he : m = n <;> simp [he]

private theorem record_pv {q : Quorums Nat} {x t : Option Nat} :
    project q (advance s (.prevote n (s.round n) x t)) = (project q s).addPV n x := by
  simp [project, advance, State.addPV, or_assoc, or_comm, or_left_comm]

private theorem record_pc {q : Quorums Nat} {x : Option Nat} :
    project q (advance s (.precommit n (s.round n) x)) = (project q s).addPC n x := by
  simp [project, advance, State.addPC, or_assoc, or_comm, or_left_comm]

/-- Every accepted event is a real step of the existing protocol theorem. -/
theorem enabled_step {e : Event} (h : c.bound) (ok : enabled c s e) :
    Step (c.network h).toQuorums (project (c.network h).toQuorums s)
      (project (c.network h).toQuorums (advance s e)) := by
  cases e with
  | enter i t =>
    simp only [enabled, Bool.and_eq_true, decide_eq_true_eq] at ok
    rw [record_enter]
    exact Step.enter (project (c.network h).toQuorums s) i t ((Roster.correct_iff h).mp ok.1) ok.2
  | prevote i t x prior =>
    simp only [enabled, Bool.and_eq_true, beq_iff_eq, Bool.not_eq_true'] at ok
    obtain ⟨⟨⟨hc, rfl⟩, fresh⟩, auth⟩ := ok
    rw [record_pv]
    have correct := (Roster.correct_iff h).mp hc
    exact Step.pv _ i x correct (first_vote correct fresh) (allowed_ok h auth)
  | precommit i t x =>
    simp only [enabled, Bool.and_eq_true, beq_iff_eq, Bool.not_eq_true'] at ok
    obtain ⟨⟨⟨⟨hc, rfl⟩, before⟩, fresh⟩, auth⟩ := ok
    rw [record_pc]
    have correct := (Roster.correct_iff h).mp hc
    obtain ⟨u, hu⟩ := seen_iff.mp before
    refine Step.pc _ i x correct ⟨u, Or.inr hu⟩ (first_vote correct fresh) ?_
    intro y he
    subst x
    exact polka_ok h auth
  | output => exact Step.stutter _

private theorem preserved {q : Quorums Nat} {a b : State Nat Nat} (step : Step q a b)
    (d : a.decision q r v) : b.decision q r v := by
  apply q.mono _ d
  intro i hi
  cases step with
  | pc => exact Or.inl hi
  | _ => exact hi

/-- Each output has a quorum at that prefix. Later events preserve it. -/
theorem run_ok {es : List Event} (h : c.bound) (ok : run c s es)
    (start : Reachable (c.network h).toQuorums (project (c.network h).toQuorums s)) :
    ∃ z : State Nat Nat, Reachable (c.network h).toQuorums z ∧
      (∀ t x, (project (c.network h).toQuorums s).decision (c.network h).toQuorums t x →
        z.decision (c.network h).toQuorums t x) ∧
      (∀ t x, Event.output t x ∈ es → z.decision (c.network h).toQuorums t x) := by
  induction es generalizing s with
  | nil => exact ⟨_, start, fun _ _ hd => hd, by simp⟩
  | cons e es ih =>
    simp only [run, Bool.and_eq_true] at ok
    have step := enabled_step h ok.1
    obtain ⟨z, hz, keep, out⟩ := ih ok.2 (.next start step)
    refine ⟨z, hz, fun _ _ hd => keep _ _ (preserved step hd), ?_⟩
    intro t x found
    rcases List.mem_cons.mp found with he | later
    · subst e
      exact keep t x (output_ok h ok.1)
    · exact out t x later

/-- Acceptance checks the local steps and quorums. It never compares two
outputs. Their equality follows from weighted agreement at this height. -/
theorem signed_agreement {es : List Event} (ok : accepts c es)
    {r₁ r₂ x y : Nat} (first : Event.output r₁ x ∈ es) (second : Event.output r₂ y ∈ es) :
    x = y := by
  simp only [accepts, Bool.and_eq_true] at ok
  have init : Reachable (c.network ok.1).toQuorums (project (c.network ok.1).toQuorums {}) := by
    have he : project (c.network ok.1).toQuorums {} =
        State.initial (c.network ok.1).toQuorums := by simp [project, State.initial]
    rw [he]
    exact .initial
  obtain ⟨_, reached, _, out⟩ := run_ok ok.1 ok.2 init
  exact weighted_agreement (c.network ok.1) reached (out _ _ first) (out _ _ second)

#print axioms Tenderlink.Replay.enabled_step
#print axioms Tenderlink.Replay.run_ok
#print axioms Tenderlink.Replay.signed_agreement

end
end Tenderlink.Replay
