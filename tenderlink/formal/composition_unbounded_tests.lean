import composition_unbounded

/-! Nonvacuity: an actually reachable weighted decision at every Nat height,
    with pairwise disjoint physical rosters and explicitly bound parents. -/
namespace Tenderlink.Composition.Tests
noncomputable section

/-- The physical signer at height h is h itself: no adjacent overlap. -/
def network (h : Nat) : Network Nat where
  roster := [h]
  weight := fun _ => 1
  faulty := fun _ => False
  faultBound := by simp [mass]

theorem correct (h : Nat) : (network h).toQuorums.correct h := by
  simp [Network.toQuorums, Network.correct, network]

theorem quorum (h : Nat) {P : Nat → Prop} (hp : P h) :
    (network h).toQuorums.quorum P := by
  simp [Network.toQuorums, Network.quorum, Network.total, network, mass, hp]

/-- Two real abstract protocol actions: nonnil PV, then polka-backed PC.
    Ghost evidence is produced by the correct signer, not supplied as an axiom. -/
def history (h : Nat) : State Nat Nat :=
  ((State.initial (network h).toQuorums).addPV h (some h)).addPC h (some h)

theorem history_reachable (h : Nat) : Reachable (network h).toQuorums (history h) := by
  let A : State Nat Nat := State.initial (network h).toQuorums
  let B := A.addPV h (some h)
  have ha : Reachable (network h).toQuorums A := Reachable.initial
  have hb : Reachable (network h).toQuorums B := Reachable.next ha
    (Step.pv A h (some h) (correct h)
      (by intro u hp; exact hp (correct h)) (Or.inr (Or.inl rfl)))
  have polka : B.polka (network h).toQuorums 0 h := by
    apply quorum h
    exact Or.inr ⟨rfl, rfl, rfl⟩
  exact Reachable.next hb (Step.pc B h (some h) (correct h)
    ⟨some h, Or.inr ⟨rfl, rfl, rfl⟩⟩
    (by intro u hp; exact hp (correct h))
    (by intro v hv; cases hv; exact polka))

theorem history_decision (h : Nat) : (history h).decision (network h).toQuorums 0 h := by
  apply quorum h
  exact Or.inr ⟨rfl, rfl, rfl⟩

/-- The entire previously certified value sequence is the abstract parent state;
    extending it deterministically binds both old state and exact new value. -/
def model : System (List Nat) Nat :=
  weightedSystem [] (fun _ c v => v :: c) (fun h _ => network h) (fun h _ => history h)

def chainPrefix : Nat → List Nat
  | 0 => []
  | h + 1 => h :: chainPrefix h

def parent : List Nat → Option (List Nat × Nat)
  | [] => none
  | v :: c => some (c, v)

theorem successor_bound (h : Nat) (c : List Nat) (v : Nat) :
    parent (model.successor h c v) = some (c, v) := rfl

theorem certificate (h : Nat) (c : List Nat) : model.certificate h c h :=
  ⟨0, history_decision h⟩

/-- A whole infinite family of finite authenticated prefixes: all Nat heights
    have accepted certificates in one common abstract model. Not a liveness claim. -/
theorem all_heights_authorized (h : Nat) : model.Authorized h (chainPrefix h) := by
  induction h with
  | zero => exact System.Authorized.initial
  | succ h ih => exact System.Authorized.successor ih (certificate h (chainPrefix h))

theorem all_heights_accepted (h : Nat) : model.Accepted h (chainPrefix h) h :=
  ⟨all_heights_authorized h, certificate h (chainPrefix h)⟩

theorem disjoint_rosters {h k : Nat} (hne : h ≠ k) :
    ∀ n, n ∈ (network h).roster → n ∉ (network k).roster := by
  intro n hn hk
  have hh : n = h := by simpa [network] using hn
  have hk' : n = k := by simpa [network] using hk
  exact hne (hh.symm.trans hk')

/-- The linked weighted theorem applies to this reachable multi-height model. -/
theorem model_agreement {h : Nat} {c d : List Nat} {v u : Nat}
    (hv : model.Accepted h c v) (hu : model.Accepted h d u) : v = u := by
  exact weighted_agreement [] (fun _ c v => v :: c)
    (fun h _ => network h) (fun h _ => history h)
    (fun h _ _ => history_reachable h) hv hu

/-- A concrete three-height instance additionally exercises parent binding. -/
theorem three_heights :
    model.Accepted 0 [] 0 ∧ model.Accepted 1 [0] 1 ∧ model.Accepted 2 [1, 0] 2 ∧
    parent [1, 0] = some ([0], 1) :=
  ⟨all_heights_accepted 0, all_heights_accepted 1, all_heights_accepted 2, rfl⟩

#print axioms Tenderlink.Composition.Tests.history_reachable
#print axioms Tenderlink.Composition.Tests.history_decision
#print axioms Tenderlink.Composition.Tests.all_heights_accepted
#print axioms Tenderlink.Composition.Tests.disjoint_rosters
#print axioms Tenderlink.Composition.Tests.model_agreement
#print axioms Tenderlink.Composition.Tests.three_heights
end
end Tenderlink.Composition.Tests
