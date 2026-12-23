import unbounded_protocol

/-!
A refinement for open-world symbolic adversaries. Only the fixed correct keys
obey the kernel rules. Every other key can change its entire state arbitrarily,
including deleting history. No agreement/reachability predicate is an action guard.
-/
namespace Tenderlink.Adversary
noncomputable section
universe u v
variable {Node : Type u} {Value : Type v}

/-- Forget outsider local fields and grant outsiders every semantic vote. -/
def complete (Q : Quorums Node) (S : State Node Value) : State Node Value := by
  classical
  exact {
    pv := fun n r v => if Q.correct n then S.pv n r v else True
    pc := fun n r v => if Q.correct n then S.pc n r v else True
    round := fun n => if Q.correct n then S.round n else 0
    locked := fun n => if Q.correct n then S.locked n else none
    lockRound := fun n => if Q.correct n then S.lockRound n else 0 }

private theorem state_ext {S T : State Node Value}
    (pv : S.pv = T.pv) (pc : S.pc = T.pc) (round : S.round = T.round)
    (locked : S.locked = T.locked) (lockRound : S.lockRound = T.lockRound) : S = T := by
  cases S
  cases T
  simp_all

/-- Equality of all fields/history belonging to the fixed correct keys only. -/
structure CorrectFrame (Q : Quorums Node) (S T : State Node Value) : Prop where
  pv : ∀ n, Q.correct n → ∀ r v, S.pv n r v ↔ T.pv n r v
  pc : ∀ n, Q.correct n → ∀ r v, S.pc n r v ↔ T.pc n r v
  round : ∀ n, Q.correct n → S.round n = T.round n
  locked : ∀ n, Q.correct n → S.locked n = T.locked n
  lockRound : ∀ n, Q.correct n → S.lockRound n = T.lockRound n

/-- Outsider histories and local fields are completely unconstrained initially. -/
structure Initial (Q : Quorums Node) (S : State Node Value) : Prop where
  pv : ∀ n, Q.correct n → ∀ r v, ¬ S.pv n r v
  pc : ∀ n, Q.correct n → ∀ r v, ¬ S.pc n r v
  round : ∀ n, Q.correct n → S.round n = 0
  locked : ∀ n, Q.correct n → S.locked n = none
  lockRound : ∀ n, Q.correct n → S.lockRound n = 0

variable {Q : Quorums Node} {S T : State Node Value}

theorem pv_subset (n : Node) (r : Nat) (v : Option Value)
    (h : S.pv n r v) : (complete Q S).pv n r v := by
  classical
  by_cases hc : Q.correct n <;> simp [complete, hc, h]

theorem pc_subset (n : Node) (r : Nat) (v : Option Value)
    (h : S.pc n r v) : (complete Q S).pc n r v := by
  classical
  by_cases hc : Q.correct n <;> simp [complete, hc, h]

theorem polka_lift {r : Nat} {v : Value} (h : S.polka Q r v) :
    (complete Q S).polka Q r v :=
  Q.mono (fun n hn => pv_subset n r (some v) hn) h

theorem decision_lift {r : Nat} {v : Value} (h : S.decision Q r v) :
    (complete Q S).decision Q r v :=
  Q.mono (fun n hn => pc_subset n r (some v) hn) h

theorem frame_stutters (h : CorrectFrame Q S T) : complete Q S = complete Q T := by
  classical
  apply state_ext
  · funext n r v
    by_cases hc : Q.correct n
    · simp [complete, hc, h.pv n hc]
    · simp [complete, hc]
  · funext n r v
    by_cases hc : Q.correct n
    · simp [complete, hc, h.pc n hc]
    · simp [complete, hc]
  · funext n
    by_cases hc : Q.correct n
    · simp [complete, hc, h.round n hc]
    · simp [complete, hc]
  · funext n
    by_cases hc : Q.correct n
    · simp [complete, hc, h.locked n hc]
    · simp [complete, hc]
  · funext n
    by_cases hc : Q.correct n
    · simp [complete, hc, h.lockRound n hc]
    · simp [complete, hc]

