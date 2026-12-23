import unbounded_protocol

/-!
Durable-authorization wrapper, NOT a machine-checked refinement of Rust.

A semantic vote may become irrevocably authorized, together with its lock,
before its signature bytes exist. The core State is the history of those
committed authorizations. Materialized and published signatures are separate
histories and are proved to be subsets of authorization history.

Staging does not authorize anything. A successful atomic durable commit is the
linearization point. Crashes discard staging, never a successful durable commit.
The commit transition must satisfy the kernel's local rules; proving that Rust
and its store implement this relation remains an external refinement obligation.
-/
namespace Tenderlink.Authorization
noncomputable section
universe u v
variable {Node : Type u} {Value : Type v}

abbrev Votes (Node : Type u) (Value : Type v) := Node → Nat → Option Value → Prop

def add (h : Votes Node Value) (n : Node) (r : Nat) (v : Option Value) : Votes Node Value :=
  fun m s w => h m s w ∨ (m = n ∧ s = r ∧ w = v)

structure Machine (Node : Type u) (Value : Type v) where
  durable : State Node Value
  staged : Option (State Node Value)
  signedPV : Votes Node Value
  signedPC : Votes Node Value
  publishedPV : Votes Node Value
  publishedPC : Votes Node Value

namespace Machine

def initial (Q : Quorums Node) : Machine Node Value where
  durable := State.initial Q
  staged := none
  signedPV := fun _ _ _ => False
  signedPC := fun _ _ _ => False
  publishedPV := fun _ _ _ => False
  publishedPC := fun _ _ _ => False

/-- All signature histories are ghost histories, including signatures that a
    hostile environment might retain after the producing process crashes. -/
inductive Transition (Q : Quorums Node) : Machine Node Value → Machine Node Value → Prop
  | stage (M : Machine Node Value) (candidate : State Node Value) :
      Transition Q M { M with staged := some candidate }
  | commit (M : Machine Node Value) (candidate : State Node Value)
      (ready : M.staged = some candidate) (valid : Step Q M.durable candidate) :
      Transition Q M { M with durable := candidate, staged := none }
  | materializePV (M : Machine Node Value) (n : Node) (r : Nat) (v : Option Value)
      (authorized : M.durable.pv n r v) :
      Transition Q M { M with signedPV := add M.signedPV n r v }
  | materializePC (M : Machine Node Value) (n : Node) (r : Nat) (v : Option Value)
      (authorized : M.durable.pc n r v) :
      Transition Q M { M with signedPC := add M.signedPC n r v }
  | publishPV (M : Machine Node Value) (n : Node) (r : Nat) (v : Option Value)
      (signed : M.signedPV n r v) :
      Transition Q M { M with publishedPV := add M.publishedPV n r v }
  | publishPC (M : Machine Node Value) (n : Node) (r : Nat) (v : Option Value)
      (signed : M.signedPC n r v) :
      Transition Q M { M with publishedPC := add M.publishedPC n r v }
  | crash (M : Machine Node Value) : Transition Q M { M with staged := none }
  | stutter (M : Machine Node Value) : Transition Q M M

inductive Reachable (Q : Quorums Node) : Machine Node Value → Prop
  | initial : Reachable Q (Machine.initial Q)
  | next {M N} : Reachable Q M → Transition Q M N → Reachable Q N

structure Invariant (Q : Quorums Node) (M : Machine Node Value) : Prop where
  projected : Tenderlink.Reachable Q M.durable
  signed_pv : ∀ n r v, M.signedPV n r v → M.durable.pv n r v
  signed_pc : ∀ n r v, M.signedPC n r v → M.durable.pc n r v
  published_pv : ∀ n r v, M.publishedPV n r v → M.signedPV n r v
  published_pc : ∀ n r v, M.publishedPC n r v → M.signedPC n r v

private theorem pv_mono {Q : Quorums Node} {S T : State Node Value}
    (hs : Step Q S T) {n : Node} {r : Nat} {v : Option Value}
    (hp : S.pv n r v) : T.pv n r v := by
  cases hs with
  | pv => exact Or.inl hp
  | pc => exact hp
  | enter => exact hp
  | stutter => exact hp

theorem invariant_initial (Q : Quorums Node) :
    Invariant Q (Machine.initial Q : Machine Node Value) := by
  constructor
  · exact Tenderlink.Reachable.initial
  · intro n r v hp; exact False.elim hp
  · intro n r v hp; exact False.elim hp
  · intro n r v hp; exact False.elim hp
  · intro n r v hp; exact False.elim hp

/-- Every microstep is either one kernel transition (durable commit) or a
    stutter of its projection. The actual-signature subset obligations are also
    preserved, including across crashes and materialization/publication cuts. -/
