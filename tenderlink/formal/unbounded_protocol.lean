import unbounded

/-!
Protocol layer: quorum intersection is an explicit structural interface, proved
from weighted sums in unbounded.lean. Agreement is not a transition guard.
-/
namespace Tenderlink
noncomputable section
universe u v
variable {Node : Type u} {Value : Type v}

/-- Upward-closed quorums with honest pairwise intersection. -/
structure Quorums (Node : Type u) where
  correct : Node → Prop
  quorum : (Node → Prop) → Prop
  mono : ∀ {P Q}, (∀ n, P n → Q n) → quorum P → quorum Q
  inter : ∀ {P Q}, quorum P → quorum Q → ∃ n, correct n ∧ P n ∧ Q n

structure State (Node : Type u) (Value : Type v) where
  pv : Node → Nat → Option Value → Prop
  pc : Node → Nat → Option Value → Prop
  round : Node → Nat
  locked : Node → Option Value
  lockRound : Node → Nat

namespace State
variable (S : State Node Value)

def polka (Q : Quorums Node) (r : Nat) (v : Value) : Prop :=
  Q.quorum (fun n => S.pv n r (some v))
def decision (Q : Quorums Node) (r : Nat) (v : Value) : Prop :=
  Q.quorum (fun n => S.pc n r (some v))

def addPV (n : Node) (v : Option Value) : State Node Value :=
  { S with pv := fun m r u => S.pv m r u ∨ (m = n ∧ r = S.round n ∧ u = v) }

def addPC (n : Node) (v : Option Value) : State Node Value := by
  classical
  exact { S with
    pc := fun m r u => S.pc m r u ∨ (m = n ∧ r = S.round n ∧ u = v)
    locked := fun m => if m = n then (if v = none then S.locked m else v) else S.locked m
    lockRound := fun m => if m = n then (if v = none then S.lockRound m else S.round n) else S.lockRound m }

def enter (n : Node) (r : Nat) : State Node Value := by
  classical
  exact { S with round := fun m => if m = n then r else S.round m }

/-- Nil is always allowed. A nonnil older justification is an actual polka. -/
def mayPV (Q : Quorums Node) (n : Node) (v : Option Value) : Prop :=
  v = none ∨ S.locked n = none ∨ S.locked n = v ∨
    ∃ u t, v = some u ∧ S.lockRound n ≤ t ∧ t < S.round n ∧ S.polka Q t u

/-- Empty correct histories; all possible Byzantine semantic votes are
    preproduced. This is permissive authentication, not a finite memory image. -/
def initial (Q : Quorums Node) : State Node Value :=
  { pv := fun n _ _ => ¬ Q.correct n
    pc := fun n _ _ => ¬ Q.correct n
    round := fun _ => 0
    locked := fun _ => none
    lockRound := fun _ => 0 }
end State

/-- Correct local protocol actions. Round entry may jump arbitrarily, without
    delivery/fairness premises. Nil PC leaves locks unchanged. -/
inductive Step (Q : Quorums Node) : State Node Value → State Node Value → Prop
  | pv (S : State Node Value) (n : Node) (v : Option Value)
      (honest : Q.correct n) (fresh : ∀ u, ¬ S.pv n (S.round n) u)
      (allowed : S.mayPV Q n v) : Step Q S (S.addPV n v)
  | pc (S : State Node Value) (n : Node) (v : Option Value)
      (honest : Q.correct n) (phase : ∃ u, S.pv n (S.round n) u)
      (fresh : ∀ u, ¬ S.pc n (S.round n) u)
      (backed : ∀ x, v = some x → S.polka Q (S.round n) x) : Step Q S (S.addPC n v)
  | enter (S : State Node Value) (n : Node) (r : Nat)
      (honest : Q.correct n) (increase : S.round n < r) : Step Q S (S.enter n r)
  | stutter (S : State Node Value) : Step Q S S

inductive Reachable (Q : Quorums Node) : State Node Value → Prop
  | initial : Reachable Q (State.initial Q)
  | next {S T} : Reachable Q S → Step Q S T → Reachable Q T

/-- Local and causal history invariants only: no certificate agreement or lock
    barrier appears here. The invariants are derived from Step below. -/
