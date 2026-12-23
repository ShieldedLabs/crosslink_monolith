import unbounded_protocol

/-! Kernel-checked nonvacuity witnesses and protocol-rule boundary checks. -/
namespace Tenderlink.Tests
noncomputable section

/-- One correct positive-weight signer is enough for a nonvacuous safety model. -/
def solo : Network Unit where
  roster := [()]
  weight := fun _ => 1
  faulty := fun _ => False
  faultBound := by simp [mass]

theorem solo_correct : solo.toQuorums.correct () := by
  simp [Network.toQuorums, Network.correct, solo]

theorem solo_quorum {P : Unit → Prop} (h : P ()) : solo.toQuorums.quorum P := by
  simp [Network.toQuorums, Network.quorum, Network.total, solo, mass, h]

/-- A decision for EVERY natural round and EVERY value is reachable. This
    proves the theorem is not merely a model that can never make a decision. -/
theorem arbitrary_round_decision {Value : Type} (r : Nat) (v : Value) :
    ∃ S : State Unit Value, Reachable solo.toQuorums S ∧ S.decision solo.toQuorums r v := by
  let S0 : State Unit Value := State.initial solo.toQuorums
  have h0 : Reachable solo.toQuorums S0 := Reachable.initial
  have ready : ∃ S : State Unit Value, Reachable solo.toQuorums S ∧
      S.round () = r ∧ S.locked () = none ∧
      (∀ n t u, ¬ S.pv n t u) ∧ (∀ n t u, ¬ S.pc n t u) := by
    cases r with
    | zero =>
      refine ⟨S0, h0, rfl, rfl, ?_, ?_⟩
      · intro n t u hp
        cases n
        exact hp solo_correct
      · intro n t u hp
        cases n
        exact hp solo_correct
    | succ k =>
      let S1 := S0.enter () (k + 1)
      have h1 : Reachable solo.toQuorums S1 :=
        Reachable.next h0 (Step.enter S0 () (k + 1) solo_correct (by simp [S0, State.initial]))
      refine ⟨S1, h1, ?_, rfl, ?_, ?_⟩
      · simp [S1, State.enter]
      · intro n t u hp
        cases n
        exact hp solo_correct
      · intro n t u hp
        cases n
        exact hp solo_correct
  obtain ⟨S, hs, round, unlocked, noPV, noPC⟩ := ready
  let P := S.addPV () (some v)
  have hP : Reachable solo.toQuorums P := Reachable.next hs
    (Step.pv S () (some v) solo_correct (noPV () (S.round ())) (Or.inr (Or.inl unlocked)))
  have pv : P.pv () r (some v) := Or.inr ⟨rfl, round.symm, rfl⟩
  have hp : P.polka solo.toQuorums r v := solo_quorum pv
  let C := P.addPC () (some v)
  have hC : Reachable solo.toQuorums C := Reachable.next hP
    (Step.pc P () (some v) solo_correct ⟨some v, round ▸ pv⟩
      (noPC () (S.round ())) (by intro x hx; cases hx; exact round ▸ hp))
  refine ⟨C, hC, solo_quorum ?_⟩
  exact Or.inr ⟨rfl, round.symm, rfl⟩

/-- The fault-bound weakening does NOT establish correct-quorum availability:
    equal weights, exactly one third faulty, strict quorums require all three. -/
def boundary : Network (Fin 3) where
  roster := [0, 1, 2]
  weight := fun _ => 1
  faulty := fun n => n = 2
  faultBound := by simp [mass]

theorem boundary_no_correct_quorum :
    ¬ boundary.quorum (fun n => ¬ boundary.faulty n) := by
  simp [Network.quorum, Network.total, boundary, mass]

/-- Four equal weights, one faulty signer: genuine older-polka unlocks are
    reachable even though decision certificates never conflict. -/
def uniform4 : Network (Fin 4) where
  roster := [0, 1, 2, 3]
  weight := fun _ => 1
  faulty := fun n => n = 3
  faultBound := by simp [mass]

private theorem uniform_correct (n : Fin 4) (h : n = 0 ∨ n = 1 ∨ n = 2) :
    uniform4.toQuorums.correct n := by
  rcases h with rfl | rfl | rfl <;>
    simp [Network.toQuorums, Network.correct, uniform4]

