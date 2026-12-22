module

public import FlatContract

/-!
# Proposed single-certificate security experiments

A PMF here describes the classical outputs *after* an experiment, including
after measuring a quantum computation. The type `Experiment` is an interface.
A sound instantiation must justify which programs, auxiliary inputs, hash
access, signing and proving queries and extraction operations are possible.
No concrete classical or quantum adversary semantics are postulated as axioms.
The public application uses the concrete BLAKE3 functions of `FlatSpec`.
-/

@[expose] public section
namespace FlatContract
open FlatSpec
open scoped ENNReal

inductive Model where
  | classical
  | quantum
deriving DecidableEq

/-- Worst-case resources for one complete experiment, including preprocessing
    and advice. Count classical and coherent access separately. These are
    explicit inputs to the proposed claims, with no assigned numerical level. -/
structure Cost where
  steps : Nat
  storageBits : Nat
  adviceBits : Nat
  hashQueries : Nat
  signingQueries : Nat
  provingQueries : Nat
  gates : Nat
  qubits : Nat
  coherentHashQueries : Nat

def Cost.fits (used cap : Cost) : Prop :=
  used.steps ≤ cap.steps ∧ used.storageBits ≤ cap.storageBits ∧
  used.adviceBits ≤ cap.adviceBits ∧ used.hashQueries ≤ cap.hashQueries ∧
  used.signingQueries ≤ cap.signingQueries ∧ used.provingQueries ≤ cap.provingQueries ∧
  used.gates ≤ cap.gates ∧ used.qubits ≤ cap.qubits ∧
  used.coherentHashQueries ≤ cap.coherentHashQueries

/-- Only hash evaluations may receive coherent queries in the quantum
    model. The signing and proving interfaces exchange classical bytes.
    Any ideal-oracle argument needs a separately justified bridge to the
    concrete application hash. -/
def Cost.supports (m : Model) (cap : Cost) : Prop :=
  match m with
  | .classical => cap.gates = 0 ∧ cap.qubits = 0 ∧ cap.coherentHashQueries = 0
  | .quantum => 0 < cap.gates ∧ 0 < cap.qubits ∧ 0 < cap.coherentHashQueries

/-- The extractor receives its own resource ceiling, including any invocations
    of the original program. The public attack must be able to submit at
    least one attempt in the supplied experiment. -/
structure Budget (m : Model) where
  adversary : Cost
  extractor : Cost
  attacks : Cost.supports m adversary
  extracts : Cost.supports m extractor

theorem classical_cost {used cap : Cost} (fits : used.fits cap)
    (ok : Cost.supports .classical cap) :
    used.gates = 0 ∧ used.qubits = 0 ∧ used.coherentHashQueries = 0 := by
  unfold Cost.fits at fits
  change cap.gates = 0 ∧ cap.qubits = 0 ∧ cap.coherentHashQueries = 0 at ok
  omega

/-- The adversary chooses the statement and certificate. A second statement
    permits a separate test of binding to the same proof bytes. -/
structure Submission where
  request : Request
  alternative : Bytes

/-- The extractor must produce the ordered roster and each raw signature
    for the submitted public bytes. A trace or signing key is not the output. -/
structure Opening where
  statement : Statement
  witness : Witness statement

structure Joint where
  publicOutput : Submission
  opening : Option Opening

def Opens (st : Bytes) (o : Option Opening) : Prop :=
  ∃ x, o = some x ∧ st = x.statement.encode ∧ ValidFatPointer x.statement x.witness

theorem Opens.trueBytes {st : Bytes} {o : Option Opening} (h : Opens st o) :
    TrueBytes st := by
  obtain ⟨x, _, e, ok⟩ := h
  exact ⟨x.statement, e, x.witness, ok⟩

theorem trueBytes_iff (st : Bytes) : TrueBytes st ↔ ∃ o, Opens st o := by
  constructor
  · rintro ⟨s, e, w, ok⟩
    exact ⟨some ⟨s, w⟩, ⟨s, w⟩, rfl, e, ok⟩
  · rintro ⟨o, h⟩
    exact h.trueBytes

/-- A concrete public tuple that could have been issued by the honest
    prover on a valid witness. This proposition alone says nothing about
    whether the tuple actually appeared in the history. -/
def Issuable (S : System) (c : Config) (r : Request) : Prop :=
  ∃ (s : Statement) (w : Witness s), r.statement = s.encode ∧ ValidFatPointer s w ∧
    some r.proof ∈ (proveBytes S c s w).support ∧ Accepts S c r

theorem Issuable.trueBytes {S : System} {c : Config} {r : Request}
    (h : Issuable S c r) : TrueBytes r.statement := by
  obtain ⟨s, w, e, ok, _⟩ := h
  exact ⟨s, e, w, ok⟩

/-- The stronger goal requires extraction even on copied certificates.
    A distinct, weaker goal permits only exact, previously issued public
    tuples. It never permits a different statement or different proof. -/
inductive ReplayRule where
  | strict
  | issuedOnly

/-- The same model, program and auxiliary input index the original and joint
    laws. A candidate extractor is selected before the auxiliary input.
    An instantiation must supply actual algorithms, resource accounting,
    nonempty coverage and a history fixed before submission. Recording
    provenance here is not permission to hand witnesses to the extractor. -/