structure LocalInvariant (Q : Quorums Node) (S : State Node Value) : Prop where
  pv_once : ∀ n, Q.correct n → ∀ r a b, S.pv n r a → S.pv n r b → a = b
  pc_once : ∀ n, Q.correct n → ∀ r a b, S.pc n r a → S.pc n r b → a = b
  pv_past : ∀ n, Q.correct n → ∀ r v, S.pv n r v → r ≤ S.round n
  pc_past : ∀ n, Q.correct n → ∀ r v, S.pc n r v → r ≤ S.round n
  pc_phase : ∀ n, Q.correct n → ∀ r v, S.pc n r v → ∃ u, S.pv n r u
  pc_polka : ∀ n, Q.correct n → ∀ r v, S.pc n r (some v) → S.polka Q r v
  lock_past : ∀ n, Q.correct n → S.lockRound n ≤ S.round n
  lock_origin : ∀ n, Q.correct n → ∀ v, S.locked n = some v →
    S.pc n (S.lockRound n) (some v)
  lock_latest : ∀ n, Q.correct n → ∀ r v, S.pc n r (some v) →
    S.locked n ≠ none ∧ r ≤ S.lockRound n
  escape : ∀ n, Q.correct n → ∀ r s v u,
    S.pc n r (some v) → S.pv n s (some u) → r < s → v ≠ u →
    ∃ t w, r ≤ t ∧ t < s ∧ w ≠ v ∧ S.polka Q t w

namespace LocalInvariant
variable {Q : Quorums Node} {S : State Node Value}

private theorem polka_growth {T : State Node Value}
    (hg : ∀ n r v, S.pv n r v → T.pv n r v) {r : Nat} {v : Value}
    (hp : S.polka Q r v) : T.polka Q r v :=
  Q.mono (fun n hn => hg n r (some v) hn) hp

/-- Initialization has no correct signature; every local obligation holds. -/
theorem initial : LocalInvariant Q (State.initial Q : State Node Value) := by
  constructor
  · intro n hc r a b ha
    exact False.elim (ha hc)
  · intro n hc r a b ha
    exact False.elim (ha hc)
  · intro n hc r v hp
    exact False.elim (hp hc)
  · intro n hc r v hp
    exact False.elim (hp hc)
  · intro n hc r v hp
    exact False.elim (hp hc)
  · intro n hc r v hp
    exact False.elim (hp hc)
  · intro n hc
    exact Nat.le_refl 0
  · intro n hc v hv
    cases hv
  · intro n hc r v hp
    exact False.elim (hp hc)
  · intro n hc r s v u hpc
    exact False.elim (hpc hc)

/-- The escape history witness for a newly permitted conflicting prevote is
    derived from the actual guard and the current lock's provenance/latestness. -/
private theorem new_pv_escape (I : LocalInvariant Q S) {n : Node}
    (hc : Q.correct n) (fresh : ∀ u, ¬ S.pv n (S.round n) u)
    {r : Nat} {v u : Value} (pc : S.pc n r (some v))
    (different : v ≠ u) (allowed : S.mayPV Q n (some u)) :
    ∃ t w, r ≤ t ∧ t < S.round n ∧ w ≠ v ∧ S.polka Q t w := by
  obtain ⟨locked, latest⟩ := I.lock_latest n hc r v pc
  rcases allowed with hn | hn | same | justified
  · cases hn
  · exact False.elim (locked hn)
  · have origin := I.lock_origin n hc u same
    obtain ⟨a, hp⟩ := I.pc_phase n hc (S.lockRound n) (some u) origin
    have past := I.lock_past n hc
    have ne : S.lockRound n ≠ S.round n := by
      intro he
      exact fresh a (he ▸ hp)
    exact ⟨S.lockRound n, u, latest, by omega, Ne.symm different,
      I.pc_polka n hc (S.lockRound n) u origin⟩
  · obtain ⟨w, t, he, hlt, htr, hp⟩ := justified
    have hew : u = w := Option.some.inj he
    subst w
    exact ⟨t, u, Nat.le_trans latest hlt, htr, Ne.symm different, hp⟩

