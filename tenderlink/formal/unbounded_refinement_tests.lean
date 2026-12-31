import unbounded_refinement
import unbounded_tests

/-! Concrete crash-cut witnesses for the authorization wrapper. -/
namespace Tenderlink.Authorization.Tests
noncomputable section
open Machine

/-- An arbitrary speculative lock/PC workspace may be abandoned by a crash.
    It never enters durable authorization history and cannot license signing. -/
theorem speculative_crash_rolls_back {Value : Type} (v : Value) :
    ∃ before after : Machine Unit Value,
      Machine.Reachable Tenderlink.Tests.solo.toQuorums before ∧
      Machine.Transition Tenderlink.Tests.solo.toQuorums before after ∧
      before.staged ≠ none ∧
      after.staged = none ∧ after.durable.locked () = none ∧
      ¬ after.durable.pc () 0 (some v) ∧ ¬ after.signedPC () 0 (some v) := by
  let A : Machine Unit Value := Machine.initial Tenderlink.Tests.solo.toQuorums
  let candidate := A.durable.addPC () (some v)
  let B : Machine Unit Value := { A with staged := some candidate }
  let C : Machine Unit Value := { B with staged := none }
  have hA : Machine.Reachable Tenderlink.Tests.solo.toQuorums A := Machine.Reachable.initial
  have hB : Machine.Reachable Tenderlink.Tests.solo.toQuorums B :=
    Machine.Reachable.next hA (Transition.stage A candidate)
  refine ⟨B, C, hB, Transition.crash B, ?_, rfl, rfl, ?_, ?_⟩
  · simp [B]
  · intro hp
    exact hp Tenderlink.Tests.solo_correct
  · exact fun hp => hp

/-- A reachable durable lock plus PC authorization exists BEFORE PC signature
    bytes. A crash preserves that authority; later materialization and publish
    can produce an actual decision. This is exactly the cut at which mapping
    lock_origin to literal produced-PC history would be false. -/
theorem committed_lock_before_signature {Value : Type} (v : Value) :
    ∃ before crashed after : Machine Unit Value,
      Machine.Reachable Tenderlink.Tests.solo.toQuorums before ∧
      Machine.Transition Tenderlink.Tests.solo.toQuorums before crashed ∧
      Machine.Reachable Tenderlink.Tests.solo.toQuorums after ∧
      before.durable.locked () = some v ∧ before.durable.pc () 0 (some v) ∧
      ¬ before.signedPC () 0 (some v) ∧ crashed.durable.locked () = some v ∧
      ¬ crashed.signedPC () 0 (some v) ∧
      Tenderlink.Tests.solo.toQuorums.quorum (fun n => after.publishedPC n 0 (some v)) := by
  let Q := Tenderlink.Tests.solo.toQuorums
  have hc : Q.correct () := Tenderlink.Tests.solo_correct
  let A : Machine Unit Value := Machine.initial Q
  let P := A.durable.addPV () (some v)
  let B : Machine Unit Value := { A with staged := some P }
  let C : Machine Unit Value := { B with durable := P, staged := none }
  let D : Machine Unit Value := { C with signedPV := add C.signedPV () 0 (some v) }
  let E : Machine Unit Value := { D with publishedPV := add D.publishedPV () 0 (some v) }
  let PC := E.durable.addPC () (some v)
  let F : Machine Unit Value := { E with staged := some PC }
  let G : Machine Unit Value := { F with durable := PC, staged := none }
  let H : Machine Unit Value := { G with staged := none }
  let I : Machine Unit Value := { H with signedPC := add H.signedPC () 0 (some v) }
  let J : Machine Unit Value := { I with publishedPC := add I.publishedPC () 0 (some v) }
  have hA : Machine.Reachable Q A := Machine.Reachable.initial
  have hB : Machine.Reachable Q B := Machine.Reachable.next hA (Transition.stage A P)
  have pvStep : Step Q A.durable P :=
    Step.pv A.durable () (some v) hc (fun _ h => h hc) (Or.inr (Or.inl rfl))
  have hC : Machine.Reachable Q C := Machine.Reachable.next hB (Transition.commit B P rfl pvStep)
  have authPV : C.durable.pv () 0 (some v) := Or.inr ⟨rfl, rfl, rfl⟩
  have hD : Machine.Reachable Q D := Machine.Reachable.next hC
    (Transition.materializePV C () 0 (some v) authPV)
  have signedPV : D.signedPV () 0 (some v) := Or.inr ⟨rfl, rfl, rfl⟩
  have hE : Machine.Reachable Q E := Machine.Reachable.next hD
    (Transition.publishPV D () 0 (some v) signedPV)
  have actualPolka : Q.quorum (fun n => E.publishedPV n 0 (some v)) :=
    Tenderlink.Tests.solo_quorum (Or.inr ⟨rfl, rfl, rfl⟩)
  have authorizedPolka : E.durable.polka Q 0 v := published_polka_authorized hE actualPolka
  have pcStep : Step Q E.durable PC :=
    Step.pc E.durable () (some v) hc ⟨some v, authPV⟩ (fun _ h => h hc)
      (by intro x hx; cases hx; exact authorizedPolka)
  have hF : Machine.Reachable Q F := Machine.Reachable.next hE (Transition.stage E PC)
  have hG : Machine.Reachable Q G := Machine.Reachable.next hF (Transition.commit F PC rfl pcStep)
  have crashEdge : Transition Q G H := Transition.crash G
  have hH : Machine.Reachable Q H := Machine.Reachable.next hG crashEdge
  have authPC : H.durable.pc () 0 (some v) := Or.inr ⟨rfl, rfl, rfl⟩
  have hI : Machine.Reachable Q I := Machine.Reachable.next hH
    (Transition.materializePC H () 0 (some v) authPC)
  have signedPC : I.signedPC () 0 (some v) := Or.inr ⟨rfl, rfl, rfl⟩
  have hJ : Machine.Reachable Q J := Machine.Reachable.next hI
    (Transition.publishPC I () 0 (some v) signedPC)
  have locked : G.durable.locked () = some v := by
    simp [G, PC, State.addPC]
  exact ⟨G, H, J, hG, crashEdge, hJ, locked, authPC, (fun h => h), locked,
    (fun h => h), Tenderlink.Tests.solo_quorum (Or.inr ⟨rfl, rfl, rfl⟩)⟩

#print axioms Tenderlink.Authorization.Tests.speculative_crash_rolls_back
#print axioms Tenderlink.Authorization.Tests.committed_lock_before_signature

end
end Tenderlink.Authorization.Tests