structure Experiment (m : Model) (S : System) (c : Config) where
  Program : Type
  Auxiliary : Type
  Extractor : Type
  history : Auxiliary → List Request
  issued : ∀ z r, r ∈ history z → Issuable S c r
  run : Program → Auxiliary → PMF Submission
  runCost : Program → Auxiliary → Cost
  joint : Program → Extractor → Auxiliary → PMF Joint
  jointCost : Program → Extractor → Auxiliary → Cost

variable {m : Model} {S : System} {c : Config}
variable (E : Experiment m S c) (B : Budget m)

/-- One program may receive many auxiliary inputs. The same extractor
    must work for every input that meets the specified budget. -/
def InScope (a : E.Program) (z : E.Auxiliary) : Prop :=
  (E.runCost a z).fits B.adversary

def Live : Prop := ∃ a z, InScope E B a z

def FalseAcceptance (S : System) (c : Config) (x : Submission) : Prop :=
  Accepts S c x.request ∧ ¬ TrueBytes x.request.statement

/-- Binding to a single public statement is stronger than rejection of
    false statements. Both statements in this experiment could be true. -/
def Rebinding (S : System) (c : Config) (x : Submission) : Prop :=
  x.request.statement ≠ x.alternative ∧ Accepts S c x.request ∧
    Accepts S c ⟨x.alternative, x.request.proof⟩

def Prior (rule : ReplayRule) (z : E.Auxiliary) (r : Request) : Prop :=
  match rule with
  | .strict => False
  | .issuedOnly => r ∈ E.history z

theorem prior_true (rule : ReplayRule) {z : E.Auxiliary} {r : Request}
    (h : Prior E rule z r) : TrueBytes r.statement := by
  cases rule with
  | strict => exact False.elim h
  | issuedOnly => exact (E.issued z r h).trueBytes

/-- Missing or invalid extraction on an accepted, in-scope output. -/
def ExtractionFailure (rule : ReplayRule) (z : E.Auxiliary) (x : Joint) : Prop :=
  Accepts S c x.publicOutput.request ∧ ¬ Prior E rule z x.publicOutput.request ∧
    ¬ Opens x.publicOutput.request.statement x.opening

/-- Statistical distance at most `loss` on observable classical outputs.
    The model must separately justify any access to private or quantum state. -/
def Close (p q : PMF Submission) (loss : ℝ≥0∞) : Prop :=
  ∀ event : Set Submission,
    p.toOuterMeasure event ≤ q.toOuterMeasure event + loss ∧
    q.toOuterMeasure event ≤ p.toOuterMeasure event + loss

def ComputationalSoundness (error : ℝ≥0∞) : Prop :=
  Live E B ∧ error < 1 ∧ ∀ a z, InScope E B a z →
    (E.run a z).toOuterMeasure {x | FalseAcceptance S c x} ≤ error

def StatementBinding (error : ℝ≥0∞) : Prop :=
  Live E B ∧ error < 1 ∧ ∀ a z, InScope E B a z →
    (E.run a z).toOuterMeasure {x | Rebinding S c x} ≤ error

/-- A probability bound, a resource bound and a distributional constraint
    on the *same* joint experiment. Neither the extractor's choice nor its
    distributional guarantee may depend on the eventual acceptance event. -/
def KnowledgeSoundness (rule : ReplayRule) (error loss : ℝ≥0∞) : Prop :=
  Live E B ∧ error + loss < 1 ∧
    ∀ a, (∃ z, InScope E B a z) → ∃ e, ∀ z, InScope E B a z →
      (E.jointCost a e z).fits B.extractor ∧
      Close (E.run a z) ((E.joint a e z).map Joint.publicOutput) loss ∧
      (E.joint a e z).toOuterMeasure {x | ExtractionFailure E rule z x} ≤ error

/-- This implication is independent of a proof protocol. It uses exactly
    the stated knowledge premise, including the cost of changing the law
    and, in the weaker variant, truth of earlier honest issuances. -/
theorem KnowledgeSoundness.sound {rule : ReplayRule} {error loss : ℝ≥0∞}
    (h : KnowledgeSoundness E B rule error loss) :
    ComputationalSoundness E B (error + loss) := by
  refine ⟨h.1, h.2.1, ?_⟩
  intro a z scope
  obtain ⟨e, works⟩ := h.2.2 a ⟨z, scope⟩
  obtain ⟨_, close, extraction⟩ := works z scope
  apply (close {x | FalseAcceptance S c x}).1.trans
  rw [PMF.toOuterMeasure_map_apply]
  apply add_le_add_left
  apply le_trans _ extraction
  apply (E.joint a e z).toOuterMeasure.mono
  intro x bad
  change FalseAcceptance S c x.publicOutput at bad
  exact ⟨bad.1, fun prior => bad.2 (prior_true E rule prior), fun opened => bad.2 opened.trueBytes⟩

/-- Under the strict rule the history cannot excuse any extraction. -/
theorem KnowledgeSoundness.allows_issued {error loss : ℝ≥0∞}
    (h : KnowledgeSoundness E B .strict error loss) :
    KnowledgeSoundness E B .issuedOnly error loss := by
  refine ⟨h.1, h.2.1, ?_⟩
  intro a possible
  obtain ⟨e, works⟩ := h.2.2 a possible
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨cost, close, bound⟩ := works z scope
  refine ⟨cost, close, le_trans ?_ bound⟩
  apply (E.joint a e z).toOuterMeasure.mono
  intro x bad
  change ExtractionFailure E .issuedOnly z x at bad
  exact ⟨bad.1, fun h => h, bad.2.2⟩

end FlatContract