/-- Preservation by one correct prevote. -/
theorem prevote (I : LocalInvariant Q S) (n : Node) (v : Option Value)
    (hc : Q.correct n) (fresh : ∀ u, ¬ S.pv n (S.round n) u)
    (allowed : S.mayPV Q n v) : LocalInvariant Q (S.addPV n v) := by
  have grow : ∀ m r u, S.pv m r u → (S.addPV n v).pv m r u :=
    fun _ _ _ hp => Or.inl hp
  constructor
  · intro m hm r a b ha hb
    rcases ha with ha | ⟨rfl, rfl, rfl⟩
    · rcases hb with hb | ⟨rfl, rfl, rfl⟩
      · exact I.pv_once m hm r a b ha hb
      · exact False.elim (fresh a ha)
    · rcases hb with hb | ⟨_, _, he⟩
      · exact False.elim (fresh b hb)
      · exact he.symm
  · exact I.pc_once
  · intro m hm r u hp
    rcases hp with hp | ⟨rfl, rfl, rfl⟩
    · exact I.pv_past m hm r u hp
    · exact Nat.le_refl _
  · exact I.pc_past
  · intro m hm r u hp
    obtain ⟨w, hw⟩ := I.pc_phase m hm r u hp
    exact ⟨w, Or.inl hw⟩
  · intro m hm r u hp
    exact polka_growth grow (I.pc_polka m hm r u hp)
  · exact I.lock_past
  · exact I.lock_origin
  · exact I.lock_latest
  · intro m hm r s a b hpc hpv hrs hab
    rcases hpv with hpv | ⟨rfl, rfl, he⟩
    · obtain ⟨t, w, hrt, hts, hwa, hp⟩ := I.escape m hm r s a b hpc hpv hrs hab
      exact ⟨t, w, hrt, hts, hwa, polka_growth grow hp⟩
    · have allowed' : S.mayPV Q m (some b) := he ▸ allowed
      obtain ⟨t, w, hrt, hts, hwa, hp⟩ := new_pv_escape I hm fresh hpc hab allowed'
      exact ⟨t, w, hrt, hts, hwa, polka_growth grow hp⟩
/-- Preservation by one correct precommit, including nil without unlocking. -/
theorem precommit (I : LocalInvariant Q S) (n : Node) (v : Option Value)
    (hc : Q.correct n) (phase : ∃ u, S.pv n (S.round n) u)
    (fresh : ∀ u, ¬ S.pc n (S.round n) u)
    (backed : ∀ x, v = some x → S.polka Q (S.round n) x) :
    LocalInvariant Q (S.addPC n v) := by
  classical
  constructor
  · exact I.pv_once
  · intro m hm r a b ha hb
    rcases ha with ha | ⟨rfl, rfl, rfl⟩
    · rcases hb with hb | ⟨rfl, rfl, rfl⟩
      · exact I.pc_once m hm r a b ha hb
      · exact False.elim (fresh a ha)
    · rcases hb with hb | ⟨_, _, he⟩
      · exact False.elim (fresh b hb)
      · exact he.symm
  · exact I.pv_past
  · intro m hm r u hp
    rcases hp with hp | ⟨rfl, rfl, rfl⟩
    · exact I.pc_past m hm r u hp
    · exact Nat.le_refl _
  · intro m hm r u hp
    rcases hp with hp | ⟨rfl, rfl, rfl⟩
    · exact I.pc_phase m hm r u hp
    · exact phase
  · intro m hm r u hp
    rcases hp with hp | ⟨rfl, rfl, he⟩
    · exact I.pc_polka m hm r u hp
    · exact backed u he.symm
  · intro m hm
    by_cases he : m = n
    · subst m
      cases v with
      | none => simpa [State.addPC] using I.lock_past n hc
      | some w => simp [State.addPC]
    · simpa [State.addPC, he] using I.lock_past m hm
  · intro m hm u hl
    by_cases he : m = n
    · subst m
      cases v with
      | none =>
        have old : S.locked n = some u := by simpa [State.addPC] using hl
        have hp := I.lock_origin n hc u old
        exact Or.inl (by simpa [State.addPC] using hp)
      | some w =>
        have hw : w = u := by simpa [State.addPC] using hl
        subst w
        exact Or.inr ⟨rfl, by simp [State.addPC], rfl⟩
    · have old : S.locked m = some u := by simpa [State.addPC, he] using hl
      have hp := I.lock_origin m hm u old
      exact Or.inl (by simpa [State.addPC, he] using hp)
  · intro m hm r u hp
    by_cases he : m = n
    · subst m
      cases v with
      | none =>
        have old : S.pc n r (some u) := by simpa [State.addPC] using hp
        simpa [State.addPC] using I.lock_latest n hc r u old
      | some w =>
        have hr : r ≤ S.round n := by
          rcases hp with hp | ⟨_, hr, _⟩
          · exact I.pc_past n hc r u hp
          · exact Nat.le_of_eq hr
        simpa [State.addPC] using hr
    · have old : S.pc m r (some u) := by simpa [State.addPC, he] using hp
      simpa [State.addPC, he] using I.lock_latest m hm r u old
  · intro m hm r s a b hpc hpv hrs hab
    rcases hpc with hpc | ⟨rfl, rfl, he⟩
    · exact I.escape m hm r s a b hpc hpv hrs hab
    · have past := I.pv_past m hm s (some b) hpv
      omega

