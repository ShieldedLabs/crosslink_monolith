module

public import FlatBitmap

/-!
# Optional authorisation contract for a varying signing record

The original fixed-record goal applies to a completed history. Allowing
new signing queries before the submission needs a stronger comparison
of experiments. Keep the ordered roster, vote, initial record and set of
compromised keys fixed. Record subsequent uses in their actual order and
compare their joint law with the public submission. The log belongs to
the security experiment. It is never an input to the certificate verifier.

An instantiation must justify an honest, complete log, including every
replica and the correct cutoff. Cost and projection equations alone cannot
certify this. Neither adaptive compromise nor a changing roster is modeled.
-/

@[expose] public section
namespace FlatContract
open FlatSpec
open scoped ENNReal

namespace SigningRecord
variable (r : SigningRecord)

/-- Append newly observed events to the existing history. -/
def appendUses (events : List SigningUse) : SigningRecord :=
  { r with uses := r.uses ++ events }

@[simp] theorem no_events : r.appendUses [] = r := by
  simp [appendUses]

theorem append_count (events : List SigningUse) (k : Octets 48) :
    SigningUse.count (r.appendUses events).uses k =
      SigningUse.count r.uses k + SigningUse.count events k :=
  SigningUse.aggregate ..

/-- This sufficient condition conservatively allows all queries in the
    run to use any one uncompromised key. Finer policies are possible. -/
def Reserved (queries : Nat) : Prop :=
  ∀ i, (r.members i).key ∉ r.compromised →
    SigningUse.count r.uses (r.members i).key + queries ≤ SigningUse.limit

theorem within_of_reserved {queries : Nat} (reserved : r.Reserved queries)
    {events : List SigningUse} (short : events.length ≤ queries) :
    (r.appendUses events).WithinBudget := by
  intro i clean
  change SigningUse.count (r.appendUses events).uses (r.members i).key ≤ SigningUse.limit
  rw [append_count]
  refine le_trans (Nat.add_le_add_left ?_ _) (reserved i clean)
  exact le_trans List.count_le_length (by simpa using short)

end SigningRecord

/-- Observed classical output and all new signing uses up to submission. -/
structure LoggedOutput where
  submission : Submission
  events : List SigningUse

/-- A joint execution also records the candidate opening. -/
structure LoggedJoint where
  value : Joint
  events : List SigningUse

def LoggedJoint.observe (x : LoggedJoint) : LoggedOutput :=
  ⟨x.value.publicOutput, x.events⟩

variable {m : Model} {S : System} {c : Config}

/-- Forgetting the log must give the original laws exactly. Each new
    event consumes a signing query. A refused query can leave no event.
    The joint cost includes all invocations used by the extractor. -/
structure SigningLog (E : Experiment m S c) where
  run : E.Program → E.Auxiliary → PMF LoggedOutput
  joint : E.Program → E.Extractor → E.Auxiliary → PMF LoggedJoint
  publicLaw : ∀ a z, (run a z).map LoggedOutput.submission = E.run a z
  jointLaw : ∀ a e z, (joint a e z).map LoggedJoint.value = E.joint a e z
  publicCost : ∀ a z, ∀ x ∈ (run a z).support,
    x.events.length ≤ (E.runCost a z).signingQueries
  jointCost : ∀ a e z, ∀ x ∈ (joint a e z).support,
    x.events.length ≤ (E.jointCost a e z).signingQueries

/-- Bound all events concerning the pair. Matching the two marginals
    separately would not fix their correlation. -/
