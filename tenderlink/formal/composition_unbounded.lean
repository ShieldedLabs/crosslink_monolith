import unbounded_protocol

/-!
Arbitrary-height composition of authenticated local certificate histories.
This is an abstract interface theorem, not a refinement of the Rust host.
Context must include the ENTIRE interpretation (parent state, roster/weights,
namespace and semantic IDs), not merely an untrusted peer's height number.
-/
namespace Tenderlink.Composition
noncomputable section
universe u v w

/-- `successor` is a common deterministic state/configuration transition from
    the exact predecessor context and certified value. Certificate histories are
    ghost evidence; they impose no delivery, storage, or progress requirement. -/
structure System (Context : Type u) (Value : Type v) where
  initial : Context
  successor : Nat → Context → Value → Context
  certificate : Nat → Context → Value → Prop

namespace System
variable {Context : Type u} {Value : Type v} (M : System Context Value)

/-- Authentication/adoption contract. The only initial authority is the common
    checkpoint. Every successor requires an authorized predecessor AND a genuine
    certificate in that predecessor's exact context. This relation does not
    contain context uniqueness or agreement as a guard. -/
inductive Authorized : Nat → Context → Prop
  | initial : Authorized 0 M.initial
  | successor {h c v} : Authorized h c → M.certificate h c v →
      Authorized (h + 1) (M.successor h c v)

/-- Accepted evidence is scoped to an authorized context. Unauthenticated or
    separately bootstrapped certificate histories are not accepted evidence. -/
def Accepted (h : Nat) (c : Context) (v : Value) : Prop :=
  M.Authorized h c ∧ M.certificate h c v

/-- Context uniqueness is a CONSEQUENCE of height induction and local agreement,
    not an assumption. Different rosters at adjacent heights need not overlap. -/
theorem context_unique
    (localAgreement : ∀ h c, M.Authorized h c → ∀ v u,
      M.certificate h c v → M.certificate h c u → v = u)
    (h : Nat) {c d : Context}
    (hc : M.Authorized h c) (hd : M.Authorized h d) : c = d := by
  induction h generalizing c d with
  | zero =>
    cases hc
    cases hd
    rfl
  | succ h ih =>
    cases hc with
    | successor hp hv =>
      cases hd with
      | successor hq hu =>
        have he := ih hp hq
        cases he
        have values := localAgreement h _ hp _ _ hv hu
        cases values
        rfl

/-- Every accepted certificate at EVERY natural height agrees with every other
    accepted certificate there, even if their claimed contexts initially differ. -/
theorem agreement
    (localAgreement : ∀ h c, M.Authorized h c → ∀ v u,
      M.certificate h c v → M.certificate h c u → v = u)
    {h : Nat} {c d : Context} {v u : Value}
    (hv : M.Accepted h c v) (hu : M.Accepted h d u) : v = u := by
  have he := M.context_unique localAgreement h hv.1 hu.1
  cases he
  exact localAgreement h c hv.1 v u hv.2 hu.2

/-- Exact predecessor binding, exposed without a message-arrival axiom. Every
    authorized noninitial context comes from an actually certified predecessor,
    not from a peer-supplied configuration or a guessed parent. -/
theorem predecessor {h : Nat} {d : Context} (hd : M.Authorized (h + 1) d) :
    ∃ c v, M.Accepted h c v ∧ d = M.successor h c v := by
  cases hd with
  | successor hc hv => exact ⟨_, _, ⟨hc, hv⟩, rfl⟩

/-- If the application supplies a semantic parent projection, the successor
    contract must bind BOTH the predecessor context and its exact certified
    value. This is a separate host obligation, not inferred from signatures. -/
theorem parent_binding (parent : Context → Option (Context × Value))
    (bound : ∀ h c v, parent (M.successor h c v) = some (c, v))
    {h : Nat} {d : Context} (hd : M.Authorized (h + 1) d) :
    ∃ c v, M.Accepted h c v ∧ parent d = some (c, v) := by
  obtain ⟨c, v, hc, rfl⟩ := M.predecessor hd
  exact ⟨c, v, hc, bound h c v⟩
end System

/-- Weighted local instantiation. Each (height, context) denotes ONE cumulative
    authenticated ghost history, encompassing all correct authorities and all
    accepted evidence for that interpretation. Separate independently reachable
    executions cannot be treated as the same history. -/
def weightedSystem {Context : Type u} {Value : Type v} {Node : Type w}
    (initial : Context) (successor : Nat → Context → Value → Context)
    (network : Nat → Context → Network Node)
    (history : Nat → Context → State Node Value) : System Context Value where
  initial := initial
  successor := successor
  certificate := fun h c v => ∃ r, (history h c).decision (network h c).toQuorums r v

