module

public import FlatProtocol

/-!
# M3-08. Public inputs and an in-scope relay

Consequences of the existing M2 definitions, under explicit coverage hypotheses.
Acceptance uses a fixed configuration and hash functions. All quantifiers over
auxiliary inputs are outside the probability measure. A prior submission can
therefore be fixed before the random choices of the relay. This need not be the
case in a different experiment that samples fresh oracle state.

Nothing here provides a cryptographic extractor or assumes that a relay has
the private witness. Recursion is excluded.
-/

@[expose] public section
namespace FlatRelay
open FlatSpec FlatContract
open scoped ENNReal

/-- An extractor can report failure. An alleged witness is a raw batch in
    the existing independently checked representation, never a proof trace. -/
abbrev Reply := Option Bytes

def readReply (st : Bytes) (reply : Reply) : Option Opening := do
  let bytes ← reply
  let pair ← Disclosed.decode st bytes
  return ⟨pair.1, pair.2⟩

def ValidReply (st : Bytes) (reply : Reply) : Prop :=
  ∃ bytes, reply = some bytes ∧ Disclosed.check st bytes = true

/-- The success criterion on bytes is exactly M2's application opening. -/
theorem read_iff (st : Bytes) (reply : Reply) :
    Opens st (readReply st reply) ↔ ValidReply st reply := by
  cases reply with
  | none => simp [readReply, Opens, ValidReply]
  | some bs =>
    cases h : Disclosed.decode st bs with
    | none => simp [readReply, Opens, ValidReply, Disclosed.check, h]
    | some pair =>
      rcases pair with ⟨s, w⟩
      have stEq := ((Disclosed.decode_exact s st bs w).mp h).1
      subst st
      simp [readReply, Opens, ValidReply, Disclosed.check, h, checkWitness_iff]

/-- Output must describe the same canonical statement, even if another
    witness happens to open it too. This does not assume unique signatures. -/
theorem reply_size {s : Statement} {reply : Reply} (ok : ValidReply s.encode reply) :
    ∃ bytes, reply = some bytes ∧
      bytes.length = 214 + 61 * s.seats.val + 6664 * s.signers.card ∧
      bytes.length ≤ 6886614 := by
  obtain ⟨bytes, rfl, h⟩ := ok
  obtain ⟨t, w, same, rfl, valid⟩ := (Disclosed.check_iff ..).mp h
  obtain rfl := Statement.encode_injective same
  exact ⟨_, rfl, Disclosed.batch_length _ _ valid, Disclosed.batch_max _ _ valid⟩

/-- Full-sized output here is the agreed disclosed batch encoding, including
    keys, stakes and lengths. It is neither a proof size nor a RAM bound. -/
theorem full_reply {s : Statement} {reply : Reply} (n : s.seats.val = 1024)
    (k : s.signers.card = 1024) (ok : ValidReply s.encode reply) :
    ∃ bytes, reply = some bytes ∧ bytes.length = 6886614 := by
  obtain ⟨b, eq, len, _⟩ := reply_size ok
  exact ⟨b, eq, by rw [len, k, n]⟩

variable {m : Model} {S : System} {c : Config} {E : Experiment m S c}
  {B : Budget m} {ε δ : ℝ≥0∞}

/-- A submission that some in-scope invocation always forwards verbatim.
    This definition makes no claim about other programs or inputs. -/
def CanForward (E : Experiment m S c) (B : Budget m) (x : Submission) : Prop :=
  ∃ a z, InScope E B a z ∧ ∀ y ∈ (E.run a z).support, y = x

/-- The no-error conclusion is local to precisely the supplied coverage. -/
theorem forwarded_true (sound : ComputationalSoundness E B ε) {x : Submission}
    (fixed : CanForward E B x) (ok : Accepts S c x.request) :
    TrueBytes x.request.statement := by
  obtain ⟨a, z, scope, send⟩ := fixed
  by_contra bad
  have all : (E.run a z).toOuterMeasure {y | FalseAcceptance S c y} = 1 := by
    apply (PMF.toOuterMeasure_apply_eq_one_iff ..).mpr
    intro y hy
    rw [send y hy]
    exact ⟨ok, bad⟩
  exact (not_lt_of_ge (all ▸ sound.2.2 a z scope : 1 ≤ ε)) sound.2.1

theorem forwarded_binding (bound : StatementBinding E B ε) {x : Submission}
    (fixed : CanForward E B x) (ok : Accepts S c x.request)
    (other : Accepts S c ⟨x.alternative, x.request.proof⟩) :
    x.request.statement = x.alternative := by
  obtain ⟨a, z, scope, send⟩ := fixed
  by_contra bad
  have all : (E.run a z).toOuterMeasure {y | Rebinding S c y} = 1 := by
    apply (PMF.toOuterMeasure_apply_eq_one_iff ..).mpr
    intro y hy
    rw [send y hy]
    exact ⟨bad, ok, other⟩
  exact (not_lt_of_ge (all ▸ bound.2.2 a z scope : 1 ≤ ε)) bound.2.1

