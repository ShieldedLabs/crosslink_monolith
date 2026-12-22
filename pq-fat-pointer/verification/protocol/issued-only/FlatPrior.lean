module

public import FlatSchedule

/-!
# M3-08. Which earlier issuances count?

The service, its configuration and the prelude are fixed independently
of the later submission. Only a successful honest call in that prelude
can supply a receipt. A receipt in the mathematical experiment has no
signatures. An arbitrary inbox item has no authority to create one.

Real-world provenance and the fidelity of this experiment still need an
argument. This is not an on-chain registry or a verifier input.
-/

@[expose] public section
namespace FlatIssued
open FlatSpec FlatContract FlatOrigin

/-- The full configuration and both public byte strings. -/
structure Receipt where
  config : Config
  pair : Request

def record (c : Config) : Event → Option Receipt
  | .call .managed _ (some q) => some ⟨c, q⟩
  | _ => none

def receipts (c : Config) (es : List Event) : List Receipt := es.filterMap (record c)

/-- Executable public comparison. The caller must separately establish
    acceptance and that the receipt sequence has an honest origin. -/
def listed (rs : List Receipt) (c : Config) (q : Request) : Bool :=
  rs.any fun a => decide (a.config = c) && FlatRelay.exactPair a.pair q

theorem listed_iff (rs : List Receipt) (c : Config) (q : Request) :
    listed rs c q = true ↔ Receipt.mk c q ∈ rs := by
  simp only [listed, List.any_eq_true, Bool.and_eq_true, decide_eq_true_eq,
    FlatRelay.exactPair_iff]
  constructor
  · rintro ⟨⟨d, r⟩, mem, rfl, rfl⟩
    exact mem
  · exact fun mem => ⟨_, mem, rfl, rfl⟩

theorem receipt_iff (c d : Config) (es : List Event) (q : Request) :
    listed (receipts c es) d q = true ↔
      c = d ∧ ∃ b, Event.call .managed b (some q) ∈ es := by
  rw [listed_iff, receipts, List.mem_filterMap]
  constructor
  · rintro ⟨v, mem, hit⟩
    cases v with
    | imported | send => cases hit
    | call route b answer =>
      cases route with
      | outside => cases hit
      | managed =>
        cases answer with
        | none => cases hit
        | some r =>
          obtain ⟨rfl, rfl⟩ := Receipt.mk.inj (Option.some.inj hit)
          exact ⟨rfl, b, mem⟩
  · rintro ⟨rfl, b, called⟩
    exact ⟨_, called, rfl⟩

theorem unchanged (c : Config) (es later : List Event) (x : Submission) :
    receipts c ((es ++ .send x :: later).take es.length) = receipts c es := by
  rw [List.take_left]

/-- Appending, importing or repeating the pair as a submission, sending
    it to a private prover, or a failed generation gives no new receipt. -/
theorem no_credit (c : Config) (es : List Event) (b : Input) (q : Request)
    (x : Submission) :
    receipts c (es ++ [.imported q, .send x, .send x, .call .outside b (some q),
      .call .managed b none]) = receipts c es := by
  simp [receipts, record]

variable {m : Model} {S : System} {c : Config}

/-- One fixed, model-specific setup, including any earlier side information.
    The experiment may retain receipts. Its auxiliary type, clients, service
    boundaries and any outside access to state have to be justified. -/
structure Setup (E : Experiment m S c) where
  Seed : Type
  client : Client m
  code : Seed → client.Code
  initial : Seed → client.Aux
  steps : Seed → Nat
  attach : Seed → List Public → List Receipt → PMF E.Auxiliary

variable {E : Experiment m S c}

namespace Setup
variable (p : Setup E)

noncomputable def before (i : p.Seed) : PMF (List Event) :=
  history S c p.client (p.code i) (p.initial i) (p.steps i)

/-- No future program output, extractor, or witness chosen to explain it
    is an input to this sequencing. Attach receives the public projection
    and the receipt sequence, not the private call arguments. -/
noncomputable def draw (i : p.Seed) : PMF (List Event × E.Auxiliary) :=
  (p.before i).bind fun es =>
    (p.attach i (es.map publicEvent) (receipts c es)).map fun z => (es, z)

