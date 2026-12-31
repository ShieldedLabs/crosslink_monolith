import unbounded_protocol

/-!
External validity is a separate semantic contract, NOT a consequence of agreement.
`valid` describes one fixed, agreed parent/application context. `judges n r v`
means signer n obtained a Valid judgment for that exact semantic value at round r.
The original Step guards are unchanged; this wrapper only restricts nonnil PCs.
No completeness, common verdict, delivery, or termination premise is imposed.
-/
namespace Tenderlink.Validity
noncomputable section
universe u v
variable {Node : Type u} {Value : Type v}

/-- Local judgment soundness, not agreement between validators. -/
def Sound (judges : Node → Nat → Value → Prop) (valid : Value → Prop) (n : Node) : Prop :=
  ∀ r v, judges n r v → valid v

/-- An operational restriction of the original kernel. The PC constructor adds
    a per-signer judgment only for nonnil votes; PV choices remain permissive.
    This is an explicit semantic wrapper, not a change to generic Step. -/
inductive CheckedStep (Q : Quorums Node) (judges : Node → Nat → Value → Prop) :
    State Node Value → State Node Value → Prop
  | pv (S : State Node Value) (n : Node) (v : Option Value)
      (honest : Q.correct n) (fresh : ∀ u, ¬ S.pv n (S.round n) u)
      (allowed : S.mayPV Q n v) : CheckedStep Q judges S (S.addPV n v)
  | pc (S : State Node Value) (n : Node) (v : Option Value)
      (honest : Q.correct n) (phase : ∃ u, S.pv n (S.round n) u)
      (fresh : ∀ u, ¬ S.pc n (S.round n) u)
      (backed : ∀ x, v = some x → S.polka Q (S.round n) x)
      (checked : ∀ x, v = some x → judges n (S.round n) x) :
      CheckedStep Q judges S (S.addPC n v)
  | enter (S : State Node Value) (n : Node) (r : Nat)
      (honest : Q.correct n) (increase : S.round n < r) :
      CheckedStep Q judges S (S.enter n r)
  | stutter (S : State Node Value) : CheckedStep Q judges S S

inductive CheckedReachable (Q : Quorums Node) (judges : Node → Nat → Value → Prop) :
    State Node Value → Prop
  | initial : CheckedReachable Q judges (State.initial Q)
  | next {S T} : CheckedReachable Q judges S → CheckedStep Q judges S T →
      CheckedReachable Q judges T

/-- Erase only the semantic check; retain the actual original kernel step. -/
theorem CheckedStep.kernelStep {Q : Quorums Node} {judges : Node → Nat → Value → Prop}
    {S T : State Node Value} (h : CheckedStep Q judges S T) : Step Q S T := by
  cases h with
  | pv n v hc fresh allowed => exact Step.pv _ n v hc fresh allowed
  | pc n v hc phase fresh backed checked => exact Step.pc _ n v hc phase fresh backed
  | enter n r hc increase => exact Step.enter _ n r hc increase
  | stutter => exact Step.stutter _

theorem CheckedReachable.kernelReachable {Q : Quorums Node}
    {judges : Node → Nat → Value → Prop} {S : State Node Value}
    (h : CheckedReachable Q judges S) : Reachable Q S := by
  induction h with
  | initial => exact Reachable.initial
  | next h step ih => exact Reachable.next ih step.kernelStep

/-- Every correct nonnil PC has its own signer's judgment as provenance. Byzantine
    PCs are deliberately unconstrained; initial history already permits all of them. -/
def PCProvenance (Q : Quorums Node) (judges : Node → Nat → Value → Prop)
    (S : State Node Value) : Prop :=
  ∀ n, Q.correct n → ∀ r v, S.pc n r (some v) → judges n r v

theorem provenance_step {Q : Quorums Node} {judges : Node → Nat → Value → Prop}
    {S T : State Node Value} (I : PCProvenance Q judges S)
    (h : CheckedStep Q judges S T) : PCProvenance Q judges T := by
  cases h with
  | pv => exact I
  | pc n a hc phase fresh backed checked =>
    intro m hm r v hp
    rcases hp with hp | ⟨rfl, rfl, he⟩
    · exact I m hm r v hp
    · exact checked v he.symm
  | enter => exact I
  | stutter => exact I

theorem pc_provenance {Q : Quorums Node} {judges : Node → Nat → Value → Prop}
    {S : State Node Value} (h : CheckedReachable Q judges S) : PCProvenance Q judges S := by
  induction h with
  | initial =>
    intro n hc r v hp
    exact False.elim (hp hc)
  | next h step ih => exact provenance_step ih step

theorem sound_pc_valid {Q : Quorums Node} {judges : Node → Nat → Value → Prop}
    {valid : Value → Prop} {S : State Node Value} (h : CheckedReachable Q judges S)
    {n : Node} (hc : Q.correct n) (hs : Sound judges valid n)
    {r : Nat} {v : Value} (hp : S.pc n r (some v)) : valid v :=
  hs r v (pc_provenance h n hc r v hp)

