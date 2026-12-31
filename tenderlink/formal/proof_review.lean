import unbounded_tests
import unbounded_refinement_tests
import composition_unbounded_tests
import unbounded_local_refinement_tests

/-!
Independent, reviewer-owned checks of the tenderlink abstract proof boundary.
These are mathematical fixtures, not implementation or network experiments.
-/
namespace Tenderlink.ProofReview
noncomputable section
universe u v
variable {Node : Type u} {Value : Type v}

/-- Signed history, not the bounded retained row, is append-only. -/
structure HistoryGrows (S T : State Node Value) : Prop where
  pv : ∀ n r a, S.pv n r a → T.pv n r a
  pc : ∀ n r a, S.pc n r a → T.pc n r a

theorem step_history_grows {Q : Quorums Node} {S T : State Node Value}
    (h : Step Q S T) : HistoryGrows S T := by
  cases h <;> constructor <;> intro n r a hv <;>
    first | exact hv | exact Or.inl hv

/-- A finite continuation in one execution; not two independent executions. -/
inductive Extends (Q : Quorums Node) (S : State Node Value) : State Node Value → Prop
  | refl : Extends Q S S
  | next {T U} : Extends Q S T → Step Q T U → Extends Q S U

theorem extends_history_grows {Q : Quorums Node} {S T : State Node Value}
    (h : Extends Q S T) : HistoryGrows S T := by
  induction h with
  | refl => exact ⟨fun _ _ _ hv => hv, fun _ _ _ hv => hv⟩
  | next _ step ih =>
    have hg := step_history_grows step
    exact ⟨fun n r a hv => hg.pv n r a (ih.pv n r a hv),
      fun n r a hv => hg.pc n r a (ih.pc n r a hv)⟩

theorem extends_reachable {Q : Quorums Node} {S T : State Node Value}
    (hs : Reachable Q S) (h : Extends Q S T) : Reachable Q T := by
  induction h with
  | refl => exact hs
  | next _ step ih => exact Reachable.next ih step

/-- Agreement at distinct times is derived using actual history growth. -/
theorem different_time_agreement {Q : Quorums Node} {S T : State Node Value}
    (hs : Reachable Q S) (h : Extends Q S T) {r s : Nat} {a b : Value}
    (ha : S.decision Q r a) (hb : T.decision Q s b) : a = b := by
  have growth := extends_history_grows h
  have later : T.decision Q r a := Q.mono (fun n hn => growth.pc n r (some a) hn) ha
  exact agreement (extends_reachable hs h) later hb

/-- Reachability of two unrelated executions is NOT a shared-history premise.
    This guards against applying the theorem separately to each receiver and
    then incorrectly concluding agreement without a global history mapping. -/
theorem independent_executions_can_choose_different_values :
    ∃ S T : State Unit Bool,
      Reachable Tests.solo.toQuorums S ∧ Reachable Tests.solo.toQuorums T ∧
      S.decision Tests.solo.toQuorums 0 false ∧
      T.decision Tests.solo.toQuorums 0 true := by
  obtain ⟨S, hs, hd⟩ := Tests.arbitrary_round_decision 0 false
  obtain ⟨T, ht, he⟩ := Tests.arbitrary_round_decision 0 true
  exact ⟨S, T, hs, ht, hd, he⟩

/-- A pre-sign lock image has not yet produced the corresponding signature.
    This is a mathematical cut, not a claimed reachable Rust experiment. -/
def preSignCut : State Unit Bool :=
  { (State.initial Tests.solo.toQuorums).addPV () (some false) with
    locked := fun _ => some false }

/-- Therefore mapping concrete locks literally at every internal persistence cut
    requires more than the current atomic-PC transition relation. -/
theorem pre_sign_cut_not_literal_reachable :
    ¬ Reachable Tests.solo.toQuorums preSignCut := by
  intro h
  have origin := (reachable_local h).lock_origin () Tests.solo_correct false rfl
  exact origin Tests.solo_correct

