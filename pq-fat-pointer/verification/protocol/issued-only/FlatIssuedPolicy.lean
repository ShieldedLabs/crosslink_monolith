module

public import FlatIssuedExample

/-!
# M3-08. A testable classification of extraction obligations

The mathematical experiment knows which calls had an authenticated origin.
The comparison below receives public bytes and that origin information.
It does not establish provenance or decide verification. It is never a
step in node validation.
-/

@[expose] public section
namespace FlatIssued
open FlatSpec FlatContract FlatOrigin

/-- Test view without call arguments. The source label is a trusted fact
    of the experiment, never a flag read from the submitted certificate. -/
inductive Notice where
  | service (c : Config) (answer : Option Request)
  | outside (answer : Option Request)
  | inbox (q : Request)
  | submitted (q : Request)

def redact (c : Config) : Event → Notice
  | .call .managed _ a => .service c a
  | .call .outside _ a => .outside a
  | .imported q => .inbox q
  | .send x => .submitted x.request

def keep : Notice → Option Receipt
  | .service c (some q) => some ⟨c, q⟩
  | _ => none

theorem redaction (c : Config) (es : List Event) :
    (es.map (redact c)).filterMap keep = receipts c es := by
  have point : ∀ v, keep (redact c v) = record c v := by
    intro v
    cases v with
    | imported | send => rfl
    | call route b answer => cases route <;> cases answer <;> rfl
  simp [receipts, List.filterMap_map, point]

inductive Duty where
  | reject
  | prior
  | extract
deriving DecidableEq

/-- The first argument is an independent decision. Even a perfect match
    cannot turn a rejection into a successful verification. -/
def duty (accepted : Bool) (rs : List Receipt) (c : Config) (q : Request) : Duty :=
  if accepted then if listed rs c q then .prior else .extract else .reject

theorem rejected (rs : List Receipt) (c : Config) (q : Request) :
    duty false rs c q = .reject := rfl

theorem match_iff (accepted : Bool) (rs : List Receipt) (c : Config) (q : Request) :
    duty accepted rs c q = .prior ↔
      accepted = true ∧ ∃ a ∈ rs, a.config = c ∧
        a.pair.statement = q.statement ∧ a.pair.proof = q.proof := by
  cases accepted <;> simp [duty, listed, FlatRelay.exactPair]

/-- The supplied list must represent exactly the entries credited for
    this configuration. The game is free to omit other receipts. -/
theorem decision {m : Model} {S : System} {c : Config} (E : Experiment m S c)
    (z : E.Auxiliary) (x : Joint) (rs : List Receipt) (accepted : Bool)
    (same : ∀ q, Receipt.mk c q ∈ rs ↔ q ∈ E.history z)
    (correct : accepted = true ↔ Accepts S c x.publicOutput.request) :
    ExtractionFailure E .issuedOnly z x ↔
      duty accepted rs c x.publicOutput.request = .extract ∧
        ¬ Opens x.publicOutput.request.statement x.opening := by
  have found := (listed_iff rs c x.publicOutput.request).trans (same _)
  simp only [ExtractionFailure, Prior, ← correct, ← found, duty]
  cases accepted <;> cases listed rs c x.publicOutput.request <;> simp

/-- A special case in which every successful managed call in the
    authenticated prefix is recorded. Later calls never affect the duty. -/
theorem prefix_iff (c : Config) (es later : List Event) (x : Submission) :
    duty true (((es ++ .send x :: later).take es.length).map (redact c) |>.filterMap keep)
        c x.request = .prior ↔
      ∃ b, Event.call .managed b (some x.request) ∈ es := by
  rw [redaction, unchanged]
  simp [duty, receipt_iff]

end FlatIssued