/-- Validity-only certificate lemma. No quorum intersection, lock, voting rule,
    or fault-weight bound is needed here: each accepted signer set needs ONE
    participant whose PCs have judgment provenance and whose judgments are sound.
    The witness can differ between certificates. This is sufficient, not a claim
    that this condition is necessary for every possible validity mechanism. -/
theorem certificate_valid_of_sound_witness
    (accepts : (Node → Prop) → Prop) (pc : Node → Nat → Value → Prop)
    (judges : Node → Nat → Value → Prop) (valid : Value → Prop) (sound : Node → Prop)
    (provenance : ∀ n, sound n → ∀ r v, pc n r v → judges n r v)
    (soundness : ∀ n, sound n → Sound judges valid n)
    (hasWitness : ∀ P, accepts P → ∃ n, sound n ∧ P n)
    {r : Nat} {v : Value} (certificate : accepts (fun n => pc n r v)) : valid v := by
  obtain ⟨n, hn, hp⟩ := hasWitness _ certificate
  exact soundness n hn r v (provenance n hn r v hp)

/-- A checked kernel certificate is valid if its quorum contains a correct signer
    whose judgments are sound. Not all correct judgments need be sound. -/
theorem certificate_valid {Q : Quorums Node} {judges : Node → Nat → Value → Prop}
    {valid : Value → Prop} {S : State Node Value} (h : CheckedReachable Q judges S)
    (hasWitness : ∀ P, Q.quorum P → ∃ n, Q.correct n ∧ Sound judges valid n ∧ P n)
    {r : Nat} {v : Value} (certificate : S.decision Q r v) : valid v := by
  exact certificate_valid_of_sound_witness Q.quorum (fun n r v => S.pc n r (some v))
    judges valid (fun n => Q.correct n ∧ Sound judges valid n)
    (fun n hn r v hp => pc_provenance h n hn.1 r v hp)
    (fun n hn => hn.2)
    (fun P hp => by
      obtain ⟨n, hc, hs, hn⟩ := hasWitness P hp
      exact ⟨n, ⟨hc, hs⟩, hn⟩) certificate

/-- Standard weighted instantiation: Network.quorum_correct supplies a witness.
    C already carries 3*faultyWeight ≤ totalWeight and strict 2/3 quorum. This
    instantiation is stronger than the generic validity-only witness requirement. -/
theorem weighted_certificate_valid (C : Network Node)
    {judges : Node → Nat → Value → Prop} {valid : Value → Prop} {S : State Node Value}
    (h : CheckedReachable C.toQuorums judges S)
    (soundness : ∀ n, C.correct n → Sound judges valid n)
    {r : Nat} {v : Value} (certificate : S.decision C.toQuorums r v) : valid v := by
  apply certificate_valid h ?_ certificate
  intro P hp
  obtain ⟨n, hc, hn⟩ := C.quorum_correct hp
  exact ⟨n, hc, soundness n hc, hn⟩

/-- Agreement follows by embedding, separately from judgment soundness. -/
theorem checked_agreement {Q : Quorums Node} {judges : Node → Nat → Value → Prop}
    {S : State Node Value} (h : CheckedReachable Q judges S) {r s : Nat} {v u : Value}
    (hv : S.decision Q r v) (hu : S.decision Q s u) : v = u :=
  Tenderlink.agreement h.kernelReachable hv hu

/-- All finite positions of a possibly infinite checked behavior are included.
    There is no fairness or judgment-termination assumption. -/
theorem behavior_reachable {Q : Quorums Node} {judges : Node → Nat → Value → Prop}
    (trace : Nat → State Node Value) (start : trace 0 = State.initial Q)
    (steps : ∀ i, CheckedStep Q judges (trace i) (trace (i + 1))) (i : Nat) :
    CheckedReachable Q judges (trace i) := by
  induction i with
  | zero => rw [start]; exact CheckedReachable.initial
  | succ i ih => exact CheckedReachable.next ih (steps i)

namespace Tests
/-- Positive-weight, nonempty roster: this is not a no-certificate model. -/
def solo : Network Unit where
  roster := [()]
  weight := fun _ => 1
  faulty := fun _ => False
  faultBound := by simp [mass]

theorem solo_correct : solo.toQuorums.correct () := by
  simp [Network.toQuorums, Network.correct, solo]

theorem solo_quorum {P : Unit → Prop} (h : P ()) : solo.toQuorums.quorum P := by
  simp [Network.toQuorums, Network.quorum, Network.total, solo, mass, h]

/-- For any Nat round and any objectively valid value, an actual checked sequence
    (optional jump, PV, PC) produces a valid certificate. The judgment is `valid`,
    so soundness is proved by identity, not assumed for this witness. -/