theorem initial_projects (h : Initial Q S) : complete Q S = State.initial Q := by
  classical
  apply state_ext
  · funext n r v
    by_cases hc : Q.correct n
    · simp [complete, State.initial, hc, h.pv n hc]
    · simp [complete, State.initial, hc]
  · funext n r v
    by_cases hc : Q.correct n
    · simp [complete, State.initial, hc, h.pc n hc]
    · simp [complete, State.initial, hc]
  · funext n
    by_cases hc : Q.correct n
    · simp [complete, State.initial, hc, h.round n hc]
    · simp [complete, State.initial, hc]
  · funext n
    by_cases hc : Q.correct n
    · simp [complete, State.initial, hc, h.locked n hc]
    · simp [complete, State.initial, hc]
  · funext n
    by_cases hc : Q.correct n
    · simp [complete, State.initial, hc, h.lockRound n hc]
    · simp [complete, State.initial, hc]

private theorem complete_addPV (n : Node) (v : Option Value) (hn : Q.correct n) :
    complete Q (S.addPV n v) = (complete Q S).addPV n v := by
  classical
  apply state_ext
  · funext m r w
    by_cases hc : Q.correct m
    · simp [complete, State.addPV, hc, hn]
    · have ne : m ≠ n := fun he => hc (he ▸ hn)
      simp [complete, State.addPV, hc, hn, ne]
  · rfl
  · rfl
  · rfl
  · rfl

private theorem complete_addPC (n : Node) (v : Option Value) (hn : Q.correct n) :
    complete Q (S.addPC n v) = (complete Q S).addPC n v := by
  classical
  apply state_ext
  · rfl
  · funext m r w
    by_cases hc : Q.correct m
    · simp [complete, State.addPC, hc, hn]
    · have ne : m ≠ n := fun he => hc (he ▸ hn)
      simp [complete, State.addPC, hc, hn, ne]
  · rfl
  · funext m
    by_cases hc : Q.correct m
    · simp [complete, State.addPC, hc]
    · have ne : m ≠ n := fun he => hc (he ▸ hn)
      simp [complete, State.addPC, hc, ne]
  · funext m
    by_cases hc : Q.correct m
    · simp [complete, State.addPC, hc, hn]
    · have ne : m ≠ n := fun he => hc (he ▸ hn)
      simp [complete, State.addPC, hc, ne]

private theorem complete_enter (n : Node) (r : Nat) (hn : Q.correct n) :
    complete Q (S.enter n r) = (complete Q S).enter n r := by
  classical
  apply state_ext
  · rfl
  · rfl
  · funext m
    by_cases hc : Q.correct m
    · simp [complete, State.enter, hc]
    · have ne : m ≠ n := fun he => hc (he ▸ hn)
      simp [complete, State.enter, hc, ne]
  · rfl
  · rfl

/-- Actual-evidence local guards lift; the projected state is not a guard. -/
theorem local_projects (h : Step Q S T) : Step Q (complete Q S) (complete Q T) := by
  classical
  cases h with
  | pv n v hc fresh allowed =>
    rw [complete_addPV n v hc]
    apply Step.pv _ n v hc
    · simpa [complete, hc] using fresh
    · rcases allowed with nil | unlocked | same | ⟨w, r, he, hl, hr, hp⟩
      · exact Or.inl nil
      · exact Or.inr (Or.inl (by simpa [complete, hc] using unlocked))
      · exact Or.inr (Or.inr (Or.inl (by simpa [complete, hc] using same)))
      · exact Or.inr (Or.inr (Or.inr ⟨w, r, he,
          by simpa [complete, hc] using hl,
          by simpa [complete, hc] using hr, polka_lift hp⟩))
  | pc n v hc phase fresh backed =>
    rw [complete_addPC n v hc]
    apply Step.pc _ n v hc
    · simpa [complete, hc] using phase
    · simpa [complete, hc] using fresh
    · intro w hw
      simpa [complete, hc] using polka_lift (backed w hw)
  | enter n r hc increase =>
    rw [complete_enter n r hc]
    exact Step.enter _ n r hc (by simpa [complete, hc] using increase)
  | stutter => exact Step.stutter _

