module

public import FlatAccountability

/-!
# Comparing two separate flat observations

No merged proof or consensus rule is involved. The caller supplies an
ordered roster, a compromise bound covering both observations and, for
probabilities, a joint law with the intended marginals. The two ballots
can have different signer bitmaps. No independence is assumed.
-/

@[expose] public section
namespace FlatContract
open FlatSpec
open scoped ENNReal

namespace MessageRecord
variable (r t : MessageRecord)

/-- Exclude any key that could have been compromised for either vote.
    Two individual caps alone are insufficient as a premise here. -/
def excluded : Finset (Fin r.record.expected.seats.val) :=
  Finset.univ.filter fun i => (r.record.members i).key ∈
    r.record.compromised ∪ t.record.compromised

structure Comparable : Prop where
  size : r.record.expected.seats.val = t.record.expected.seats.val
  roster : r.record.members = Commitment.align size t.record.members
  cap : 3 * Overlap.stake r.record.members (r.excluded t) ≤ totalStake r.record.members

/-- Equal roots need the external length and a concrete separation
    hypothesis to identify the ordered rosters. -/
theorem comparable_of_binding
    (size : r.record.expected.seats.val = t.record.expected.seats.val)
    (root : r.record.expected.rosterRoot = t.record.expected.rosterRoot)
    (binding : Commitment.BindingOn r.record.members (Commitment.align size t.record.members))
    (cap : 3 * Overlap.stake r.record.members (r.excluded t) ≤ totalStake r.record.members) :
    r.Comparable t := by
  refine ⟨size, binding.ordered ?_, cap⟩
  rw [Commitment.digest_align, r.record.root, t.record.root, root]

end MessageRecord

namespace MessageOutput

/-- The key is actually marked in the submitted statement, is outside
    the compromised set, and has a recorded action for the exact vote. -/
def Recorded (r : MessageRecord) (x : MessageOutput) (key : Octets 48) : Prop :=
  (∃ mask, x.submission.request.statement = (r.record.withBitmap mask).expected.encode ∧
    ∃ i ∈ (r.record.withBitmap mask).expected.signers, (r.record.members i).key = key) ∧
  key ∉ r.record.compromised ∧
  SigningAction.vote key r.record.expected.vote ∈ r.initial ++ x.events

def Common (r t : MessageRecord) (x y : MessageOutput) : Prop :=
  ∃ key, x.Recorded r key ∧ y.Recorded t key

/-- Some same key both appears as a marked signer and has an endorsement
    in both logs. No statement about the identity of a person follows. -/
theorem common {r t : MessageRecord} {x y : MessageOutput} (same : r.Comparable t)
    (left : x.Attested r) (right : y.Attested t) : Common r t x y := by
  obtain ⟨a, xa, _, hx, vx⟩ := left
  obtain ⟨b, yb, _, hy, vy⟩ := right
  obtain ⟨i, first, outside, second⟩ :=
    Overlap.outside hx.1 hy.1 same.size same.roster (r.excluded t) same.cap
  let j := i.cast same.size
  have equal : (r.record.members i).key = (t.record.members j).key :=
    congrArg Member.key (congrFun same.roster i)
  have clear : (r.record.members i).key ∉ r.record.compromised ∪ t.record.compromised :=
    fun hit => outside (Finset.mem_filter.mpr ⟨Finset.mem_univ i, hit⟩)
  have safeX : (r.record.members i).key ∉ r.record.compromised :=
    fun h => clear (Finset.mem_union_left _ h)
  have safeY : (t.record.members j).key ∉ t.record.compromised :=
    fun h => clear (Finset.mem_union_right _ (equal.symm ▸ h))
  refine ⟨(r.record.members i).key, ⟨⟨a, xa, i, first, rfl⟩, safeX, ?_⟩, ?_⟩
  · exact vx i (Finset.mem_sdiff.mpr ⟨first, fun h => safeX (Finset.mem_filter.mp h).2⟩)
  · rw [equal]
    exact ⟨⟨b, yb, j, second, rfl⟩, safeY,
      vy j (Finset.mem_sdiff.mpr ⟨second, fun h => safeY (Finset.mem_filter.mp h).2⟩)⟩

/-- For any coupling of two observed executions, the chance that both
    pass the caller's checks yet lack even one such key is at most the
    sum of the two marginal error bounds. Each premise can be supplied
    by MessageAuthorisation.unattested with the relevant marginal law.
    The policy for interpreting two votes remains the caller's. -/
theorem pair_bound {r t : MessageRecord} (same : r.Comparable t)
    (lean rust : Verifier) (a b : Config) (law : PMF (MessageOutput × MessageOutput))
    {u v : ℝ≥0∞}
    (left : (law.map Prod.fst).toOuterMeasure {x | x.Unattested r lean rust a} ≤ u)
    (right : (law.map Prod.snd).toOuterMeasure {y | y.Unattested t lean rust b} ≤ v) :
    law.toOuterMeasure {xy | xy.1.AtCaller r lean rust a ∧ xy.2.AtCaller t lean rust b ∧
      ¬ Common r t xy.1 xy.2} ≤ u + v := by
  rw [PMF.toOuterMeasure_map_apply] at left right
  let f := {xy : MessageOutput × MessageOutput | xy.1.Unattested r lean rust a}
  let g := {xy : MessageOutput × MessageOutput | xy.2.Unattested t lean rust b}
  apply le_trans (law.toOuterMeasure.mono (s₂ := f ∪ g) ?_)
  · exact (MeasureTheory.measure_union_le (μ := law.toOuterMeasure) f g).trans (add_le_add left right)
  · rintro ⟨x, y⟩ ⟨okX, okY, missing⟩
    by_cases h : x.Attested r
    · exact Or.inr ⟨okY, fun k => missing (common same h k)⟩
    · exact Or.inl ⟨okX, h⟩

end MessageOutput
end FlatContract