/-- Local agreement is DISCHARGED by Tenderlink.weighted_agreement, not postulated.
    Networks carry the independently proved 3F ≤ W weighted honest intersection.
    Only authorized histories need be reachable in the abstract local protocol. -/
theorem weighted_local_agreement {Context : Type u} {Value : Type v} {Node : Type w}
    (initial : Context) (successor : Nat → Context → Value → Context)
    (network : Nat → Context → Network Node) (history : Nat → Context → State Node Value)
    (reachable : ∀ h c, (weightedSystem initial successor network history).Authorized h c →
      Reachable (network h c).toQuorums (history h c)) :
    ∀ h c, (weightedSystem initial successor network history).Authorized h c → ∀ v u,
      (weightedSystem initial successor network history).certificate h c v →
      (weightedSystem initial successor network history).certificate h c u → v = u := by
  intro h c hc v u hv hu
  obtain ⟨r, hr⟩ := hv
  obtain ⟨s, hs⟩ := hu
  exact Tenderlink.weighted_agreement (network h c) (reachable h c hc) hr hs

/-- Machine-linked arbitrary-height weighted tenderlink certificate agreement. There is
    no adjacent-roster overlap, fixed roster size, bounded round, fairness, or
    global agreement premise. Authentication, deterministic state reconstruction,
    and correct local reachable-history representation remain explicit contracts. -/
theorem weighted_agreement {Context : Type u} {Value : Type v} {Node : Type w}
    (initial : Context) (successor : Nat → Context → Value → Context)
    (network : Nat → Context → Network Node) (history : Nat → Context → State Node Value)
    (reachable : ∀ h c, (weightedSystem initial successor network history).Authorized h c →
      Reachable (network h c).toQuorums (history h c))
    {h : Nat} {c d : Context} {v u : Value}
    (hv : (weightedSystem initial successor network history).Accepted h c v)
    (hu : (weightedSystem initial successor network history).Accepted h d u) : v = u :=
  System.agreement _ (weighted_local_agreement initial successor network history reachable) hv hu

/-- Any-time variant: evidence may be retained from arbitrary positions in one
    local behavior. Time is ghost history position, not a delivery deadline. -/
def weightedBehaviorSystem {Context : Type u} {Value : Type v} {Node : Type w}
    (initial : Context) (successor : Nat → Context → Value → Context)
    (network : Nat → Context → Network Node)
    (trace : Nat → Context → Nat → State Node Value) : System Context Value where
  initial := initial
  successor := successor
  certificate := fun h c v => ∃ i r, (trace h c i).decision (network h c).toQuorums r v

/-- The behavior corollary accepts certificates from different local observation
    times. Its local protocol premises are initialization and Step at every finite
    position, hence Reachable at each such position; no fairness is postulated. -/
theorem weighted_behavior_agreement
    {Context : Type u} {Value : Type v} {Node : Type w}
    (initial : Context) (successor : Nat → Context → Value → Context)
    (network : Nat → Context → Network Node)
    (trace : Nat → Context → Nat → State Node Value)
    (start : ∀ h c, (weightedBehaviorSystem initial successor network trace).Authorized h c →
      trace h c 0 = State.initial (network h c).toQuorums)
    (steps : ∀ h c, (weightedBehaviorSystem initial successor network trace).Authorized h c →
      ∀ i, Step (network h c).toQuorums (trace h c i) (trace h c (i + 1)))
    {h : Nat} {c d : Context} {v u : Value}
    (hv : (weightedBehaviorSystem initial successor network trace).Accepted h c v)
    (hu : (weightedBehaviorSystem initial successor network trace).Accepted h d u) : v = u := by
  apply System.agreement _ ?_ hv hu
  intro h c hc v u hv hu
  obtain ⟨i, r, hr⟩ := hv
  obtain ⟨j, s, hs⟩ := hu
  exact Tenderlink.execution_agreement (trace h c) (start h c hc) (steps h c hc) hr hs

#print axioms Tenderlink.Composition.weighted_behavior_agreement
#print axioms Tenderlink.Composition.System.context_unique
#print axioms Tenderlink.Composition.System.agreement
#print axioms Tenderlink.Composition.System.predecessor
#print axioms Tenderlink.Composition.System.parent_binding
#print axioms Tenderlink.Composition.weighted_local_agreement
#print axioms Tenderlink.Composition.weighted_agreement
end
end Tenderlink.Composition