/-- Real correct actions use actual current evidence. Outsiders may update every
outsider field/history arbitrarily, with no monotonicity or voting restriction. -/
inductive OpenStep (Q : Quorums Node) : State Node Value → State Node Value → Prop
  | kernel {S T : State Node Value} : Step Q S T → OpenStep Q S T
  | outsider {S T : State Node Value} : CorrectFrame Q S T → OpenStep Q S T

theorem step_projects (h : OpenStep Q S T) : Step Q (complete Q S) (complete Q T) := by
  cases h with
  | kernel hs => exact local_projects hs
  | outsider hf => rw [frame_stutters hf]; exact Step.stutter _

inductive OpenReachable (Q : Quorums Node) : State Node Value → Prop
  | initial {S : State Node Value} : Initial Q S → OpenReachable Q S
  | next {S T : State Node Value} : OpenReachable Q S → OpenStep Q S T → OpenReachable Q T

theorem reachable_projects (h : OpenReachable Q S) : Reachable Q (complete Q S) := by
  induction h with
  | initial hi => rw [initial_projects hi]; exact Reachable.initial
  | next _ hs ih => exact Reachable.next ih (step_projects hs)

theorem certificate_agreement (h : OpenReachable Q S) {r s : Nat} {v w : Value}
    (hv : S.decision Q r v) (hw : S.decision Q s w) : v = w :=
  Tenderlink.agreement (reachable_projects h) (decision_lift hv) (decision_lift hw)

/-- Finite open-world continuations, with no fixed length bound. -/
inductive Path (Q : Quorums Node) : State Node Value → State Node Value → Prop
  | refl (S : State Node Value) : Path Q S S
  | next {S T U : State Node Value} : Path Q S T → OpenStep Q T U → Path Q S U

theorem Path.reachable (h : Path Q S T) (hs : OpenReachable Q S) : OpenReachable Q T := by
  induction h with
  | refl => exact hs
  | next _ step ih => exact OpenReachable.next ih step

theorem Path.completed_pc_mono (h : Path Q S T) {n : Node} {r : Nat} {v : Option Value}
    (hp : (complete Q S).pc n r v) : (complete Q T).pc n r v := by
  induction h with
  | refl => exact hp
  | next _ step ih => exact (step_projects step).pc_mono ih

/-- Certificates at different positions of a finite history agree, even if the
real outsider history has forgotten all evidence from the first certificate. -/
theorem finite_time_agreement (hs : OpenReachable Q S) (path : Path Q S T)
    {r s : Nat} {v w : Value} (hv : S.decision Q r v) (hw : T.decision Q s w) : v = w := by
  have hv' : (complete Q T).decision Q r v :=
    Q.mono (fun _ hp => path.completed_pc_mono hp) (decision_lift hv)
  exact Tenderlink.agreement (reachable_projects (path.reachable hs)) hv' (decision_lift hw)

/-- Every finite prefix of an arbitrary infinite open-world behavior projects. -/
theorem behavior_reachable (trace : Nat → State Node Value)
    (start : Initial Q (trace 0)) (steps : ∀ i, OpenStep Q (trace i) (trace (i + 1)))
    (i : Nat) : OpenReachable Q (trace i) := by
  induction i with
  | zero => exact OpenReachable.initial start
  | succ i ih => exact OpenReachable.next ih (steps i)