/-- The actual atomic abstract PC transition cannot erase a nil-preserved lock. -/
theorem nil_pc_preserves_lock (S : State Node Value) (n m : Node) :
    (S.addPC n none).locked m = S.locked m ∧
    (S.addPC n none).lockRound m = S.lockRound m := by
  classical
  simp [State.addPC]

/-- Unequal positive weights and one Byzantine identity; total 5, fault weight 1. -/
def mixed : Network (Fin 4) where
  roster := [0, 1, 2, 3]
  weight := fun n => if n = 0 then 2 else 1
  faulty := fun n => n = 3
  faultBound := by simp [mass]

private theorem mixed_correct (n : Fin 4) (h : n = 0 ∨ n = 1) :
    mixed.toQuorums.correct n := by
  rcases h with rfl | rfl <;>
    simp [Network.toQuorums, Network.correct, mixed]

private theorem mixed_quorum {P : Fin 4 → Prop}
    (h0 : P 0) (h1 : P 1) (h3 : P 3) : mixed.toQuorums.quorum P := by
  classical
  by_cases h2 : P 2 <;>
    simp [Network.toQuorums, Network.quorum, Network.total, mixed, mass, h0, h1, h2, h3]

/-- This witness needs the Byzantine signature: the signing correct cohort has
    weight 3, below the strict >10/3 threshold, and fault 3 contributes weight 1.
    The other correct participant remains silent. Either value can be chosen. -/
theorem weighted_byzantine_decision {Value : Type} (v : Value) :
    ∃ S : State (Fin 4) Value, Reachable mixed.toQuorums S ∧
      S.decision mixed.toQuorums 0 v ∧
      (∀ u, ¬ S.pc 2 0 u) ∧ (∀ r u, S.pc 3 r u) := by
  have c0 := mixed_correct 0 (Or.inl rfl)
  have c1 := mixed_correct 1 (Or.inr rfl)
  let A : State (Fin 4) Value := State.initial mixed.toQuorums
  let B := A.addPV 0 (some v)
  let C := B.addPV 1 (some v)
  let D := C.addPC 0 (some v)
  let E := D.addPC 1 (some v)
  have hA : Reachable mixed.toQuorums A := Reachable.initial
  have hB : Reachable mixed.toQuorums B := Reachable.next hA
    (Step.pv A 0 (some v) c0 (by intro u hu; exact hu c0) (Or.inr (Or.inl rfl)))
  have hC : Reachable mixed.toQuorums C := Reachable.next hB
    (Step.pv B 1 (some v) c1
      (by intro u; simp [B, A, State.addPV, State.initial, c1]) (Or.inr (Or.inl rfl)))
  have pC : C.polka mixed.toQuorums 0 v := by
    apply mixed_quorum <;>
      simp [C, B, A, State.addPV, State.initial, Network.toQuorums, Network.correct, mixed]
  have hD : Reachable mixed.toQuorums D := Reachable.next hC
    (Step.pc C 0 (some v) c0
      ⟨some v, Or.inl (Or.inr ⟨rfl, rfl, rfl⟩)⟩
      (by intro u hu; exact hu c0) (by intro u hu; cases hu; exact pC))
  have hE : Reachable mixed.toQuorums E := Reachable.next hD
    (Step.pc D 1 (some v) c1
      ⟨some v, Or.inr ⟨rfl, rfl, rfl⟩⟩
      (by intro u; simp [D, C, B, A, State.addPC, State.addPV, State.initial, c1])
      (by intro u hu; cases hu; exact pC))
  refine ⟨E, hE, ?_, ?_, ?_⟩
  · apply mixed_quorum <;>
      simp [E, D, C, B, A, State.addPC, State.addPV, State.initial,
        Network.toQuorums, Network.correct, mixed]
  · intro u
    simp [E, D, C, B, A, State.addPC, State.addPV, State.initial,
      Network.toQuorums, Network.correct, mixed]
  · intro r u
    simp [E, D, C, B, A, State.addPC, State.addPV, State.initial,
      Network.toQuorums, Network.correct, mixed]