/-- Shape admissible as prior data in the broadest reading. No requirement
    of actual issuance, validity, or acceptance is imposed here. -/
def FitsPrior (r : Request) : Prop :=
  r.statement.length = 238 ∧ r.proof.length ≤ 1048576

theorem prior_size (fmt : Format S) {r : Request} (ok : Accepts S c r) :
    FitsPrior r :=
  ⟨ok.2.1, ok.2.2.1.trans (fmt.bounded c ok.1).2⟩

/-- Two distinct assumptions. Being able to forward one prior pair says
    nothing about the cost of providing an alternative statement. -/
def CoversPairs (E : Experiment m S c) (B : Budget m) : Prop :=
  ∀ r, FitsPrior r → CanForward E B ⟨r, []⟩

def CoversAlternatives (E : Experiment m S c) (B : Budget m) : Prop :=
  ∀ r alt, FitsPrior r → alt.length = 238 → CanForward E B ⟨r, alt⟩

def AllTrue (S : System) (c : Config) : Prop :=
  ∀ r, Accepts S c r → TrueBytes r.statement

def UniqueStatement (S : System) (c : Config) : Prop :=
  ∀ r alt, Accepts S c r → Accepts S c ⟨alt, r.proof⟩ → r.statement = alt

private def blank : Request := ⟨List.replicate 238 0, []⟩

private theorem fits_blank : FitsPrior blank := ⟨List.length_replicate .., Nat.zero_le _⟩

/-- Charging for arbitrary fixed prior bytes can make this much stronger
    than a probability bound averaged over independently sampled inputs.
    The conclusion requires both the fixed M2 acceptance rule and coverage. -/
theorem soundness_iff (fmt : Format S) (covered : CoversPairs E B) (lt : ε < 1) :
    ComputationalSoundness E B ε ↔ AllTrue S c := by
  constructor
  · intro h r ok
    exact forwarded_true h (covered r (prior_size fmt ok)) ok
  · intro truth
    obtain ⟨a, z, hz, _⟩ := covered blank fits_blank
    refine ⟨⟨a, z, hz⟩, lt, ?_⟩
    intro a z _
    have empty : {y | FalseAcceptance S c y} = (∅ : Set Submission) := by
      apply Set.eq_empty_of_forall_notMem
      intro y bad
      exact bad.2 (truth y.request bad.1)
    rw [empty, MeasureTheory.measure_empty]
    exact zero_le

/-- This is a property of the *statement bytes*, additional to the
    configuration uniqueness already supplied by the M2 contract. -/
theorem binding_iff (fmt : Format S) (covered : CoversAlternatives E B) (lt : ε < 1) :
    StatementBinding E B ε ↔ UniqueStatement S c := by
  constructor
  · intro h r alt ok other
    exact forwarded_binding h (covered r alt (prior_size fmt ok) other.2.1) ok other
  · intro unique
    obtain ⟨a, z, hz, _⟩ := covered blank blank.statement fits_blank fits_blank.1
    refine ⟨⟨a, z, hz⟩, lt, ?_⟩
    intro a z _
    have empty : {y | Rebinding S c y} = (∅ : Set Submission) := by
      apply Set.eq_empty_of_forall_notMem
      intro y bad
      exact bad.1 (unique _ _ bad.2.1 bad.2.2)
    rw [empty, MeasureTheory.measure_empty]
    exact zero_le

/-- With unrestricted prior pairs the truth obligation is already
    implied by the base soundness requirement, even for the weaker rule.
    An exception for issued copies cannot remove this consequence. -/
theorem knowledge_true {rule : ReplayRule} (fmt : Format S) (covered : CoversPairs E B)
    (h : KnowledgeSoundness E B rule ε δ) : AllTrue S c :=
  (soundness_iff fmt covered h.2.1).mp h.sound

/-- At the concrete v4 profile, a successful extraction must be able to
    account for a batch that passes the independent raw-witness checker. -/
theorem v4_truth {cl : Claim m FlatProtocol.candidate FlatProtocol.cfg}
    (h : Secure cl) (covered : CoversPairs cl.experiment cl.budget) :
    ∀ r, Accepts FlatProtocol.candidate FlatProtocol.cfg r →
      ∃ bytes, Disclosed.check r.statement bytes = true := by
  intro r ok
  exact (Disclosed.exists_iff _).mpr
    (knowledge_true FlatProtocol.candidate_format covered h.knowledge r ok)

end FlatRelay