/-- All possible setup outcomes are covered. Omitting a receipt can only
    require more extraction. A later law cannot designate a new receipt. -/
structure Faithful : Prop where
  covers : ∀ z, ∃ i es, (es, z) ∈ (p.draw i).support
  earlier : ∀ i es z, (es, z) ∈ (p.draw i).support →
    ∀ q ∈ E.history z, listed (receipts c es) c q = true

/-- The exact original prelude law is preserved for every continuation,
    including any public or joint experiment. No restriction to successful
    calls or accepting submissions, and no independence of outputs. -/
noncomputable def thenRun {α : Type} (i : p.Seed) (f : E.Auxiliary → PMF α) :
    PMF ((List Event × E.Auxiliary) × α) :=
  (p.draw i).bind fun t => (f t.2).map fun x => (t, x)

theorem first {α : Type} (i : p.Seed) (f : E.Auxiliary → PMF α) :
    (p.thenRun i f).map Prod.fst = p.draw i := by
  simp only [thenRun, PMF.map_bind, PMF.map_comp, Function.comp_def]
  simp only [show ∀ t : List Event × E.Auxiliary, (fun _ : α => t) = Function.const _ t
    from fun _ => rfl, PMF.map_const, PMF.bind_pure]

theorem original (i : p.Seed) : (p.draw i).map Prod.fst = p.before i := by
  simp only [draw, PMF.map_bind, PMF.map_comp, Function.comp_def]
  simp only [show ∀ es : List Event, (fun _ : E.Auxiliary => es) = Function.const _ es
    from fun _ => rfl, PMF.map_const, PMF.bind_pure]

theorem calls (i : p.Seed) {es : List Event} {z : E.Auxiliary}
    (ran : (es, z) ∈ (p.draw i).support) :
    es.length = p.steps i ∧ ∀ v ∈ es, Real S c v := by
  apply history_real S c p.client (p.code i) (p.initial i) (p.steps i)
  change es ∈ (p.before i).support
  rw [← p.original]
  exact (PMF.mem_support_map_iff ..).mpr ⟨_, ran, rfl⟩

/-- The very call, its own checked input, and both output buffers must
    agree for every prior occurrence, even with correlated advice. -/
theorem origin (h : p.Faithful) (i : p.Seed) {es : List Event} {z : E.Auxiliary}
    (ran : (es, z) ∈ (p.draw i).support) {q : Request} (used : Prior E .issuedOnly z q) :
    Accepts S c q ∧ ∃ (b : Input) (s : Statement) (w : Witness s),
      Event.call .managed b (some q) ∈ es ∧ b.statement = s.encode ∧
      b.batch = (Disclosed.batch s).encode w ∧ ValidFatPointer s w ∧
      q.statement = b.statement ∧ some q.proof ∈ (proveBytes S c s w).support := by
  obtain ⟨_, b, mem⟩ := (receipt_iff ..).mp (h.earlier i es z ran q used)
  have called : some q ∈ (issue S c b).support := (p.calls i ran).2 _ mem
  obtain ⟨s, w, st, raw, valid, same, made⟩ := (issued_iff ..).mp called
  obtain ⟨_, _, _, _, _, accepted⟩ := E.issued z q used
  exact ⟨accepted, b, s, w, mem, st, raw, valid, same, made⟩

/-- An exact copy of a pair in the inbox alone earns no exception, even
    if there exists an honest witness that could generate that pair. -/
theorem required (h : p.Faithful) (i : p.Seed) {es : List Event} {z : E.Auxiliary}
    (ran : (es, z) ∈ (p.draw i).support) (x : Joint)
    (absent : listed (receipts c es) c x.publicOutput.request = false) :
    ExtractionFailure E .issuedOnly z x ↔ ExtractionFailure E .strict z x := by
  have no : ¬ Prior E .issuedOnly z x.publicOutput.request := by
    intro prior
    have yes := h.earlier i es z ran _ prior
    rw [absent] at yes
    contradiction
  exact ⟨fun f => ⟨f.1, id, f.2.2⟩, fun f => ⟨f.1, no, f.2.2⟩⟩

end Setup
end FlatIssued