def LogClose (real : PMF LoggedOutput) (extracted : PMF LoggedJoint) (loss : ℝ≥0∞) : Prop :=
  ∀ event : Set LoggedOutput,
    real.toOuterMeasure event ≤ extracted.toOuterMeasure (LoggedJoint.observe ⁻¹' event) + loss ∧
    extracted.toOuterMeasure (LoggedJoint.observe ⁻¹' event) ≤ real.toOuterMeasure event + loss

theorem LogClose.project {E : Experiment m S c} {L : SigningLog E} {a : E.Program}
    {e : E.Extractor} {z : E.Auxiliary} {loss : ℝ≥0∞}
    (h : LogClose (L.run a z) (L.joint a e z) loss) :
    Close (E.run a z) ((E.joint a e z).map Joint.publicOutput) loss := by
  intro event
  rw [← L.publicLaw a z, ← L.jointLaw a e z]
  simp only [PMF.toOuterMeasure_map_apply]
  exact h (LoggedOutput.submission ⁻¹' event)

theorem SigningLog.reserved {E : Experiment m S c} {B : Budget m} (L : SigningLog E)
    {r : SigningRecord} (coverage : r.Reserved B.adversary.signingQueries)
    {a : E.Program} {z : E.Auxiliary} (scope : InScope E B a z)
    {x : LoggedOutput} (ran : x ∈ (L.run a z).support) :
    (r.appendUses x.events).WithinBudget :=
  r.within_of_reserved coverage ((L.publicCost a z x ran).trans scope.2.2.2.2.1)

namespace LoggedOutput

variable (r : SigningRecord) (x : LoggedOutput)

/-- A lifetime overrun is a separate event. No endorsement guarantee
    is inferred from a signing key used outside the approved budget. -/
def Exhausted : Prop := ¬ (r.appendUses x.events).WithinBudget

def Bad (S : System) (c : Config) : Prop :=
  (r.appendUses x.events).BadDelivery S c x.submission

def Guarded (S : System) (c : Config) : Prop :=
  (r.appendUses x.events).WithinBudget ∧ x.Bad r S c

def MachineBad (run : Verifier) (c : Config) : Prop :=
  (r.appendUses x.events).BadExecution run c x.submission

theorem machine_iff {run : Verifier} (format : Format S) (correct : Refines S slice64 run) :
    x.MachineBad r run c ↔ x.Bad r S c :=
  (r.appendUses x.events).bad_iff format correct c _

end LoggedOutput

namespace LoggedJoint
variable (r : SigningRecord) (x : LoggedJoint) (S : System) (c : Config)

def RosterException : Prop :=
  ∃ mask, ((r.appendUses x.events).withBitmap mask).authority.RosterException S c x.value

def SignatureException : Prop :=
  (r.appendUses x.events).WithinBudget ∧
    ∃ mask, ((r.appendUses x.events).withBitmap mask).authority.SignatureException S c x.value

theorem account (E : Experiment m S c) (z : E.Auxiliary)
    (cap : r.BoundedCompromise) (bad : x.observe.Guarded r S c) :
    ExtractionFailure E .strict z x.value ∨ x.RosterException r S c ∨ x.SignatureException r S c := by
  obtain ⟨budget, mask, delivered, denied⟩ := bad
  let active := (r.appendUses x.events).withBitmap mask
  have wrong : active.authority.WrongVote S c x.value.publicOutput :=
    ⟨delivered, fun auth => denied (active.endorsed budget cap auth)⟩
  rcases active.authority.account E z x.value wrong with failed | root | unrecorded
  · exact Or.inl failed
  · exact Or.inr (Or.inl ⟨mask, root⟩)
  · exact Or.inr (Or.inr ⟨budget, mask, unrecorded⟩)

end LoggedJoint

/-- Optional extra goal if the experiment permits new signing requests.
    All claims concern the same extractor and its joint signing history.
    The history used in each event must come from that execution, not a
    choice made afterwards. The model must justify how it is generated. -/
structure LoggedAuthorisation (claim : Claim m S c) (log : SigningLog claim.experiment)
    (record : claim.experiment.Auxiliary → SigningRecord) (roster sig : ℝ≥0∞) : Prop where
  live : Live claim.experiment claim.budget
  nontrivial : claim.extraction + (roster + sig) + claim.distribution < 1
  extract : ∀ a, (∃ z, InScope claim.experiment claim.budget a z) →
    ∃ e, ∀ z, InScope claim.experiment claim.budget a z →
      (claim.experiment.jointCost a e z).fits claim.budget.extractor ∧
      LogClose (log.run a z) (log.joint a e z) claim.distribution ∧
      (claim.experiment.joint a e z).toOuterMeasure
        {x | ExtractionFailure claim.experiment .strict z x} ≤ claim.extraction ∧
      (log.joint a e z).toOuterMeasure {x | x.RosterException (record z) S c} ≤ roster ∧
      (log.joint a e z).toOuterMeasure {x | x.SignatureException (record z) S c} ≤ sig

namespace LoggedAuthorisation
variable {claim : Claim m S c} {log : SigningLog claim.experiment}
  {record : claim.experiment.Auxiliary → SigningRecord} {roster sig : ℝ≥0∞}
  (h : LoggedAuthorisation claim log record roster sig)
include h

/-- The stronger distribution premise recovers the ordinary knowledge goal. -/
theorem knowledge : KnowledgeSoundness claim.experiment claim.budget .strict
    claim.extraction claim.distribution := by
  have small : claim.extraction + claim.distribution < 1 :=
    lt_of_le_of_lt (add_le_add_left le_self_add _) h.nontrivial
  refine ⟨h.live, small, ?_⟩
  intro a active
  obtain ⟨e, works⟩ := h.extract a active
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨cost, close, knowledge, _⟩ := works z scope
  exact ⟨cost, close.project, knowledge⟩

/-- If the joint execution makes no signing queries we also recover the
    fixed-record goal. Only the joint signature exception uses the record
    in that goal. The initial lifetime allowance must hold. -/
theorem fixed
    (original : ∀ z, (record z).WithinBudget)
    (noCalls : claim.budget.extractor.signingQueries = 0) :
    BitmapAuthorisation claim record roster sig := by
  refine ⟨h.live, h.nontrivial, ?_⟩
  intro a active
  obtain ⟨e, works⟩ := h.extract a active
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨cost, close, knowledge, roots, signatures⟩ := works z scope
  have untouched : ∀ x ∈ (log.joint a e z).support, (record z).appendUses x.events = record z := by
    intro x ran
    have bound := (log.jointCost a e z x ran).trans cost.2.2.2.2.1
    rw [noCalls] at bound
    simp only [List.eq_nil_of_length_eq_zero (Nat.eq_zero_of_le_zero bound),
      SigningRecord.no_events]
  refine ⟨cost, close.project, knowledge, ?_, ?_⟩
  · rw [← log.jointLaw, PMF.toOuterMeasure_map_apply]
    refine le_trans ((log.joint a e z).toOuterMeasure_mono ?_) roots
    rintro x ⟨bad, ran⟩
    change x.RosterException (record z) S c
    rw [LoggedJoint.RosterException, untouched x ran]
    exact bad
  · rw [← log.jointLaw, PMF.toOuterMeasure_map_apply]
    refine le_trans ((log.joint a e z).toOuterMeasure_mono ?_) signatures
    rintro x ⟨bad, ran⟩
    change x.SignatureException (record z) S c
    rw [LoggedJoint.SignatureException, untouched x ran]
    exact ⟨original z, bad⟩

variable (a : claim.experiment.Program) (z : claim.experiment.Auxiliary)
    (scope : InScope claim.experiment claim.budget a z)
    (cap : (record z).BoundedCompromise)
include scope cap

/-- No independence of signing queries, statement or bitmap is assumed. -/
theorem guarded :
    (log.run a z).toOuterMeasure {x | x.Guarded (record z) S c} ≤
      claim.extraction + (roster + sig) + claim.distribution := by
  obtain ⟨e, works⟩ := h.extract a ⟨z, scope⟩
  obtain ⟨_, close, knowledge, roots, signatures⟩ := works z scope
  apply (close {x | x.Guarded (record z) S c}).1.trans
  apply add_le_add_left
  let miss := {x : LoggedJoint | ExtractionFailure claim.experiment .strict z x.value}
  let hashes := {x : LoggedJoint | x.RosterException (record z) S c}
  let outside := {x : LoggedJoint | x.SignatureException (record z) S c}
  let law := (log.joint a e z).toOuterMeasure
  rw [← log.jointLaw, PMF.toOuterMeasure_map_apply] at knowledge
  apply le_trans (law.mono (s₂ := miss ∪ (hashes ∪ outside)) ?_)
  · apply le_trans (MeasureTheory.measure_union_le (μ := law) miss (hashes ∪ outside))
    exact add_le_add knowledge ((MeasureTheory.measure_union_le (μ := law) hashes outside).trans
      (add_le_add roots signatures))
  · intro x bad
    exact x.account (record z) S c claim.experiment z cap bad

/-- Every actual history respects the lifetime allowance. The joint law
    can still contain over-budget histories, so the guard is kept inside
    the event while applying the distribution guarantee. -/
theorem endorsements
    (safe : ∀ x ∈ (log.run a z).support, ((record z).appendUses x.events).WithinBudget) :
    (log.run a z).toOuterMeasure {x | x.Bad (record z) S c} ≤
      claim.extraction + (roster + sig) + claim.distribution := by
  apply le_trans _ (h.guarded a z scope cap)
  apply PMF.toOuterMeasure_mono
  exact fun x ⟨bad, ran⟩ => ⟨safe x ran, bad⟩

/-- An alternative to deterministic control charges lifetime overruns to
    an additional error bound. The resulting sum must still be justified. -/
theorem with_overrun {overrun : ℝ≥0∞}
    (risk : (log.run a z).toOuterMeasure {x | x.Exhausted (record z)} ≤ overrun) :
    (log.run a z).toOuterMeasure {x | x.Bad (record z) S c} ≤
      claim.extraction + (roster + sig) + claim.distribution + overrun := by
  let failure := {x : LoggedOutput | x.Guarded (record z) S c}
  let excess := {x : LoggedOutput | x.Exhausted (record z)}
  let law := (log.run a z).toOuterMeasure
  apply le_trans (law.mono (s₂ := failure ∪ excess) ?_)
  · exact (MeasureTheory.measure_union_le (μ := law) failure excess).trans
      (add_le_add (h.guarded a z scope cap) risk)
  · intro x bad
    by_cases ok : ((record z).appendUses x.events).WithinBudget
    · exact Or.inl ⟨ok, bad⟩
    · exact Or.inr ok

theorem implementation {run : Verifier} (format : Format S) (correct : Refines S slice64 run)
    (safe : ∀ x ∈ (log.run a z).support, ((record z).appendUses x.events).WithinBudget) :
    (log.run a z).toOuterMeasure {x | x.MachineBad (record z) run c} ≤
      claim.extraction + (roster + sig) + claim.distribution := by
  simp only [LoggedOutput.machine_iff _ _ format correct]
  exact h.endorsements a z scope cap safe

/-- The original record plus a reservation for every signing query can
    discharge the safety premise without any independence hypothesis. -/
theorem reserved {run : Verifier} (format : Format S) (correct : Refines S slice64 run)
    (allocated : (record z).Reserved claim.budget.adversary.signingQueries) :
    (log.run a z).toOuterMeasure {x | x.MachineBad (record z) run c} ≤
      claim.extraction + (roster + sig) + claim.distribution :=
  h.implementation a z scope cap format correct
    (fun _ ran => log.reserved allocated scope ran)

end LoggedAuthorisation

end FlatContract