/-- Round jumps preserve signed history and locks; no evidence/fairness premise. -/
theorem enter (I : LocalInvariant Q S) (n : Node) (r : Nat)
    (increase : S.round n < r) : LocalInvariant Q (S.enter n r) := by
  classical
  have grow : ∀ m, S.round m ≤ (S.enter n r).round m := by
    intro m
    by_cases he : m = n
    · subst m
      simpa [State.enter] using Nat.le_of_lt increase
    · simp [State.enter, he]
  constructor
  · exact I.pv_once
  · exact I.pc_once
  · intro m hm s u hp
    exact Nat.le_trans (I.pv_past m hm s u hp) (grow m)
  · intro m hm s u hp
    exact Nat.le_trans (I.pc_past m hm s u hp) (grow m)
  · exact I.pc_phase
  · exact I.pc_polka
  · intro m hm
    exact Nat.le_trans (I.lock_past m hm) (grow m)
  · exact I.lock_origin
  · exact I.lock_latest
  · exact I.escape

theorem step (I : LocalInvariant Q S) {T : State Node Value} (hs : Step Q S T) :
    LocalInvariant Q T := by
  cases hs with
  | pv n v hc fresh allowed => exact I.prevote n v hc fresh allowed
  | pc n v hc phase fresh backed => exact I.precommit n v hc phase fresh backed
  | enter n r hc increase => exact I.enter n r increase
  | stutter => exact I
end LocalInvariant

/-- All local/causal obligations are inductive over every finite execution. -/
theorem reachable_local {Q : Quorums Node} {S : State Node Value}
    (h : Reachable Q S) : LocalInvariant Q S := by
  induction h with
  | initial => exact LocalInvariant.initial
  | next h hs ih => exact ih.step hs

/-- Same-round polka uniqueness is derived, not assumed. -/
theorem uniquePolka {Q : Quorums Node} {S : State Node Value}
    (I : LocalInvariant Q S) {r : Nat} {v u : Value}
    (hv : S.polka Q r v) (hu : S.polka Q r u) : v = u := by
  obtain ⟨n, hc, hpv, hpu⟩ := Q.inter hv hu
  have he := I.pv_once n hc r (some v) (some u) hpv hpu
  exact Option.some.inj he

/-- Every decision has an actual same-round polka. -/
theorem decisionPolka {Q : Quorums Node} {S : State Node Value}
    (I : LocalInvariant Q S) {r : Nat} {v : Value}
    (hv : S.decision Q r v) : S.polka Q r v := by
  obtain ⟨n, hc, hpc, _⟩ := Q.inter hv hv
  exact I.pc_polka n hc r v hpc

/-- Unbounded-round lock barrier by strong induction on the polka round.
    Reception order is irrelevant. No finite round set is enumerated. -/
theorem lockBarrier {Q : Quorums Node} {S : State Node Value}
    (I : LocalInvariant Q S) {r s : Nat} {v u : Value}
    (hd : S.decision Q r v) (hrs : r ≤ s) (hp : S.polka Q s u) : v = u := by
  induction s using Nat.strongRecOn generalizing u with
  | ind s ih =>
    by_cases he : r = s
    · subst s
      exact uniquePolka I (decisionPolka I hd) hp
    · apply Classical.byContradiction
      intro hne
      obtain ⟨n, hc, hpc, hpv⟩ := Q.inter hd hp
      obtain ⟨t, w, hrt, hts, hwv, hpolka⟩ :=
        I.escape n hc r s v u hpc hpv (by omega) hne
      exact hwv (ih t hts hrt hpolka).symm

/-- All nonnil decision certificates agree, across arbitrary natural rounds. -/
theorem agreement_of_local {Q : Quorums Node} {S : State Node Value}
    (I : LocalInvariant Q S) {r s : Nat} {v u : Value}
    (hv : S.decision Q r v) (hu : S.decision Q s u) : v = u := by
  by_cases hrs : r ≤ s
  · exact lockBarrier I hv hrs (decisionPolka I hu)
  · exact (lockBarrier I hu (by omega) (decisionPolka I hv)).symm

/-- Main structural theorem: arbitrary Node/Value types and arbitrary Nat rounds,
    at every reachable state, conditional only on the quorum-system interface. -/
theorem agreement {Q : Quorums Node} {S : State Node Value}
    (reachable : Reachable Q S) {r s : Nat} {v u : Value}
    (hv : S.decision Q r v) (hu : S.decision Q s u) : v = u :=
  agreement_of_local (reachable_local reachable) hv hu

/-- The quorum interface is discharged, not postulated, for any finite weighted
    roster under the non-strict one-third Byzantine bound and strict quorum. -/
def Network.toQuorums (C : Network Node) : Quorums Node where
  correct := C.correct
  quorum := C.quorum
  mono := C.quorum_mono
  inter := C.quorum_intersection

