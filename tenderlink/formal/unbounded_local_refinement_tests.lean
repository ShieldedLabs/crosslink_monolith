import unbounded_local_refinement
import unbounded_tests

/-! Nonvacuity for the node-local, finite-continuation wrapper. -/
namespace Tenderlink.Authorization.Local.Tests
noncomputable section

private theorem replace_unit {Value : Type} (base image : State Unit Value) :
    replace base image () = image := by
  cases image
  simp [replace]

private theorem owned_unit {Value : Type} {Q : Quorums Unit} {S T : State Unit Value}
    (h : Step Q S T) : OwnedStep Q () S T := by
  cases h with
  | pv n v hc fresh allowed => cases n; exact OwnedStep.pv S v hc fresh allowed
  | pc n v hc phase fresh backed => cases n; exact OwnedStep.pc S v hc phase fresh backed
  | enter n r hc increase => cases n; exact OwnedStep.enter S r hc increase
  | stutter => exact OwnedStep.stutter S

private theorem local_path_of_solo {Value : Type} {Q : Quorums Unit} {S : State Unit Value}
    (h : Tenderlink.Reachable Q S) : Path Q () (State.initial Q) S := by
  induction h with
  | initial => exact Path.refl _
  | next h step ih => exact Path.next ih (owned_unit step)

/-- This wrapper is a permissive refinement target, not a stalled machine:
    every value/round can obtain a published certificate after a successful
    node-local barrier and materialization. The barrier's ghost continuation
    can include more than one local kernel event. -/
theorem arbitrary_round_published {Value : Type} (r : Nat) (v : Value) :
    ∃ M : Machine Unit Value, Local.Reachable Tenderlink.Tests.solo.toQuorums M ∧
      Tenderlink.Tests.solo.toQuorums.quorum (fun n => M.view.publishedPC n r (some v)) := by
  let Q := Tenderlink.Tests.solo.toQuorums
  obtain ⟨S, hs, hd⟩ := Tenderlink.Tests.arbitrary_round_decision r v
  have path : Path Q () (State.initial Q) S := local_path_of_solo hs
  have auth : S.pc () r (some v) := by
    by_cases ha : S.pc () r (some v)
    · exact ha
    · simp [State.decision, Network.toQuorums, Network.quorum, Network.total,
        Tenderlink.Tests.solo, mass, ha] at hd
  let A : Machine Unit Value := Local.initial Q
  let B := stagedAt A () (some S)
  let C := committed B () S
  let D : Machine Unit Value :=
    { C with view := { C.view with signedPC := add C.view.signedPC () r (some v) } }
  let E : Machine Unit Value :=
    { D with view := { D.view with publishedPC := add D.view.publishedPC () r (some v) } }
  have hA : Local.Reachable Q A := Local.Reachable.initial
  have hB : Local.Reachable Q B := Local.Reachable.next hA (Transition.stage A () S)
  have path' : Path Q () B.view.durable (replace B.view.durable S ()) := by
    rw [replace_unit]
    exact path
  have ready : B.staged () = some S := by simp [B, stagedAt]
  have hC : Local.Reachable Q C := Local.Reachable.next hB (Transition.barrier B () S ready path')
  have authC : C.view.durable.pc () r (some v) := by
    simpa [C, committed, replace_unit] using auth
  have hD : Local.Reachable Q D := Local.Reachable.next hC
    (Transition.materializePC C () r (some v) authC)
  have signed : D.view.signedPC () r (some v) := Or.inr ⟨rfl, rfl, rfl⟩
  have hE : Local.Reachable Q E := Local.Reachable.next hD (Transition.publishPC D () r (some v) signed)
  exact ⟨E, hE, Tenderlink.Tests.solo_quorum (Or.inr ⟨rfl, rfl, rfl⟩)⟩

#print axioms Tenderlink.Authorization.Local.Tests.arbitrary_round_published

end
end Tenderlink.Authorization.Local.Tests