theorem arbitrary_round_valid_certificate {Value : Type v} (valid : Value → Prop)
    (r : Nat) (v : Value) (hv : valid v) :
    ∃ S : State Unit Value, CheckedReachable solo.toQuorums (fun _ _ => valid) S ∧
      S.decision solo.toQuorums r v ∧ valid v := by
  let S0 : State Unit Value := State.initial solo.toQuorums
  have h0 : CheckedReachable solo.toQuorums (fun _ _ => valid) S0 := CheckedReachable.initial
  have ready : ∃ S : State Unit Value,
      CheckedReachable solo.toQuorums (fun _ _ => valid) S ∧
      S.round () = r ∧ S.locked () = none ∧
      (∀ n t u, ¬ S.pv n t u) ∧ (∀ n t u, ¬ S.pc n t u) := by
    cases r with
    | zero =>
      refine ⟨S0, h0, rfl, rfl, ?_, ?_⟩
      · intro n t u hp; cases n; exact hp solo_correct
      · intro n t u hp; cases n; exact hp solo_correct
    | succ k =>
      let S1 := S0.enter () (k + 1)
      have h1 : CheckedReachable solo.toQuorums (fun _ _ => valid) S1 :=
        CheckedReachable.next h0
          (CheckedStep.enter S0 () (k + 1) solo_correct (by simp [S0, State.initial]))
      refine ⟨S1, h1, ?_, rfl, ?_, ?_⟩
      · simp [S1, State.enter]
      · intro n t u hp; cases n; exact hp solo_correct
      · intro n t u hp; cases n; exact hp solo_correct
  obtain ⟨S, hs, round, unlocked, noPV, noPC⟩ := ready
  let P := S.addPV () (some v)
  have hP : CheckedReachable solo.toQuorums (fun _ _ => valid) P := CheckedReachable.next hs
    (CheckedStep.pv S () (some v) solo_correct (noPV () (S.round ()))
      (Or.inr (Or.inl unlocked)))
  have pv : P.pv () r (some v) := Or.inr ⟨rfl, round.symm, rfl⟩
  have hp : P.polka solo.toQuorums r v := solo_quorum pv
  let C := P.addPC () (some v)
  have hC : CheckedReachable solo.toQuorums (fun _ _ => valid) C := CheckedReachable.next hP
    (CheckedStep.pc P () (some v) solo_correct ⟨some v, round ▸ pv⟩
      (noPC () (S.round ())) (by intro x hx; cases hx; exact round ▸ hp)
      (by intro x hx; cases hx; exact hv))
  exact ⟨C, hC, solo_quorum (Or.inr ⟨rfl, round.symm, rfl⟩), hv⟩

/-- A closed positive instance: the valid Boolean body true is certified at
    every natural round in the positive one-node network. -/
theorem valid_certificate_at_every_round (r : Nat) :
    ∃ S : State Unit Bool,
      CheckedReachable solo.toQuorums (fun _ _ v => v = true) S ∧
      S.decision solo.toQuorums r true := by
  obtain ⟨S, hs, cert, _⟩ := arbitrary_round_valid_certificate (fun v : Bool => v = true) r true rfl
  exact ⟨S, hs, cert⟩

/-- Checked ABSTRACT negative control: always-Valid judgments can certify an
    objectively invalid symbolic value while original agreement still holds.
    No real payload/node is constructed. Soundness is deliberately NOT present. -/
theorem agreement_without_validity (r : Nat) :
    ∃ S : State Unit Bool,
      CheckedReachable solo.toQuorums (fun _ _ _ => True) S ∧
      Reachable solo.toQuorums S ∧ S.decision solo.toQuorums r false ∧
      ¬ (fun v : Bool => v = true) false ∧
      (∀ s t v u, S.decision solo.toQuorums s v → S.decision solo.toQuorums t u → v = u) ∧
      ¬ Sound (fun _ : Unit => fun _ : Nat => fun _ : Bool => True)
        (fun v => v = true) () := by
  obtain ⟨S, hs, cert, _⟩ := arbitrary_round_valid_certificate (fun _ : Bool => True) r false True.intro
  refine ⟨S, hs, hs.kernelReachable, cert, Bool.noConfusion, ?_, ?_⟩
  · intro s t v u hv hu
    exact Tenderlink.agreement hs.kernelReachable hv hu
  · intro sound
    exact Bool.noConfusion (sound r false True.intro)
end Tests

#print axioms Tenderlink.Validity.CheckedStep.kernelStep
#print axioms Tenderlink.Validity.CheckedReachable.kernelReachable
#print axioms Tenderlink.Validity.provenance_step
#print axioms Tenderlink.Validity.pc_provenance
#print axioms Tenderlink.Validity.sound_pc_valid
#print axioms Tenderlink.Validity.certificate_valid_of_sound_witness
#print axioms Tenderlink.Validity.certificate_valid
#print axioms Tenderlink.Validity.weighted_certificate_valid
#print axioms Tenderlink.Validity.checked_agreement
#print axioms Tenderlink.Validity.behavior_reachable
#print axioms Tenderlink.Validity.Tests.solo_correct
#print axioms Tenderlink.Validity.Tests.solo_quorum
#print axioms Tenderlink.Validity.Tests.arbitrary_round_valid_certificate
#print axioms Tenderlink.Validity.Tests.valid_certificate_at_every_round
#print axioms Tenderlink.Validity.Tests.agreement_without_validity
end
end Tenderlink.Validity