/-- No delivery, fairness, adversary strategy/knowledge or termination premise. -/
theorem execution_agreement (trace : Nat → State Node Value)
    (start : Initial Q (trace 0)) (steps : ∀ i, OpenStep Q (trace i) (trace (i + 1)))
    {i j r s : Nat} {v w : Value}
    (hv : (trace i).decision Q r v) (hw : (trace j).decision Q s w) : v = w :=
  Tenderlink.execution_agreement (fun k => complete Q (trace k)) (initial_projects start)
    (fun k => step_projects (steps k)) (decision_lift hv) (decision_lift hw)

/-- The weighted bound applies to the fixed cumulative excluded set in C,
not to a time-varying currently-compromised subset. -/
theorem weighted_execution_agreement (C : Network Node) (trace : Nat → State Node Value)
    (start : Initial C.toQuorums (trace 0))
    (steps : ∀ i, OpenStep C.toQuorums (trace i) (trace (i + 1)))
    {i j r s : Nat} {v w : Value}
    (hv : (trace i).decision C.toQuorums r v)
    (hw : (trace j).decision C.toQuorums s w) : v = w :=
  execution_agreement trace start steps hv hw

/-- Events are an external classification of keys ever excluded while evidence
for this height is accepted, not merely keys currently controlled at an instant. -/
def everExcluded (excluded : Nat → Node → Prop) (n : Node) : Prop :=
  ∃ t, excluded t n

def cumulativeNetwork (roster : List Node) (weight : Node → Nat)
    (excluded : Nat → Node → Prop)
    (bound : 3 * mass roster weight (everExcluded excluded) ≤ mass roster weight (fun _ => True)) :
    Network Node where
  roster := roster
  weight := weight
  faulty := everExcluded excluded
  faultBound := bound

theorem cumulative_correct_iff (roster : List Node) (weight : Node → Nat)
    (excluded : Nat → Node → Prop) (bound) (n : Node) :
    (cumulativeNetwork roster weight excluded bound).toQuorums.correct n ↔
      n ∈ roster ∧ ∀ t, ¬ excluded t n := by
  simp [cumulativeNetwork, Network.toQuorums, Network.correct, everExcluded]

/-- An explicit adaptive-classification specialization. The rules still apply
only to never-excluded keys; identifying them with real whole-height rule
followers, including future evidence acceptance, is the correspondence premise. -/
theorem cumulative_execution_agreement (roster : List Node) (weight : Node → Nat)
    (excluded : Nat → Node → Prop)
    (bound : 3 * mass roster weight (everExcluded excluded) ≤ mass roster weight (fun _ => True))
    (trace : Nat → State Node Value)
    (start : Initial (cumulativeNetwork roster weight excluded bound).toQuorums (trace 0))
    (steps : ∀ i, OpenStep (cumulativeNetwork roster weight excluded bound).toQuorums
      (trace i) (trace (i + 1)))
    {i j r s : Nat} {v w : Value}
    (hv : (trace i).decision (cumulativeNetwork roster weight excluded bound).toQuorums r v)
    (hw : (trace j).decision (cumulativeNetwork roster weight excluded bound).toQuorums s w) : v = w :=
  execution_agreement trace start steps hv hw

/-- A concrete symbolic outsider update: replace ALL outsider data by an
arbitrary template. Correct-key fields are retained exactly. -/
def overwriteOutsiders (Q : Quorums Node) (S U : State Node Value) : State Node Value := by
  classical
  exact {
    pv := fun n r v => if Q.correct n then S.pv n r v else U.pv n r v
    pc := fun n r v => if Q.correct n then S.pc n r v else U.pc n r v
    round := fun n => if Q.correct n then S.round n else U.round n
    locked := fun n => if Q.correct n then S.locked n else U.locked n
    lockRound := fun n => if Q.correct n then S.lockRound n else U.lockRound n }

/-- Every field belonging to one key, including both entire histories. -/
def keyView (S : State Node Value) (n : Node) :=
  (S.pv n, S.pc n, S.round n, S.locked n, S.lockRound n)

theorem overwrite_frame (U : State Node Value) : CorrectFrame Q S (overwriteOutsiders Q S U) := by
  classical
  constructor <;> intro n hc <;> simp [overwriteOutsiders, hc]