private theorem uniform_quorum01 {P : Fin 4 → Prop} (h0 : P 0) (h1 : P 1) (h3 : P 3) :
    uniform4.toQuorums.quorum P := by
  classical
  by_cases h2 : P 2 <;>
    simp [Network.toQuorums, Network.quorum, Network.total, uniform4, mass, h0, h1, h2, h3]

private theorem uniform_quorum12 {P : Fin 4 → Prop} (h1 : P 1) (h2 : P 2) (h3 : P 3) :
    uniform4.toQuorums.quorum P := by
  classical
  by_cases h0 : P 0 <;>
    simp [Network.toQuorums, Network.quorum, Network.total, uniform4, mass, h0, h1, h2, h3]

/-- Construct a real conflicting older-polka justification. Value v was locked
    at round 0 without a decision; two other correct nodes make u's polka at 1.
    Node 0 may use it at 2, but it is NOT an older justification at round 1. -/
theorem older_justification_reachable {Value : Type} (v u : Value) (hne : v ≠ u) :
    ∃ S T : State (Fin 4) Value,
      Reachable uniform4.toQuorums S ∧ Reachable uniform4.toQuorums T ∧
      S.round 0 = 2 ∧ S.locked 0 = some v ∧ S.polka uniform4.toQuorums 1 u ∧
      S.mayPV uniform4.toQuorums 0 (some u) ∧
      T.round 0 = 1 ∧ T.polka uniform4.toQuorums 1 u ∧
      ¬ T.mayPV uniform4.toQuorums 0 (some u) := by
  have c0 := uniform_correct 0 (Or.inl rfl)
  have c1 := uniform_correct 1 (Or.inr (Or.inl rfl))
  have c2 := uniform_correct 2 (Or.inr (Or.inr rfl))
  let A : State (Fin 4) Value := State.initial uniform4.toQuorums
  let B := A.addPV 0 (some v)
  let C := B.addPV 1 (some v)
  let D := C.addPC 0 (some v)
  let E := D.enter 1 1
  let F := E.enter 2 1
  let G := F.addPV 1 (some u)
  let H := G.addPV 2 (some u)
  let S := H.enter 0 2
  let T := H.enter 0 1
  have hA : Reachable uniform4.toQuorums A := Reachable.initial
  have hB : Reachable uniform4.toQuorums B := Reachable.next hA
    (Step.pv A 0 (some v) c0 (by intro x; exact fun h => h c0) (Or.inr (Or.inl rfl)))
  have hC : Reachable uniform4.toQuorums C := Reachable.next hB
    (Step.pv B 1 (some v) c1 (by intro x; simp [B, A, State.addPV, State.initial, c1])
      (Or.inr (Or.inl rfl)))
  have pC : C.polka uniform4.toQuorums 0 v := by
    apply uniform_quorum01 <;>
      simp [C, B, A, State.addPV, State.initial, Network.toQuorums, Network.correct, uniform4]
  have hD : Reachable uniform4.toQuorums D := Reachable.next hC
    (Step.pc C 0 (some v) c0
      (by exact ⟨some v, Or.inl (Or.inr ⟨rfl, rfl, rfl⟩)⟩)
      (by intro x; exact fun h => h c0)
      (by intro x hx; cases hx; exact pC))
  have hE : Reachable uniform4.toQuorums E := Reachable.next hD
    (Step.enter D 1 1 c1 (by simp [D, C, B, A, State.addPC, State.addPV, State.initial]))
  have hF : Reachable uniform4.toQuorums F := Reachable.next hE
    (Step.enter E 2 1 c2
      (by simp [E, D, C, B, A, State.enter, State.addPC, State.addPV, State.initial]))
  have hG : Reachable uniform4.toQuorums G := Reachable.next hF
    (Step.pv F 1 (some u) c1
      (by intro x; simp [F, E, D, C, B, A, State.enter, State.addPC, State.addPV, State.initial, c1])
      (Or.inr (Or.inl (by simp [F, E, D, C, B, A, State.enter, State.addPC, State.addPV, State.initial]))))
  have hH : Reachable uniform4.toQuorums H := Reachable.next hG
    (Step.pv G 2 (some u) c2
      (by intro x; simp [G, F, E, D, C, B, A, State.enter, State.addPC, State.addPV, State.initial, c2])
      (Or.inr (Or.inl (by simp [G, F, E, D, C, B, A, State.enter, State.addPC, State.addPV, State.initial]))))
  have hS : Reachable uniform4.toQuorums S := Reachable.next hH
    (Step.enter H 0 2 c0
      (by simp [H, G, F, E, D, C, B, A, State.enter, State.addPC, State.addPV, State.initial]))
  have hT : Reachable uniform4.toQuorums T := Reachable.next hH
    (Step.enter H 0 1 c0
      (by simp [H, G, F, E, D, C, B, A, State.enter, State.addPC, State.addPV, State.initial]))
  have pH : H.polka uniform4.toQuorums 1 u := by
    apply uniform_quorum12 <;>
      simp [H, G, F, E, D, C, B, A, State.enter, State.addPC, State.addPV, State.initial,
        Network.toQuorums, Network.correct, uniform4]
  have pT0 : T.polka uniform4.toQuorums 0 v := by
    apply uniform_quorum01 <;>
      simp [T, H, G, F, E, D, C, B, A, State.enter, State.addPC, State.addPV, State.initial,
        Network.toQuorums, Network.correct, uniform4]
  have lockS : S.locked 0 = some v := by
    simp [S, H, G, F, E, D, State.enter, State.addPC, State.addPV]
  have lockT : T.locked 0 = some v := lockS
  have roundS : S.round 0 = 2 := by simp [S, State.enter]
  have roundT : T.round 0 = 1 := by simp [T, State.enter]
  have allowed : S.mayPV uniform4.toQuorums 0 (some u) := by
    refine Or.inr (Or.inr (Or.inr ⟨u, 1, rfl, ?_, ?_, pH⟩))
    · simp [S, H, G, F, E, D, C, B, A, State.enter, State.addPC, State.addPV, State.initial]
    · omega
  have rejected : ¬ T.mayPV uniform4.toQuorums 0 (some u) := by
    intro h
    rcases h with hn | hl | hl | ⟨w, t, he, hlt, htr, hp⟩
    · cases hn
    · rw [lockT] at hl
      cases hl
    · have he := Option.some.inj (lockT.symm.trans hl)
      exact hne he
    · have hw : u = w := Option.some.inj he
      have ht : t = 0 := by omega
      subst w
      subst t
      exact hne (uniquePolka (reachable_local hT) pT0 hp)
  exact ⟨S, T, hS, hT, roundS, lockS, pH, allowed, roundT, pH, rejected⟩

