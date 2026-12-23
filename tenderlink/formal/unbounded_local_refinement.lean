import unbounded_refinement

/-!
Node-local checkpoint refinement of the durable-authorization abstraction.
There is no global physical checkpoint. The global kernel State is a ghost
assembly of each key's irrevocable semantic authority. Workspaces are per-key;
a successful node-local barrier replaces only that key's ghost component.
A barrier may linearize a finite same-key kernel continuation. An implementation
must establish that continuation from its successful flush/checkpoint and local
control flow; a mere buffered commit(d) does NOT satisfy this interface.
-/
namespace Tenderlink.Authorization.Local
noncomputable section
universe u v
variable {Node : Type u} {Value : Type v}

/-- Replace just one key's authority, retaining every other key's ghost history.
    Only the selected key's fields of `image` matter. -/
def replace (base image : State Node Value) (owner : Node) : State Node Value := by
  classical
  exact {
    pv := fun n => if n = owner then image.pv n else base.pv n
    pc := fun n => if n = owner then image.pc n else base.pc n
    round := fun n => if n = owner then image.round n else base.round n
    locked := fun n => if n = owner then image.locked n else base.locked n
    lockRound := fun n => if n = owner then image.lockRound n else base.lockRound n }

/-- The same kernel rules, with the actor fixed to the node whose barrier fires. -/
inductive OwnedStep (Q : Quorums Node) (owner : Node) : State Node Value → State Node Value → Prop
  | pv (S : State Node Value) (v : Option Value)
      (honest : Q.correct owner) (fresh : ∀ u, ¬ S.pv owner (S.round owner) u)
      (allowed : S.mayPV Q owner v) : OwnedStep Q owner S (S.addPV owner v)
  | pc (S : State Node Value) (v : Option Value)
      (honest : Q.correct owner) (phase : ∃ u, S.pv owner (S.round owner) u)
      (fresh : ∀ u, ¬ S.pc owner (S.round owner) u)
      (backed : ∀ x, v = some x → S.polka Q (S.round owner) x) :
      OwnedStep Q owner S (S.addPC owner v)
  | enter (S : State Node Value) (r : Nat)
      (honest : Q.correct owner) (increase : S.round owner < r) :
      OwnedStep Q owner S (S.enter owner r)
  | stutter (S : State Node Value) : OwnedStep Q owner S S

theorem OwnedStep.kernel {Q : Quorums Node} {owner : Node} {S T : State Node Value}
    (h : OwnedStep Q owner S T) : Step Q S T := by
  cases h with
  | pv v hc fresh allowed => exact Step.pv S owner v hc fresh allowed
  | pc v hc phase fresh backed => exact Step.pc S owner v hc phase fresh backed
  | enter r hc increase => exact Step.enter S owner r hc increase
  | stutter => exact Step.stutter S

/-- A checkpoint may include several local events. This is not an arbitrary
    replacement of signing history or a current-intent-only reconstruction. -/
inductive Path (Q : Quorums Node) (owner : Node) : State Node Value → State Node Value → Prop
  | refl (S : State Node Value) : Path Q owner S S
  | next {S T U} : Path Q owner S T → OwnedStep Q owner T U → Path Q owner S U

private theorem step_pv_mono {Q : Quorums Node} {S T : State Node Value}
    (hs : Step Q S T) {n : Node} {r : Nat} {v : Option Value}
    (hp : S.pv n r v) : T.pv n r v := by
  cases hs with
  | pv => exact Or.inl hp
  | pc => exact hp
  | enter => exact hp
  | stutter => exact hp

theorem Path.reachable {Q : Quorums Node} {owner : Node} {S T : State Node Value}
    (path : Path Q owner S T) (h : Tenderlink.Reachable Q S) : Tenderlink.Reachable Q T := by
  induction path with
  | refl => exact h
  | next path step ih => exact Tenderlink.Reachable.next ih step.kernel

theorem Path.pv_mono {Q : Quorums Node} {owner : Node} {S T : State Node Value}
    (path : Path Q owner S T) {n : Node} {r : Nat} {v : Option Value}
    (hp : S.pv n r v) : T.pv n r v := by
  induction path with
  | refl => exact hp
  | next path step ih => exact step_pv_mono step.kernel ih

theorem Path.pc_mono {Q : Quorums Node} {owner : Node} {S T : State Node Value}
    (path : Path Q owner S T) {n : Node} {r : Nat} {v : Option Value}
    (hp : S.pc n r v) : T.pc n r v := by
  induction path with
  | refl => exact hp
  | next path step ih => exact step.kernel.pc_mono ih

structure Machine (Node : Type u) (Value : Type v) where
  view : Authorization.Machine Node Value
  staged : Node → Option (State Node Value)

def initial (Q : Quorums Node) : Machine Node Value where
  view := Authorization.Machine.initial Q
  staged := fun _ => none

def stagedAt (M : Machine Node Value) (owner : Node) (candidate : Option (State Node Value)) :
    Machine Node Value := by
  classical
  exact { M with staged := fun n => if n = owner then candidate else M.staged n }

def committed (M : Machine Node Value) (owner : Node) (candidate : State Node Value) :
    Machine Node Value :=
  { stagedAt M owner none with
    view := { M.view with durable := replace M.view.durable candidate owner, staged := none } }