theorem overwrite_outside (U : State Node Value) {n : Node} (hc : ¬ Q.correct n) :
    keyView (overwriteOutsiders Q S U) n = keyView U n := by
  classical
  simp [keyView, overwriteOutsiders, hc]

theorem arbitrary_outsider_step (U : State Node Value) :
    OpenStep Q S (overwriteOutsiders Q S U) :=
  OpenStep.outsider (overwrite_frame U)

namespace Tests
/-- A positive-weight trusted signer and a positive-weight outsider: W=4,F=1.
The trusted weight 3 can form a strict quorum without outsider participation. -/
def network : Network Bool where
  roster := [true, false]
  weight := fun n => if n then 3 else 1
  faulty := fun n => n = false
  faultBound := by simp [mass]

private theorem trusted : network.toQuorums.correct true := by
  simp [Network.toQuorums, Network.correct, network]

private theorem outside : ¬ network.toQuorums.correct false := by
  simp [Network.toQuorums, Network.correct, network]

private theorem trusted_quorum {P : Bool → Prop} (hp : P true) :
    network.toQuorums.quorum P := by
  classical
  by_cases hf : P false <;>
    simp [Network.toQuorums, Network.quorum, Network.total, network, mass, hp, hf]

private def empty : State Bool Value where
  pv := fun _ _ _ => False
  pc := fun _ _ _ => False
  round := fun _ => 0
  locked := fun _ => none
  lockRound := fun _ => 0

/-- For every round/value and TWO arbitrary full outsider templates, a real
trusted certificate is reachable, followed by a genuinely arbitrary outsider
update. Both pre/post outsider views are exactly the requested templates.
This includes equivocation templates followed by completely empty histories. -/
theorem arbitrary_round_with_outsider_updates (r : Nat) (v : Value)
    (A B : State Bool Value) :
    ∃ S T : State Bool Value,
      OpenReachable network.toQuorums S ∧ OpenReachable network.toQuorums T ∧
      OpenStep network.toQuorums S T ∧
      keyView S false = keyView A false ∧ keyView T false = keyView B false ∧
      S.pv true r (some v) ∧ S.pc true r (some v) ∧
      T.pv true r (some v) ∧ T.pc true r (some v) ∧
      S.decision network.toQuorums r v ∧ T.decision network.toQuorums r v := by
  let S0 : State Bool Value := overwriteOutsiders network.toQuorums empty A
  have hi : Initial network.toQuorums S0 := by
    constructor <;> intro n hc <;> simp [S0, overwriteOutsiders, empty, hc]
  have h0 : OpenReachable network.toQuorums S0 := OpenReachable.initial hi
  have ready : ∃ S : State Bool Value, OpenReachable network.toQuorums S ∧
      S.round true = r ∧ S.locked true = none ∧
      (∀ t u, ¬ S.pv true t u) ∧ (∀ t u, ¬ S.pc true t u) ∧
      keyView S false = keyView A false := by
    cases r with
    | zero =>
      refine ⟨S0, h0, ?_, ?_, ?_, ?_, overwrite_outside A outside⟩ <;>
        simp [S0, overwriteOutsiders, empty, trusted]
    | succ k =>
      let S1 := S0.enter true (k + 1)
      have hs : OpenReachable network.toQuorums S1 := OpenReachable.next h0
        (OpenStep.kernel (Step.enter S0 true (k + 1) trusted
          (by simp [S0, overwriteOutsiders, empty, trusted])))
      refine ⟨S1, hs, ?_, ?_, ?_, ?_, ?_⟩
      · simp [S1, State.enter]
      · simp [S1, S0, State.enter, overwriteOutsiders, empty, trusted]
      · simp [S1, S0, State.enter, overwriteOutsiders, empty, trusted]
      · simp [S1, S0, State.enter, overwriteOutsiders, empty, trusted]
      · simpa [S1, keyView, State.enter] using (overwrite_outside (S := empty) A outside)
  obtain ⟨S, hs, round, unlocked, noPV, noPC, view⟩ := ready
  let P := S.addPV true (some v)
  have hP : OpenReachable network.toQuorums P := OpenReachable.next hs
    (OpenStep.kernel (Step.pv S true (some v) trusted (noPV (S.round true))
      (Or.inr (Or.inl unlocked))))
  have pv : P.pv true r (some v) := Or.inr ⟨rfl, round.symm, rfl⟩
  have hp : P.polka network.toQuorums r v := trusted_quorum pv
  let C := P.addPC true (some v)
  have hC : OpenReachable network.toQuorums C := OpenReachable.next hP
    (OpenStep.kernel (Step.pc P true (some v) trusted ⟨some v, round ▸ pv⟩
      (noPC (S.round true)) (by intro x hx; cases hx; exact round ▸ hp)))
  have pc : C.pc true r (some v) := Or.inr ⟨rfl, round.symm, rfl⟩
  let T := overwriteOutsiders network.toQuorums C B
  have step : OpenStep network.toQuorums C T := arbitrary_outsider_step B
  have tpv : T.pv true r (some v) := by
    simpa [T, overwriteOutsiders, trusted, C, State.addPC] using pv
  have tpc : T.pc true r (some v) := by simpa [T, overwriteOutsiders, trusted] using pc
  refine ⟨C, T, hC, OpenReachable.next hC step, step, ?_, overwrite_outside B outside,
    pv, pc, tpv, tpc, trusted_quorum pc, trusted_quorum tpc⟩
  simpa [C, P, keyView, State.addPV, State.addPC] using view
