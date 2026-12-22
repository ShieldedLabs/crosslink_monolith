module

public import FlatLog

/-!
# From BLINCS messages to vote endorsements

BLINCS verifies a signature on a 32-byte message. A caller interested in
a particular precommit must account for the conversion from a vote to
that message and for other uses of the same enrolled key. Extend the
history of the experiment with actual message bytes. The proof here only
decomposes the obligations. None of their probabilities is postulated.

The history is evidence about how signing was performed. It is external
to both the verifier and the public certificate. Its authenticity, key
enrolment, completeness and cutoff all remain assumptions to justify.
-/

@[expose] public section
namespace FlatContract
open FlatSpec
open scoped ENNReal

inductive SigningAction where
  | vote (key : Octets 48) (value : Vote)
  | other (key : Octets 48) (message : Bytes)

def SigningAction.erase : SigningAction → SigningUse
  | .vote k v => SigningUse.endorsements k v
  | .other k _ => ⟨k, none⟩

/-- The actual bytes passed to the signing operation, before BLINCS'
    internal message hashing. Other applications may use different lengths. -/
def SigningAction.payload : SigningAction → Bytes
  | .vote k v => (v.message k).val
  | .other _ message => message

structure MessageRecord where
  record : SigningRecord
  initial : List SigningAction
  history : initial.map SigningAction.erase = record.uses

structure MessageOutput where
  submission : Submission
  events : List SigningAction

structure MessageJoint where
  value : Joint
  events : List SigningAction

def MessageJoint.observe (x : MessageJoint) : MessageOutput :=
  ⟨x.value.publicOutput, x.events⟩

def MessageOutput.erase (x : MessageOutput) : LoggedOutput :=
  ⟨x.submission, x.events.map SigningAction.erase⟩

def MessageJoint.erase (x : MessageJoint) : LoggedJoint :=
  ⟨x.value, x.events.map SigningAction.erase⟩

variable {m : Model} {S : System} {c : Config}

/-- All signatures up to submission, including any signing queries made
    during the joint run. Each new event must consume a query. -/
structure MessageLog (E : Experiment m S c) where
  run : E.Program → E.Auxiliary → PMF MessageOutput
  joint : E.Program → E.Extractor → E.Auxiliary → PMF MessageJoint
  publicLaw : ∀ a z, (run a z).map MessageOutput.submission = E.run a z
  jointLaw : ∀ a e z, (joint a e z).map MessageJoint.value = E.joint a e z
  publicCost : ∀ a z, ∀ x ∈ (run a z).support,
    x.events.length ≤ (E.runCost a z).signingQueries
  jointCost : ∀ a e z, ∀ x ∈ (joint a e z).support,
    x.events.length ≤ (E.jointCost a e z).signingQueries

noncomputable def MessageLog.erase {E : Experiment m S c} (L : MessageLog E) : SigningLog E where
  run a z := (L.run a z).map MessageOutput.erase
  joint a e z := (L.joint a e z).map MessageJoint.erase
  publicLaw a z := by rw [PMF.map_comp]; exact L.publicLaw a z
  jointLaw a e z := by rw [PMF.map_comp]; exact L.jointLaw a e z
  publicCost a z y h := by
    obtain ⟨x, ran, rfl⟩ := (PMF.mem_support_map_iff ..).mp h
    simpa only [MessageOutput.erase, List.length_map] using L.publicCost a z x ran
  jointCost a e z y h := by
    obtain ⟨x, ran, rfl⟩ := (PMF.mem_support_map_iff ..).mp h
    simpa only [MessageJoint.erase, List.length_map] using L.jointCost a e z x ran