inductive Transition (Q : Quorums Node) : Machine Node Value → Machine Node Value → Prop
  | stage (M : Machine Node Value) (owner : Node) (candidate : State Node Value) :
      Transition Q M (stagedAt M owner (some candidate))
  | barrier (M : Machine Node Value) (owner : Node) (candidate : State Node Value)
      (ready : M.staged owner = some candidate)
      (continuation : Path Q owner M.view.durable (replace M.view.durable candidate owner)) :
      Transition Q M (committed M owner candidate)
  | materializePV (M : Machine Node Value) (n : Node) (r : Nat) (v : Option Value)
      (authorized : M.view.durable.pv n r v) :
      Transition Q M { M with view := { M.view with signedPV := add M.view.signedPV n r v } }
  | materializePC (M : Machine Node Value) (n : Node) (r : Nat) (v : Option Value)
      (authorized : M.view.durable.pc n r v) :
      Transition Q M { M with view := { M.view with signedPC := add M.view.signedPC n r v } }
  | publishPV (M : Machine Node Value) (n : Node) (r : Nat) (v : Option Value)
      (signed : M.view.signedPV n r v) :
      Transition Q M { M with view := { M.view with publishedPV := add M.view.publishedPV n r v } }
  | publishPC (M : Machine Node Value) (n : Node) (r : Nat) (v : Option Value)
      (signed : M.view.signedPC n r v) :
      Transition Q M { M with view := { M.view with publishedPC := add M.view.publishedPC n r v } }
  | crash (M : Machine Node Value) (owner : Node) : Transition Q M (stagedAt M owner none)
  | stutter (M : Machine Node Value) : Transition Q M M

inductive Reachable (Q : Quorums Node) : Machine Node Value → Prop
  | initial : Reachable Q (Local.initial Q)
  | next {M N} : Reachable Q M → Transition Q M N → Reachable Q N

/-- Distinct keys' durable authority and staged workspaces are frame-preserved
    by a node-local successful barrier. No global atomic storage is assumed. -/
theorem barrier_frame (M : Machine Node Value) (owner n : Node) (image : State Node Value)
    (different : n ≠ owner) :
    (committed M owner image).view.durable.pv n = M.view.durable.pv n ∧
    (committed M owner image).view.durable.pc n = M.view.durable.pc n ∧
    (committed M owner image).view.durable.round n = M.view.durable.round n ∧
    (committed M owner image).view.durable.locked n = M.view.durable.locked n ∧
    (committed M owner image).view.durable.lockRound n = M.view.durable.lockRound n ∧
    (committed M owner image).staged n = M.staged n := by
  simp [committed, replace, stagedAt, different]

theorem invariant_step {Q : Quorums Node} {M N : Machine Node Value}
    (I : Authorization.Machine.Invariant Q M.view) (step : Transition Q M N) :
    Authorization.Machine.Invariant Q N.view := by
  cases step with
  | stage owner candidate => exact I
  | barrier owner candidate ready path =>
    exact ⟨path.reachable I.projected,
      fun n r v hp => path.pv_mono (I.signed_pv n r v hp),
      fun n r v hp => path.pc_mono (I.signed_pc n r v hp), I.published_pv, I.published_pc⟩
  | materializePV n r v auth =>
    exact Authorization.Machine.invariant_step I
      (Authorization.Machine.Transition.materializePV M.view n r v auth)
  | materializePC n r v auth =>
    exact Authorization.Machine.invariant_step I
      (Authorization.Machine.Transition.materializePC M.view n r v auth)
  | publishPV n r v signed =>
    exact Authorization.Machine.invariant_step I
      (Authorization.Machine.Transition.publishPV M.view n r v signed)
  | publishPC n r v signed =>
    exact Authorization.Machine.invariant_step I
      (Authorization.Machine.Transition.publishPC M.view n r v signed)
  | crash owner => exact I
  | stutter => exact I

theorem invariant {Q : Quorums Node} {M : Machine Node Value}
    (h : Reachable Q M) : Authorization.Machine.Invariant Q M.view := by
  induction h with
  | initial => exact Authorization.Machine.invariant_initial Q
  | next h step ih => exact invariant_step ih step

/-- Node-local, batched checkpoint version of actual published-certificate
    agreement. Instantiating Q with Network.toQuorums discharges intersection. -/
theorem published_agreement {Q : Quorums Node} {M : Machine Node Value}
    (h : Reachable Q M) {r s : Nat} {v u : Value}
    (hv : Q.quorum (fun n => M.view.publishedPC n r (some v)))
    (hu : Q.quorum (fun n => M.view.publishedPC n s (some u))) : v = u := by
  have I := invariant h
  exact Tenderlink.agreement I.projected
    (Q.mono (fun n hp => I.signed_pc n r (some v) (I.published_pc n r (some v) hp)) hv)
    (Q.mono (fun n hp => I.signed_pc n s (some u) (I.published_pc n s (some u) hp)) hu)

#print axioms Tenderlink.Authorization.Local.OwnedStep.kernel
#print axioms Tenderlink.Authorization.Local.Path.reachable
#print axioms Tenderlink.Authorization.Local.barrier_frame
#print axioms Tenderlink.Authorization.Local.invariant_step
#print axioms Tenderlink.Authorization.Local.invariant
#print axioms Tenderlink.Authorization.Local.published_agreement

end
end Tenderlink.Authorization.Local
