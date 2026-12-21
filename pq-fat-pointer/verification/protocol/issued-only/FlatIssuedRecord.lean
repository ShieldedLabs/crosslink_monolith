module

public import FlatIssuedGoals
public import FlatComparison

/-!
# M3-08. Authorisation of a forwarded certificate

An honest prover checks signatures. That alone establishes neither that
the roster is the chain's roster nor that those keys have a recorded
signing action. Preserve both obligations on the original service input.
There is no extractor call, extra validator input or consensus rule here.
-/

@[expose] public section
namespace FlatIssued
open FlatSpec FlatContract FlatOrigin
open scoped ENNReal

variable {m : Model} {S : System} {c : Config} {E : Experiment m S c}
  {lean rust : Verifier} {observed : Config → Request → Resources} {scratch steps : Nat}

namespace Setup
variable (p : Setup E)

/-- A proof-only fact about the actual input to an earlier call. The
    existential witness is neither the relay's output nor an algorithm. -/
def Used (z : E.Auxiliary) (q : Request) (s : Statement) (w : Witness s) : Prop :=
  ∃ i es b, (es, z) ∈ (p.draw i).support ∧
    Event.call .managed b (some q) ∈ es ∧ b.opening = some ⟨s, w⟩

theorem used (h : p.Faithful) {z : E.Auxiliary} {q : Request} {s : Statement}
    (prior : Prior E .issuedOnly z q) (st : q.statement = s.encode) :
    ∃ w, p.Used z q s w ∧ ValidFatPointer s w := by
  obtain ⟨i, es, ran⟩ := h.covers z
  obtain ⟨_, b, t, w, mem, bytes, raw, valid, same, _⟩ := p.origin h i ran prior
  have eq : t = s := Statement.encode_injective (bytes.symm.trans (same.symm.trans st))
  subst t
  exact ⟨w, ⟨i, es, b, ran, mem, (opening_iff ..).mpr ⟨bytes, raw, valid⟩⟩, valid⟩

/-- A credited public pair with a matching caller statement was issued
    with a different ordered roster, despite the common commitment. -/
def EarlierRoster (z : E.Auxiliary) (r : MessageRecord) (q : Request) : Prop :=
  Prior E .issuedOnly z q ∧ ∃ mask,
    let base := r.record.withBitmap mask
    q.statement = base.expected.encode ∧ ∃ w,
      p.Used z q base.expected w ∧ ValidFatPointer base.expected w ∧
      rosterDigest w.roster = rosterDigest base.members ∧ w.roster ≠ base.members

/-- The original input had an actual valid selected signature under an
    uncompromised key without an exact vote event by the prelude cutoff.
    No later use of that key can excuse this event. -/
def EarlierSignature (z : E.Auxiliary) (r : MessageRecord) (q : Request) : Prop :=
  Prior E .issuedOnly z q ∧ ∃ mask,
    let base := r.record.withBitmap mask
    q.statement = base.expected.encode ∧ ∃ w,
      p.Used z q base.expected w ∧ ValidFatPointer base.expected w ∧ w.roster = base.members ∧
      ∃ j ∈ base.expected.signers,
        let k := (base.members j).key
        k ∉ base.compromised ∧ SigningAction.vote k base.expected.vote ∉ r.initial ∧
        ∃ σ, w.signatureAt j = some σ ∧ Signed base.expected.vote k σ

/-- Literal roster equality and the actual earlier vote actions suffice.
    The usage limit includes all subsequent queries up to submission. -/
theorem preserve {r : MessageRecord} {x : MessageOutput} {mask : Octets 128}
    (st : x.submission.request.statement = (r.record.withBitmap mask).expected.encode)
    (admitted : Admissible (r.record.withBitmap mask).expected r.record.members)
    (signed : ∀ j ∈ (r.record.withBitmap mask).expected.signers,
      (r.record.members j).key ∉ r.record.compromised →
      SigningAction.vote (r.record.members j).key r.record.expected.vote ∈ r.initial)
    (cap : r.record.BoundedCompromise) (safe : x.Safe r) :
    x.Attested r := by
  let active := (r.record.appendUses x.erase.events).withBitmap mask
  have auth : active.authority.Authorised := by
    refine ⟨admitted, ?_⟩
    intro j selected
    by_cases compromised : (r.record.members j).key ∈ r.record.compromised
    · exact Finset.mem_filter.mpr ⟨Finset.mem_univ _, Or.inl compromised⟩
    · have before := List.mem_map_of_mem (f := SigningAction.erase)
        (signed j selected compromised)
      rw [r.history] at before
      exact Finset.mem_filter.mpr ⟨Finset.mem_univ _, Or.inr (List.mem_append_left _ before)⟩
  refine ⟨mask, st, safe, active.endorsed safe cap auth, ?_⟩
  intro j marked
  obtain ⟨selected, clean⟩ := Finset.mem_sdiff.mp marked
  exact List.mem_append_left _ (signed j selected
    (fun hit => clean (Finset.mem_filter.mpr ⟨Finset.mem_univ _, hit⟩)))

/-- On a prior copy, both implementations still have to accept the exact
    caller-pinned statement. Attribute the selected votes or identify
    the specific earlier roster or signing obligation. -/
theorem account (h : p.Faithful) (format : Format S)
    (correct : VerifierGoals S lean rust observed scratch steps)
    {z : E.Auxiliary} {r : MessageRecord} {x : MessageOutput}
    (prior : Prior E .issuedOnly z x.submission.request)
    (cap : r.record.BoundedCompromise) (accepted : x.AtCaller r lean rust c)
    (safe : x.Safe r) :
    Execution.Accepted lean c x.submission.request ∧
    Execution.Accepted rust c x.submission.request ∧
    (x.Attested r ∨ p.EarlierRoster z r x.submission.request ∨
      p.EarlierSignature z r x.submission.request) := by
  obtain ⟨⟨s, pinned⟩, answer⟩ := accepted
  have ok : Accepts S c x.submission.request := by
    rcases answer with left | right
    · exact (Execution.accepted_iff format (correct.reference slice64) ..).mp left
    · exact (Execution.accepted_iff format correct.portable ..).mp right
  refine ⟨(Execution.accepted_iff format (correct.reference slice64) ..).mpr ok,
    (Execution.accepted_iff format correct.portable ..).mpr ok, ?_⟩
  obtain ⟨mask, delivered, _⟩ :=
    (Caller.bitmap_iff r.record (S := S) (c := c) x.submission).mp ⟨s, pinned, ok⟩
  let base := r.record.withBitmap mask
  have st : x.submission.request.statement = base.expected.encode := delivered.1
  obtain ⟨w, input, valid⟩ := p.used h prior st
  by_cases same : w.roster = base.members
  · by_cases signs : ∀ j ∈ base.expected.signers, (base.members j).key ∉ base.compromised →
        SigningAction.vote (base.members j).key base.expected.vote ∈ r.initial
    · have adm := valid.admission
      rw [same] at adm
      exact Or.inl (preserve st adm signs cap safe)
    · push Not at signs
      obtain ⟨j, selected, clean, missing⟩ := signs
      have signed := valid.signed j selected
      rw [same] at signed
      exact Or.inr (Or.inr ⟨prior, mask, st, w, input, valid, same, j, selected, clean,
        missing, signed⟩)
  · exact Or.inr (Or.inl ⟨prior, mask, st, w, input, valid,
      valid.commitment.trans base.root.symm, same⟩)

end Setup
end FlatIssued