def MessageClose (real : PMF MessageOutput) (extracted : PMF MessageJoint) (loss : ℝ≥0∞) : Prop :=
  ∀ event : Set MessageOutput,
    real.toOuterMeasure event ≤ extracted.toOuterMeasure (MessageJoint.observe ⁻¹' event) + loss ∧
    extracted.toOuterMeasure (MessageJoint.observe ⁻¹' event) ≤ real.toOuterMeasure event + loss

theorem MessageClose.project {E : Experiment m S c} {L : MessageLog E} {a : E.Program}
    {e : E.Extractor} {z : E.Auxiliary} {loss : ℝ≥0∞}
    (h : MessageClose (L.run a z) (L.joint a e z) loss) :
    LogClose (L.erase.run a z) (L.erase.joint a e z) loss := by
  intro event
  simp only [MessageLog.erase, PMF.toOuterMeasure_map_apply]
  exact h (MessageOutput.erase ⁻¹' event)

theorem SigningRecord.denied_iff (h : SigningRecord) (i : Fin h.expected.seats.val) :
    i ∉ h.authority.allowed ↔ (h.members i).key ∉ h.compromised ∧
      SigningUse.endorsements (h.members i).key h.expected.vote ∉ h.uses := by
  change ¬ (i ∈ Finset.univ.filter _) ↔ _
  rw [Finset.mem_filter, and_iff_right (Finset.mem_univ _), not_or]

namespace MessageJoint

variable (r : MessageRecord) (x : MessageJoint)

def history := r.initial ++ x.events

theorem preserve : (x.history r).map SigningAction.erase =
    (r.record.appendUses x.erase.events).uses := by
  rw [history, List.map_append, r.history]
  rfl

variable (S : System) (c : Config)

/-- The same returned signature, for the submitted bitmap, under an
    uncompromised key without a recorded endorsement of the target vote. -/
def Missing (k : Octets 48) : Prop :=
  let h := r.record.appendUses x.erase.events
  h.WithinBudget ∧ ∃ mask,
    let C := (h.withBitmap mask).authority
    C.Delivered S c x.value.publicOutput ∧
    ∃ w, C.Returned x.value w ∧ w.roster = C.members ∧
      ∃ i ∈ C.expected.signers, (C.members i).key = k ∧ k ∉ h.compromised ∧
        SigningUse.endorsements k h.expected.vote ∉ h.uses ∧
        ∃ σ, w.signatureAt i = some σ ∧ Signed h.expected.vote k σ

theorem missing_iff :
    x.erase.SignatureException r.record S c ↔ ∃ k, x.Missing r S c k := by
  constructor
  · rintro ⟨budget, mask, delivered, w, hit, roster, i, marked, missing, sig⟩
    have missing := ((r.record.appendUses x.erase.events).withBitmap mask).denied_iff i |>.mp missing
    exact ⟨(r.record.members i).key, budget, mask, delivered, w, hit, roster, i, marked,
      rfl, missing.1, missing.2, sig⟩
  · rintro ⟨k, budget, mask, delivered, w, hit, roster, i, marked, rfl, key, absent, sig⟩
    refine ⟨budget, mask, delivered, w, hit, roster, i, marked, ?_, sig⟩
    exact (SigningRecord.denied_iff ..).mpr ⟨key, absent⟩


theorem no_vote {k : Octets 48} (bad : x.Missing r S c k) :
    SigningAction.vote k r.record.expected.vote ∉ x.history r := by
  obtain ⟨_, _, _, _, _, _, _, _, _, _, absent, _⟩ := bad
  intro prior
  have hit := List.mem_map_of_mem (f := SigningAction.erase) prior
  rw [preserve] at hit
  exact absent hit

/-- The returned signature verifies under the enrolled key and the exact
    message. No earlier signing operation under that key had this input. -/
def Fresh : Prop :=
  ∃ k, x.Missing r S c k ∧ ¬ ∃ u ∈ x.history r, u.erase.key = k ∧
    u.payload = (r.record.expected.vote.message k).val

/-- A non-vote consumer of this key has already requested the target bytes. -/
def OtherUse : Prop :=
  ∃ k, x.Missing r S c k ∧
    SigningAction.other k (r.record.expected.vote.message k).val ∈ x.history r

/-- A different vote signed under this same key had the same identity. -/
def SameIdentity : Prop :=
  ∃ k, x.Missing r S c k ∧ ∃ v, SigningAction.vote k v ∈ x.history r ∧
    v ≠ r.record.expected.vote ∧ v.identity = r.record.expected.vote.identity

/-- Two distinct identities gave the same BLINCS input for this key. -/
def SameMessage : Prop :=
  ∃ k, x.Missing r S c k ∧ ∃ v, SigningAction.vote k v ∈ x.history r ∧
    v.identity ≠ r.record.expected.vote.identity ∧
    v.message k = r.record.expected.vote.message k

/-- The union is exact. No independence, global hash injectivity or
    substitute signature is used. The events can overlap across keys. -/
theorem cases_iff :
    x.erase.SignatureException r.record S c ↔ x.Fresh r S c ∨ x.OtherUse r S c ∨
      x.SameIdentity r S c ∨ x.SameMessage r S c := by
  rw [missing_iff]
  constructor
  · rintro ⟨k, bad⟩
    by_cases prior : ∃ u ∈ x.history r, u.erase.key = k ∧
        u.payload = (r.record.expected.vote.message k).val
    · obtain ⟨u, use, key, same⟩ := prior
      right
      cases u with
      | other k' bytes =>
        change k' = k at key
        change bytes = _ at same
        subst k' bytes
        exact Or.inl ⟨k, bad, use⟩
      | vote k' v =>
        change k' = k at key
        subst k'
        change (v.message k).val = _ at same
        right
        by_cases eq : v.identity = r.record.expected.vote.identity
        · refine Or.inl ⟨k, bad, v, use, ?_, eq⟩
          intro votes
          exact x.no_vote r S c bad (votes ▸ use)
        · exact Or.inr ⟨k, bad, v, use, eq, Subtype.ext same⟩
    · exact Or.inl ⟨k, bad, prior⟩
  · rintro (⟨k, bad, _⟩ | ⟨k, bad, _⟩ | ⟨k, bad, _⟩ | ⟨k, bad, _⟩) <;> exact ⟨k, bad⟩


/-- A sufficient policy for excluding the non-vote term. This only
    constrains the history of the uncompromised roster keys. -/
def Separated : Prop :=
  ∀ i, (r.record.members i).key ∉ r.record.compromised →
    ∀ bs, SigningAction.other (r.record.members i).key bs ∈ x.history r → bs.length ≠ 32

theorem no_other (policy : x.Separated r) : ¬ x.OtherUse r S c := by
  rintro ⟨k, ⟨_, _, _, _, _, _, i, _, rfl, safe, _⟩, old⟩
  exact policy i safe _ old (r.record.expected.vote.message _).property

end MessageJoint

/-- These are simultaneous bounds on events for the submitted certificate.
    No per-member or per-mask bound is substituted here. -/
structure MessageErrors where
  fresh : ℝ≥0∞
  other : ℝ≥0∞
  identity : ℝ≥0∞
  message : ℝ≥0∞

def MessageErrors.total (b : MessageErrors) : ℝ≥0∞ :=
  b.fresh + (b.other + (b.identity + b.message))

namespace MessageJoint
variable (r : MessageRecord) (S : System) (c : Config) (law : PMF MessageJoint)

def Bounded (b : MessageErrors) : Prop :=
  law.toOuterMeasure {x | x.Fresh r S c} ≤ b.fresh ∧
  law.toOuterMeasure {x | x.OtherUse r S c} ≤ b.other ∧
  law.toOuterMeasure {x | x.SameIdentity r S c} ≤ b.identity ∧
  law.toOuterMeasure {x | x.SameMessage r S c} ≤ b.message

/-- In particular the other-use term can be zero under an explicit
    policy for the entire *joint* history, including previous uses. -/
theorem separated (policy : ∀ x ∈ law.support, x.Separated r) :
    law.toOuterMeasure {x | x.OtherUse r S c} ≤ 0 := by
  have empty : law.toOuterMeasure ∅ = 0 := law.toOuterMeasure.empty
  rw [← empty]
  apply PMF.toOuterMeasure_mono
  exact fun x ⟨bad, ran⟩ => (x.no_other r S c (policy x ran) bad).elim

theorem combine {b : MessageErrors} (bounds : Bounded r S c law b) :
    (law.map erase).toOuterMeasure {x | x.SignatureException r.record S c} ≤ b.total := by
  rw [PMF.toOuterMeasure_map_apply]
  obtain ⟨f, o, i, m⟩ := bounds
  let a := {x : MessageJoint | x.Fresh r S c}
  let d := {x : MessageJoint | x.OtherUse r S c}
  let u := {x : MessageJoint | x.SameIdentity r S c}
  let v := {x : MessageJoint | x.SameMessage r S c}
  let μ := law.toOuterMeasure
  apply le_trans (μ.mono (s₂ := a ∪ (d ∪ (u ∪ v))) ?_)
  · apply le_trans (MeasureTheory.measure_union_le (μ := μ) a (d ∪ (u ∪ v)))
    exact add_le_add f ((MeasureTheory.measure_union_le (μ := μ) d (u ∪ v)).trans
      (add_le_add o ((MeasureTheory.measure_union_le (μ := μ) u v).trans (add_le_add i m))))
  · intro x bad
    exact (x.cases_iff r S c).mp bad

end MessageJoint

/-- Open goals for a reduction at the actual BLINCS interface. The
    model must justify all four bounds with the *same* extractor,
    auxiliary input and joint law used for the roster and knowledge
    guarantees. This does not instantiate a cryptographic reduction. -/
structure MessageAuthorisation (claim : Claim m S c) (log : MessageLog claim.experiment)
    (record : claim.experiment.Auxiliary → MessageRecord) (roster : ℝ≥0∞)
    (errors : MessageErrors) : Prop where
  live : Live claim.experiment claim.budget
  nontrivial : claim.extraction + (roster + errors.total) + claim.distribution < 1
  extract : ∀ a, (∃ z, InScope claim.experiment claim.budget a z) →
    ∃ e, ∀ z, InScope claim.experiment claim.budget a z →
      (claim.experiment.jointCost a e z).fits claim.budget.extractor ∧
      MessageClose (log.run a z) (log.joint a e z) claim.distribution ∧
      (claim.experiment.joint a e z).toOuterMeasure
        {x | ExtractionFailure claim.experiment .strict z x} ≤ claim.extraction ∧
      (log.joint a e z).toOuterMeasure
        {x | x.erase.RosterException (record z).record S c} ≤ roster ∧
      MessageJoint.Bounded (record z) S c (log.joint a e z) errors

namespace MessageAuthorisation
variable {claim : Claim m S c} {log : MessageLog claim.experiment}
  {record : claim.experiment.Auxiliary → MessageRecord} {roster : ℝ≥0∞}
  {errors : MessageErrors} (h : MessageAuthorisation claim log record roster errors)
include h

theorem logged : LoggedAuthorisation claim log.erase (fun z => (record z).record)
    roster errors.total := by
  refine ⟨h.live, h.nontrivial, ?_⟩
  intro a active
  obtain ⟨e, works⟩ := h.extract a active
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨cost, close, knowledge, roots, signatures⟩ := works z scope
  refine ⟨cost, close.project, knowledge, ?_, MessageJoint.combine _ _ _ _ signatures⟩
  simp only [MessageLog.erase, PMF.toOuterMeasure_map_apply]
  exact roots

theorem reserved {run : Verifier} (format : Format S) (correct : Refines S slice64 run)
    (a : claim.experiment.Program) (z : claim.experiment.Auxiliary)
    (scope : InScope claim.experiment claim.budget a z) (cap : (record z).record.BoundedCompromise)
    (allocated : (record z).record.Reserved claim.budget.adversary.signingQueries) :
    (log.run a z).toOuterMeasure {x | x.erase.MachineBad (record z).record run c} ≤
      claim.extraction + (roster + errors.total) + claim.distribution := by
  have out := h.logged.reserved a z scope cap format correct allocated
  simp only [MessageLog.erase, PMF.toOuterMeasure_map_apply] at out
  exact out

end MessageAuthorisation
end FlatContract