theorem invariant_step {Q : Quorums Node} {M N : Machine Node Value}
    (I : Invariant Q M) (step : Transition Q M N) : Invariant Q N := by
  cases step with
  | stage candidate => exact ⟨I.projected, I.signed_pv, I.signed_pc, I.published_pv, I.published_pc⟩
  | commit candidate ready valid =>
    exact ⟨Tenderlink.Reachable.next I.projected valid,
      fun n r v hp => pv_mono valid (I.signed_pv n r v hp),
      fun n r v hp => valid.pc_mono (I.signed_pc n r v hp),
      I.published_pv, I.published_pc⟩
  | materializePV n r v auth =>
    refine ⟨I.projected, ?_, I.signed_pc, ?_, I.published_pc⟩
    · intro m s w hp
      rcases hp with hp | ⟨rfl, rfl, rfl⟩
      · exact I.signed_pv m s w hp
      · exact auth
    · intro m s w hp
      exact Or.inl (I.published_pv m s w hp)
  | materializePC n r v auth =>
    refine ⟨I.projected, I.signed_pv, ?_, I.published_pv, ?_⟩
    · intro m s w hp
      rcases hp with hp | ⟨rfl, rfl, rfl⟩
      · exact I.signed_pc m s w hp
      · exact auth
    · intro m s w hp
      exact Or.inl (I.published_pc m s w hp)
  | publishPV n r v signed =>
    refine ⟨I.projected, I.signed_pv, I.signed_pc, ?_, I.published_pc⟩
    intro m s w hp
    rcases hp with hp | ⟨rfl, rfl, rfl⟩
    · exact I.published_pv m s w hp
    · exact signed
  | publishPC n r v signed =>
    refine ⟨I.projected, I.signed_pv, I.signed_pc, I.published_pv, ?_⟩
    intro m s w hp
    rcases hp with hp | ⟨rfl, rfl, rfl⟩
    · exact I.published_pc m s w hp
    · exact signed
  | crash => exact ⟨I.projected, I.signed_pv, I.signed_pc, I.published_pv, I.published_pc⟩
  | stutter => exact I

theorem invariant {Q : Quorums Node} {M : Machine Node Value}
    (h : Reachable Q M) : Invariant Q M := by
  induction h with
  | initial => exact invariant_initial Q
  | next h step ih => exact invariant_step ih step

/-- An actual polka is a polka in committed authorization history. Thus guards
    justified by actual signatures may use the more permissive core kernel. -/
theorem signed_polka_authorized {Q : Quorums Node} {M : Machine Node Value}
    (h : Reachable Q M) {r : Nat} {v : Value}
    (hp : Q.quorum (fun n => M.signedPV n r (some v))) : M.durable.polka Q r v :=
  Q.mono (fun n hv => (invariant h).signed_pv n r (some v) hv) hp

theorem published_polka_authorized {Q : Quorums Node} {M : Machine Node Value}
    (h : Reachable Q M) {r : Nat} {v : Value}
    (hp : Q.quorum (fun n => M.publishedPV n r (some v))) : M.durable.polka Q r v :=
  signed_polka_authorized h
    (Q.mono (fun n hv => (invariant h).published_pv n r (some v) hv) hp)

/-- Agreement for actual materialized signature certificates, even though locks
    and authorizations can be durably committed before these signatures exist. -/
theorem signed_agreement {Q : Quorums Node} {M : Machine Node Value}
    (h : Reachable Q M) {r s : Nat} {v u : Value}
    (hv : Q.quorum (fun n => M.signedPC n r (some v)))
    (hu : Q.quorum (fun n => M.signedPC n s (some u))) : v = u := by
  have I := invariant h
  exact Tenderlink.agreement I.projected
    (Q.mono (fun n hp => I.signed_pc n r (some v) hp) hv)
    (Q.mono (fun n hp => I.signed_pc n s (some u) hp) hu)

theorem published_agreement {Q : Quorums Node} {M : Machine Node Value}
    (h : Reachable Q M) {r s : Nat} {v u : Value}
    (hv : Q.quorum (fun n => M.publishedPC n r (some v)))
    (hu : Q.quorum (fun n => M.publishedPC n s (some u))) : v = u := by
  have I := invariant h
  exact signed_agreement h
    (Q.mono (fun n hp => I.published_pc n r (some v) hp) hv)
    (Q.mono (fun n hp => I.published_pc n s (some u) hp) hu)

#print axioms Tenderlink.Authorization.Machine.invariant_initial
#print axioms Tenderlink.Authorization.Machine.invariant_step
#print axioms Tenderlink.Authorization.Machine.invariant
#print axioms Tenderlink.Authorization.Machine.signed_polka_authorized
#print axioms Tenderlink.Authorization.Machine.signed_agreement
#print axioms Tenderlink.Authorization.Machine.published_agreement

end Machine
end
end Tenderlink.Authorization
