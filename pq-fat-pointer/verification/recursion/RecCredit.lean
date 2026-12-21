module

public import RecRelay

/-!
# Candidate rule for REC-03 and REC-04, pending human review

These are deterministic predicates on one outcome of a *security
experiment*. The verifier receives no log. The prior events must be fixed
independently before submission. A fixed system and configuration govern
both layers and the typed receipt keeps those layers distinct.

This file neither samples such a history nor establishes the existence,
efficiency or success probability of an extractor. The experiment still
has to justify provenance and account for all prior calls.
-/

@[expose] public section
namespace RecursiveV3.Credit
open FlatSpec FlatContract

inductive Receipt
  | parent (config : Config) (statements : List Bytes) (proof : Bytes)
  | child (config : Config) (statement : Bytes) (proof : Bytes)
  deriving DecidableEq

inductive Event
  | issued (receipt : Receipt)
  | observed (receipt : Receipt)
  | failed

/-- The security argument must independently justify each issued event. -/
def earlier (prior : List Event) (r : Receipt) : Prop := .issued r ∈ prior

theorem no_credit (prior : List Event) (r t : Receipt) :
    earlier (prior ++ [.observed t, .failed]) r ↔ earlier prior r := by
  simp [earlier]

theorem parent_match (c d : Config) (ss ts : List Statement) (u v : Bytes) :
    earlier [.issued (.parent c (ss.map Statement.encode) u)]
      (.parent d (ts.map Statement.encode) v) ↔ c = d ∧ ss = ts ∧ u = v := by
  simp only [earlier, List.mem_singleton, Event.issued.injEq, Receipt.parent.injEq]
  have inj : Function.Injective (List.map Statement.encode) :=
    List.map_injective_iff.mpr Statement.encode_injective
  simp only [inj.eq_iff, eq_comm]

theorem child_match (c d : Config) (s t : Statement) (u v : Bytes) :
    earlier [.issued (.child c s.encode u)] (.child d t.encode v) ↔
      c = d ∧ s = t ∧ u = v := by
  simp only [earlier, List.mem_singleton, Event.issued.injEq, Receipt.child.injEq,
    Statement.encode_injective.eq_iff, eq_comm]

/-- No number of earlier child issuances authorizes a parent. -/
theorem children_only (xs : List (Config × Bytes × Bytes)) (c : Config)
    (ss : List Bytes) (wire : Bytes) :
    ¬ earlier (xs.map fun x => .issued (.child x.1 x.2.1 x.2.2)) (.parent c ss wire) := by
  simp [earlier]

variable {K : Type} [Field K] (m : RecursiveV3.Model K) (c : Config)
  (flat : Nat → Statement → Bytes → Prop) (prior : List Event)

/-- Consequences required from externally established honest generation.
An untrusted assertion of a receipt cannot discharge this premise. -/
structure Honest : Prop where
  parent : ∀ ss wire, earlier prior (.parent c (ss.map Statement.encode) wire) →
    (∃ ps, Generated m c.profile ss ps wire) ∧ ∀ s ∈ ss, TrueStatement s
  child : ∀ s wire, earlier prior (.child c s.encode wire) →
    flat c.profile s wire ∧ TrueStatement s

/-- A particular joint result, fixed before checking the predicate. A
missing answer at a child position must be justified by prior issuance. -/
structure Result (ss : List Statement) where
  files : List Relay.File
  answers : (i : Fin ss.length) → Option (FlatSpec.Witness (ss.get i))

def Answer (s : Statement) (proof : Bytes) (a : Option (FlatSpec.Witness s)) : Prop :=
  earlier prior (.child c s.encode proof) ∨
    ∃ w, a = some w ∧ ValidFatPointer s w

def Children (ss : List Statement) (wire : Bytes) (x : Result ss) : Prop :=
  Relay.Matched m c.profile flat ss wire x.files ∧
    ∀ i : Fin ss.length, ∃ f, x.files[i.val]? = some f ∧ Answer c prior (ss.get i) f.2 (x.answers i)

/-- Success of the accounting test. Parent and child acceptance are never
replaced by history membership. This is not a verifier predicate. -/
def Covered (ss : List Statement) (wire : Bytes) (out : Option (Result ss)) : Prop :=
  Accepted m c.profile ss wire ∧
    (earlier prior (.parent c (ss.map Statement.encode) wire) ∨
      ∃ x, out = some x ∧ Children m c flat prior ss wire x)

theorem without_result (ss : List Statement) (wire : Bytes) :
    Covered m c flat prior ss wire none ↔
      Accepted m c.profile ss wire ∧ earlier prior (.parent c (ss.map Statement.encode) wire) := by
  simp [Covered]

theorem new_parent {ss : List Statement} {wire : Bytes} {out : Option (Result ss)}
    (covered : Covered m c flat prior ss wire out)
    (fresh : ¬ earlier prior (.parent c (ss.map Statement.encode) wire)) :
    ∃ x, out = some x ∧ Children m c flat prior ss wire x :=
  covered.2.resolve_left fresh

theorem new_child {ss : List Statement} {wire : Bytes} {x : Result ss}
    (done : Children m c flat prior ss wire x) (i : Fin ss.length) (f : Relay.File)
    (atIndex : x.files[i.val]? = some f)
    (fresh : ¬ earlier prior (.child c (ss.get i).encode f.2)) :
    ∃ w, x.answers i = some w ∧ ValidFatPointer (ss.get i) w := by
  obtain ⟨g, atG, ok⟩ := done.2 i
  obtain rfl := Option.some.inj (atG.symm.trans atIndex)
  exact ok.resolve_left fresh

theorem quorum {ss : List Statement} {wire : Bytes} {out : Option (Result ss)}
    (valid : Honest m c flat prior) (done : Covered m c flat prior ss wire out)
    (i : Fin ss.length) :
    ∃ w : FlatSpec.Witness (ss.get i), ValidFatPointer (ss.get i) w ∧
      2 * totalStake w.roster < 3 * signedStake w.roster := by
  have truth : TrueStatement (ss.get i) := by
    rcases done.2 with earlierParent | ⟨x, _, children⟩
    · exact (valid.parent ss wire earlierParent).2 _ (List.get_mem ss i)
    obtain ⟨f, _, earlierChild | ⟨w, _, good⟩⟩ := children.2 i
    · exact (valid.child _ _ earlierChild).2
    · exact ⟨w, good⟩
  obtain ⟨w, ok⟩ := truth
  exact ⟨w, ok, ok.admission.quorum⟩

end RecursiveV3.Credit