/-- Closed Boolean nonvacuity control: the outsider equivocates on BOTH values,
then erases its entire PC history. A real trusted decision exists on both sides. -/
theorem equivocate_then_forget (r : Nat) :
    ∃ S T : State Bool Bool,
      OpenReachable network.toQuorums S ∧ OpenReachable network.toQuorums T ∧
      OpenStep network.toQuorums S T ∧
      S.pc false r (some true) ∧ S.pc false r (some false) ∧
      (∀ t v, ¬ T.pc false t v) ∧
      S.pc true r (some true) ∧ T.pc true r (some true) ∧
      S.decision network.toQuorums r true ∧ T.decision network.toQuorums r true := by
  let A : State Bool Bool := { empty with pc := fun _ _ _ => True }
  obtain ⟨S, T, hs, ht, step, av, bv, _, pc, _, tpc, hd, htd⟩ :=
    arbitrary_round_with_outsider_updates r true A empty
  have apc : S.pc false = A.pc false := congrArg (fun x => x.2.1) av
  have bpc : T.pc false = (empty : State Bool Bool).pc false := congrArg (fun x => x.2.1) bv
  refine ⟨S, T, hs, ht, step, ?_, ?_, ?_, pc, tpc, hd, htd⟩
  · rw [apc]; trivial
  · rw [apc]; trivial
  · rw [bpc]; exact fun _ _ h => h
end Tests

#print axioms cumulative_correct_iff
#print axioms cumulative_execution_agreement
#print axioms Tests.equivocate_then_forget
#print axioms overwrite_frame
#print axioms overwrite_outside
#print axioms arbitrary_outsider_step
#print axioms Tests.arbitrary_round_with_outsider_updates
#print axioms pv_subset
#print axioms pc_subset
#print axioms polka_lift
#print axioms decision_lift
#print axioms frame_stutters
#print axioms initial_projects
#print axioms local_projects
#print axioms step_projects
#print axioms reachable_projects
#print axioms certificate_agreement
#print axioms Path.reachable
#print axioms Path.completed_pc_mono
#print axioms finite_time_agreement
#print axioms behavior_reachable
#print axioms execution_agreement
#print axioms weighted_execution_agreement

end
end Tenderlink.Adversary