/-- Integer rounding permits honest overlap beyond the one-third sufficient
    bound: W=5, F=2 and strict quorum weight at least 4. -/
def rounded : ThresholdNetwork (Fin 5) where
  roster := [0, 1, 2, 3, 4]
  weight := fun _ => 1
  faulty := fun n => n = 3 ∨ n = 4
  minimum := 4
  overlapBound := by simp [mass]

theorem rounded_beyond_third :
    mass rounded.roster rounded.weight (fun _ => True) <
      3 * mass rounded.roster rounded.weight rounded.faulty := by
  simp [rounded, mass]

theorem rounded_strict_quorum (P : Fin 5 → Prop) :
    rounded.quorum P ↔ 2 * 5 < 3 * mass rounded.roster rounded.weight P := by
  simpa [ThresholdNetwork.quorum, rounded] using
    (ThresholdNetwork.strict_iff_minimum 5 (mass rounded.roster rounded.weight P)).symm

theorem rounded_no_correct_quorum : ¬ rounded.quorum (fun n => ¬ rounded.faulty n) := by
  simp [ThresholdNetwork.quorum, rounded, mass]

#print axioms Tenderlink.Tests.arbitrary_round_decision
#print axioms Tenderlink.Tests.boundary_no_correct_quorum
#print axioms Tenderlink.Tests.older_justification_reachable
#print axioms Tenderlink.Tests.rounded_beyond_third
#print axioms Tenderlink.Tests.rounded_strict_quorum
#print axioms Tenderlink.Tests.rounded_no_correct_quorum

end
end Tenderlink.Tests