/-- General weighted agreement: no four-node, two-ID or bounded-round premise. -/
theorem weighted_agreement (C : Network Node) {S : State Node Value}
    (reachable : Reachable C.toQuorums S) {r s : Nat} {v u : Value}
    (hv : S.decision C.toQuorums r v) (hu : S.decision C.toQuorums s u) : v = u :=
  agreement reachable hv hu

/-- Threshold-weighted intersection and monotonicity discharge the same
    structural interface, even when the one-third sufficient bound is exceeded. -/
def ThresholdNetwork.toQuorums (C : ThresholdNetwork Node) : Quorums Node where
  correct := C.correct
  quorum := C.quorum
  mono := C.quorum_mono
  inter := C.quorum_intersection

theorem threshold_agreement (C : ThresholdNetwork Node) {S : State Node Value}
    (reachable : Reachable C.toQuorums S) {r s : Nat} {v u : Value}
    (hv : S.decision C.toQuorums r v) (hu : S.decision C.toQuorums s u) : v = u :=
  agreement reachable hv hu

/-- Signed PC history is monotone for every transition, independently of safety. -/
theorem Step.pc_mono {Q : Quorums Node} {S T : State Node Value}
    (hs : Step Q S T) {n : Node} {r : Nat} {v : Option Value}
    (hp : S.pc n r v) : T.pc n r v := by
  cases hs with
  | pv => exact hp
  | pc => exact Or.inl hp
  | enter => exact hp
  | stutter => exact hp

/-- Every finite prefix of an infinite behavior is covered by Reachable. -/
theorem behavior_reachable {Q : Quorums Node} (trace : Nat → State Node Value)
    (start : trace 0 = State.initial Q) (steps : ∀ i, Step Q (trace i) (trace (i + 1)))
    (i : Nat) : Reachable Q (trace i) := by
  induction i with
  | zero => rw [start]; exact Reachable.initial
  | succ i ih => exact Reachable.next ih (steps i)

private theorem behavior_pc_mono {Q : Quorums Node} (trace : Nat → State Node Value)
    (steps : ∀ i, Step Q (trace i) (trace (i + 1))) {i j : Nat} (hij : i ≤ j)
    {n : Node} {r : Nat} {v : Option Value} (hp : (trace i).pc n r v) :
    (trace j).pc n r v := by
  induction j with
  | zero =>
    have hi : i = 0 := by omega
    simpa [hi] using hp
  | succ j ih =>
    by_cases he : i = j + 1
    · simpa [he] using hp
    · exact (steps j).pc_mono (ih (by omega))

/-- Certificates observed at different positions of any infinite behavior also
    agree. No fairness or eventual delivery premise is present. -/
theorem execution_agreement {Q : Quorums Node} (trace : Nat → State Node Value)
    (start : trace 0 = State.initial Q) (steps : ∀ i, Step Q (trace i) (trace (i + 1)))
    {i j r s : Nat} {v u : Value}
    (hv : (trace i).decision Q r v) (hu : (trace j).decision Q s u) : v = u := by
  by_cases hij : i ≤ j
  · have hv' : (trace j).decision Q r v :=
      Q.mono (fun _ hp => behavior_pc_mono trace steps hij hp) hv
    exact agreement (behavior_reachable trace start steps j) hv' hu
  · have hu' : (trace i).decision Q s u :=
      Q.mono (fun _ hp => behavior_pc_mono trace steps (by omega) hp) hu
    exact agreement (behavior_reachable trace start steps i) hv hu'

#print axioms Tenderlink.Network.quorum_intersection
#print axioms Tenderlink.Network.quorum_correct_weight
#print axioms Tenderlink.Network.witness_correct
#print axioms Tenderlink.Network.correct_quorum
#print axioms Tenderlink.Network.quorum_witness_intersection
#print axioms Tenderlink.LocalInvariant.initial
#print axioms Tenderlink.LocalInvariant.prevote
#print axioms Tenderlink.LocalInvariant.precommit
#print axioms Tenderlink.LocalInvariant.enter
#print axioms Tenderlink.reachable_local
#print axioms Tenderlink.uniquePolka
#print axioms Tenderlink.lockBarrier
#print axioms Tenderlink.agreement
#print axioms Tenderlink.weighted_agreement
#print axioms Tenderlink.ThresholdNetwork.quorum_intersection
#print axioms Tenderlink.ThresholdNetwork.strict_iff_minimum
#print axioms Tenderlink.ThresholdNetwork.nonstrict_third_implies_overlap
#print axioms Tenderlink.threshold_agreement
#print axioms Tenderlink.execution_agreement

end
end Tenderlink