/-- The chain interface can count ACTUAL signatures rather than pre-sign
    authorizations. Reachability of every common machine remains an assumption. -/
def signedSystem {Context : Type} {Value : Type} {Node : Type}
    (initial : Context) (successor : Nat → Context → Value → Context)
    (network : Nat → Context → Network Node)
    (machine : Nat → Context → Authorization.Machine Node Value) :
    Composition.System Context Value where
  initial := initial
  successor := successor
  certificate := fun h c v => ∃ r,
    (network h c).quorum (fun n => (machine h c).signedPC n r (some v))

/-- This discharges the generic chain's local agreement premise with the
    authorization wrapper's actual-signature theorem, not an agreement axiom. -/
theorem signed_composition_agreement {Context : Type} {Value : Type} {Node : Type}
    (initial : Context) (successor : Nat → Context → Value → Context)
    (network : Nat → Context → Network Node)
    (machine : Nat → Context → Authorization.Machine Node Value)
    (reachable : ∀ h c, (signedSystem initial successor network machine).Authorized h c →
      Authorization.Machine.Reachable (network h c).toQuorums (machine h c))
    {h : Nat} {c d : Context} {v w : Value}
    (hv : (signedSystem initial successor network machine).Accepted h c v)
    (hw : (signedSystem initial successor network machine).Accepted h d w) : v = w := by
  apply Composition.System.agreement _ ?_ hv hw
  intro h c hc v w hv hw
  obtain ⟨r, hr⟩ := hv
  obtain ⟨s, hs⟩ := hw
  exact Authorization.Machine.signed_agreement (reachable h c hc) hr hs

/-- The same actual-signature chain claim for the node-local batched adapter.
    The required same-owner Path at each barrier is still an external contract. -/
theorem local_signed_composition_agreement {Context : Type} {Value : Type} {Node : Type}
    (initial : Context) (successor : Nat → Context → Value → Context)
    (network : Nat → Context → Network Node)
    (machine : Nat → Context → Authorization.Local.Machine Node Value)
    (reachable : ∀ h c,
      (signedSystem initial successor network (fun h c => (machine h c).view)).Authorized h c →
      Authorization.Local.Reachable (network h c).toQuorums (machine h c))
    {h : Nat} {c d : Context} {v w : Value}
    (hv : (signedSystem initial successor network (fun h c => (machine h c).view)).Accepted h c v)
    (hw : (signedSystem initial successor network (fun h c => (machine h c).view)).Accepted h d w) :
    v = w := by
  apply Composition.System.agreement _ ?_ hv hw
  intro h c hc v w hv hw
  obtain ⟨r, hr⟩ := hv
  obtain ⟨s, hs⟩ := hw
  have I := Authorization.Local.invariant (reachable h c hc)
  exact Tenderlink.agreement I.projected
    ((network h c).quorum_mono (fun n hn => I.signed_pc n r (some v) hn) hr)
    ((network h c).quorum_mono (fun n hn => I.signed_pc n s (some w) hn) hs)

#print axioms Tenderlink.ProofReview.local_signed_composition_agreement
#print Tenderlink.Authorization.Local.Transition
#print Tenderlink.Authorization.Local.Path
#print axioms Tenderlink.ProofReview.signed_composition_agreement
#print axioms Tenderlink.ProofReview.weighted_byzantine_decision
#print Tenderlink.Network
#print Tenderlink.Quorums
#print Tenderlink.Step
#print Tenderlink.Reachable
#print Tenderlink.weighted_agreement
#print Tenderlink.Authorization.Machine.Transition
#print Tenderlink.Authorization.Machine.Invariant
#print Tenderlink.Composition.System.Authorized
#print Tenderlink.Composition.weighted_behavior_agreement
#print axioms Tenderlink.ProofReview.different_time_agreement
#print axioms Tenderlink.ProofReview.independent_executions_can_choose_different_values
#print axioms Tenderlink.ProofReview.pre_sign_cut_not_literal_reachable
#print axioms Tenderlink.ProofReview.nil_pc_preserves_lock

end
end Tenderlink.ProofReview
