module

public import FlatAccessMachine

/-!
# M3-08. The strict public relay with a verifier record

An in-scope relay may arrive with an accurate verifier record. Prove
equivalence to a program operating on public inputs, for a common setup
charge. Then state how much additional budget suffices when the stored
record was supplied for free. No claims about actual running time follow.
-/

@[expose] public section
namespace FlatAccess
open FlatSpec FlatContract FlatProtocol FlatRelay
open scoped ENNReal

abbrev Inputs := Source candidate cfg

/-- The proof of provenance and the justification of the record are not
    available to the program. Only the server methods can return data. -/
structure Ticket (P : Inputs) where
  input : { r // P.allowed r }
  view : Option Observation
  faithful : Faithful input.val view

variable {m : Model} {P : Inputs} (L : Local m) (fee : Setup)
  {B B' : Budget m} {ε δ : ℝ≥0∞}

def makeTicket {P : Inputs} (z : { r // P.allowed r }) : Ticket P :=
  ⟨z, inspect z.val, (faithful_iff ..).mpr rfl⟩

noncomputable def recorded (P : Inputs) : Experiment m candidate cfg where
  Program := Unit
  Auxiliary := Ticket P
  Extractor := Program L
  history t := P.history t.input
  issued t := P.issued t.input
  run _ t := PMF.pure ⟨t.input.val, []⟩
  runCost _ t := bill t.input.val
  joint _ e t := ((run L e.code (service t.input.val t.view)).map Outcome.answer).map
    (deliver ⟨t.input.val, []⟩)
  jointCost _ e t := plus (bill t.input.val) (plus (fee t.input.val) (e.limit t.input.val))

theorem same_joint (a : Unit) (e : Program L) (t : Ticket P) :
    (recorded L fee P).joint a e t = (prior P (compiled L fee)).joint a e t.input := by
  change ((run L e.code (service t.input.val t.view)).map Outcome.answer).map _ =
    ((run L e.code (fromBytes t.input.val)).map Outcome.answer).map _
  rw [compile_exact L _ t.faithful]

/-- Exactly the same M2 strict goal, including its distribution loss,
    failure bound, worst-case budget and order of the quantifiers. -/
theorem recording_iff :
    KnowledgeSoundness (recorded L fee P) B .strict ε δ ↔
    KnowledgeSoundness (prior P (compiled L fee)) B .strict ε δ := by
  constructor
  · rintro ⟨⟨a, t, active⟩, lt, know⟩
    refine ⟨⟨a, t.input, active⟩, lt, ?_⟩
    intro p used
    obtain ⟨z, admissible⟩ := used
    obtain ⟨e, works⟩ := know p ⟨makeTicket z, admissible⟩
    refine ⟨e, ?_⟩
    intro x scope
    have result := works (makeTicket x) scope
    rw [same_joint L fee (P := P) p e (makeTicket x)] at result
    exact result
  · rintro ⟨⟨a, z, active⟩, lt, know⟩
    refine ⟨⟨a, makeTicket z, active⟩, lt, ?_⟩
    intro p used
    obtain ⟨t, admissible⟩ := used
    obtain ⟨e, works⟩ := know p ⟨t.input, admissible⟩
    refine ⟨e, ?_⟩
    intro x scope
    rw [same_joint L fee (P := P) p e x]
    exact works x.input scope

theorem public_necessary (strong : KnowledgeSoundness (recorded L fee P) B .strict ε δ) :
    PublicOpening P (compiled L fee) B ε := by
  obtain ⟨_, t, scope⟩ := strong.1
  exact (strict_iff ⟨t.input.val, t.input.property, scope⟩ strong.2.1).mp
    ((recording_iff L fee).mp strong)

/-- This direction does not need a completeness assumption. The reverse
    implication in `strict_iff` requires that the experiment be live. -/
theorem issued_necessary
    (strong : KnowledgeSoundness (recorded L fee (priorIssue candidate cfg)) B .strict ε δ) :
    ∃ e : Program L, ∀ r, Issuable candidate cfg r → (bill r).fits B.adversary →
      (plus (bill r) (plus (fee r) (e.limit r))).fits B.extractor ∧
      ((run L e.code (fromBytes r)).map Outcome.answer).toOuterMeasure
        {a | ¬ ValidReply r.statement a} ≤ ε := by
  obtain ⟨e, works⟩ := public_necessary L fee strong
  refine ⟨e, ?_⟩
  intro r issued fits
  obtain ⟨budget, output⟩ := works r issued fits
  obtain ⟨_, _, _, _, _, accepts⟩ := issued
  exact ⟨budget, output accepts⟩

theorem v4_iff (copies : (copyCost 1048814).fits B.adversary)
    (complete : Complete candidate cfg 0) (lt : ε + δ < 1) :
    KnowledgeSoundness (recorded L fee (priorIssue candidate cfg)) B .strict ε δ ↔
      PublicOpening (priorIssue candidate cfg) (compiled L fee) B ε :=
  (recording_iff L fee).trans (v4_issued (compiled L fee) copies complete lt)

/-- Even free precomputation makes no *information* difference. A resource
    transfer needs room in all nine components for the new setup. No such
    room is silently added to the stipulated M2 budget. -/
theorem account_setup {reserve : Cost} (same : B'.adversary = B.adversary)
    (charge : ∀ r, P.allowed r → (bill r).fits B.adversary → (fee r).fits reserve)
    (room : (plus B.extractor reserve).fits B'.extractor)
    (strong : KnowledgeSoundness (recorded L (fun _ => ticks 0) P) B .strict ε δ) :
    PublicOpening P (compiled L fee) B' ε := by
  obtain ⟨e, works⟩ := public_necessary L (fun _ => ticks 0) strong
  refine ⟨e, ?_⟩
  intro r allowed cost
  rw [same] at cost
  obtain ⟨budget, opens⟩ := works r allowed cost
  refine ⟨?_, opens⟩
  have extra := charge r allowed cost
  change (plus (bill r) (plus (ticks 0) (e.limit r))).fits B.extractor at budget
  change (plus (bill r) (plus (fee r) (e.limit r))).fits B'.extractor
  apply fits_trans _ room
  simp only [Cost.fits, plus, ticks] at budget extra ⊢
  omega

end FlatAccess
