module

public import FlatObservation
public import FlatPublicView

/-!
# M3-08. A classical proving request

A service run by the experiment receives the signed input as classical
bytes. A private prover can run the very same algorithm without exposing
those bytes. The wire result of the two calls is identical. Recording an
input requires permission to see it and a successful application check.
It never requires a successful proof search.
-/

@[expose] public section
namespace FlatOrigin
open FlatSpec FlatContract FlatProtocol FlatRelay

/-- The request envelope of this experiment. A verifier never receives it. -/
structure Input where
  statement : Bytes
  batch : Bytes

def Input.valid (b : Input) : Bool := Disclosed.check b.statement b.batch

def Input.opening (b : Input) : Option Opening := do
  let ⟨s, w⟩ ← Disclosed.decode b.statement b.batch
  guard (checkWitness s w)
  return ⟨s, w⟩

theorem opening_iff (b : Input) (s : Statement) (w : Witness s) :
    b.opening = some ⟨s, w⟩ ↔ b.statement = s.encode ∧
      b.batch = (Disclosed.batch s).encode w ∧ ValidFatPointer s w := by
  constructor
  · intro hit
    unfold Input.opening at hit
    obtain ⟨⟨t, x⟩, read, rest⟩ := Option.bind_eq_some_iff.mp hit
    obtain ⟨_, checked, eq⟩ := Option.bind_eq_some_iff.mp rest
    cases Option.some.inj eq
    obtain ⟨st, _, bytes⟩ := (Disclosed.decode_exact ..).mp read
    simp [guard] at checked
    exact ⟨st, bytes, (checkWitness_iff ..).mp checked⟩
  · rintro ⟨st, bytes, valid⟩
    have read := (Disclosed.decode_exact s b.statement b.batch w).mpr
      ⟨st, valid.admission.size, bytes⟩
    simp [Input.opening, read, (checkWitness_iff ..).mpr valid]

theorem valid_iff (b : Input) : b.valid = true ↔ ∃ x, b.opening = some x := by
  rw [Input.valid, Disclosed.check_iff]
  constructor
  · rintro ⟨s, w, ok⟩
    exact ⟨⟨s, w⟩, (opening_iff ..).mpr ok⟩
  · rintro ⟨⟨s, w⟩, hit⟩
    exact ⟨s, w, (opening_iff ..).mp hit⟩

theorem valid_reply {b : Input} (ok : b.valid = true) :
    ValidReply b.statement (some b.batch) := ⟨b.batch, rfl, ok⟩

/-- Stick to a single system and caller-selected configuration. Keep
    malformed calls and generation failures in the distribution. -/
noncomputable def issue (S : System) (c : Config) (b : Input) : PMF (Option Request) :=
  match b.opening with
  | none => PMF.pure none
  | some ⟨s, w⟩ => (proveBytes S c s w).map (Option.map fun p => ⟨b.statement, p⟩)

theorem rejected (S : System) (c : Config) (b : Input) (invalid : b.valid ≠ true) :
    issue S c b = PMF.pure none := by
  have empty : b.opening = none := by
    cases h : b.opening with
    | none => rfl
    | some x => exact False.elim (invalid ((valid_iff b).mpr ⟨x, h⟩))
  simp only [issue, empty]

/-- The program produces the answer on this very call. The statement and
    batch on the right must be the actual input, not some plausible input. -/
theorem issued_iff (S : System) (c : Config) (b : Input) (r : Request) :
    some r ∈ (issue S c b).support ↔
      ∃ (s : Statement) (w : Witness s),
        b.statement = s.encode ∧ b.batch = (Disclosed.batch s).encode w ∧
        ValidFatPointer s w ∧ r.statement = b.statement ∧
        some r.proof ∈ (proveBytes S c s w).support := by
  constructor
  · intro sent
    unfold issue at sent
    cases h : b.opening with
    | none =>
      rw [h] at sent
      cases (PMF.mem_support_pure_iff ..).mp sent
    | some x =>
      rcases x with ⟨s, w⟩
      rw [h] at sent
      obtain ⟨st, raw, valid⟩ := (opening_iff ..).mp h
      obtain ⟨p, made, eq⟩ := (PMF.mem_support_map_iff ..).mp sent
      cases p with
      | none => cases eq
      | some p =>
        cases Option.some.inj eq
        exact ⟨s, w, st, raw, valid, rfl, made⟩
  · rintro ⟨s, w, st, raw, valid, same, made⟩
    have ok := (opening_iff b s w).mpr ⟨st, raw, valid⟩
    simp only [issue, ok]
    exact (PMF.mem_support_map_iff ..).mpr ⟨_, made, by simp [← same]⟩

theorem produced {S : System} {c : Config} {b : Input} {r : Request}
    (sent : some r ∈ (issue S c b).support) :
    b.valid = true ∧ r.statement = b.statement ∧ (Accepts S c r → Issuable S c r) := by
  obtain ⟨s, w, st, raw, valid, same, made⟩ := (issued_iff ..).mp sent
  exact ⟨(valid_iff b).mpr ⟨_, (opening_iff ..).mpr ⟨st, raw, valid⟩⟩, same,
    fun ok => ⟨s, w, same.trans st, valid, made, ok⟩⟩

theorem service_iff (S : System) (c : Config) (r : Request) :
    Issuable S c r ↔ Accepts S c r ∧ ∃ b, some r ∈ (issue S c b).support := by
  constructor
  · rintro ⟨s, w, st, valid, made, ok⟩
    exact ⟨ok, ⟨r.statement, (Disclosed.batch s).encode w⟩, (issued_iff ..).mpr
      ⟨s, w, st, rfl, valid, rfl, made⟩⟩
  · rintro ⟨ok, b, sent⟩
    exact (produced sent).2.2 ok

/-- This profile has a deterministic generator, including its failure
    branch. An issuable pair alone does not give a procedure to find b. -/
theorem candidate_run {b : Input} {r : Request}
    (sent : some r ∈ (issue candidate cfg b).support) :
    issue candidate cfg b = PMF.pure (some r) := by
  obtain ⟨s, w, st, raw, valid, _, _⟩ := (issued_iff ..).mp sent
  have ok := (opening_iff b s w).mpr ⟨st, raw, valid⟩
  simp only [issue, ok, proveBytes, candidate, system, PMF.pure_map] at sent ⊢
  exact congrArg PMF.pure ((PMF.mem_support_pure_iff ..).mp sent).symm

/-- The boundary is part of the experiment. Only an invocation through its
    managed interface exposes a classical argument to the recorder. -/
inductive Route where
  | managed
  | outside
deriving DecidableEq

/-- Validate at receipt, even if the subsequent proof generation fails.
    No batch or validation result from an outside call is returned. -/
def capture : Route → Input → Option Input
  | .managed, b => if b.valid then some b else none
  | .outside, _ => none

theorem capture_iff (mode : Route) (a b : Input) :
    capture mode a = some b ↔ mode = .managed ∧ a = b ∧ b.valid = true := by
  cases mode with
  | outside => simp [capture]
  | managed =>
    by_cases same : a = b
    · subst a; cases ok : b.valid <;> simp [capture, ok]
    · simp [capture, same]

end FlatOrigin
