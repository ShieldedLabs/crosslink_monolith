module

public import CompactFrame
public import FlatPayload

/-!
Executable compact verification from just the two public byte arrays and a
caller-selected profile. The driver, frame parser, ordering of checks and
roster admission are independent of Rust. The reference shares the M3
cryptographic primitives, transcript schedule and equation evaluator.
-/

@[expose] public section
namespace Compact
open FlatSpec FlatContract FlatProtocol FlatRelay

def decodeRows (s : Statement) (bytes : Bytes) : Option (Roster s) := do
  let (r, []) ← (Payload.members s).read bytes | none
  return r

theorem decodeRows_encoded {s : Statement} (r : Roster s) :
    decodeRows s (rosterBytes r) = some r := by
  have read := ((Payload.members s).law (rosterBytes r) r []).mpr (by simp)
  simp [decodeRows, read]

def exhausted : Option (Unit × List Event) → Bool
  | some ((), []) => true
  | _ => false

theorem exhausted_iff (x : Option (Unit × List Event)) :
    exhausted x = true ↔ x = some ((), []) := by
  rcases x with _ | ⟨_, _ | _⟩ <;> simp [exhausted]

def equations (s : Statement) (r : Roster s) (hints : Bytes) (events : List Event) : Bool :=
  exhausted ((Algebra.equations Algebra.tables (shape s.signers.card) s r hints).run events)

def readEvents (s rows hints tail : Bytes) : Option (List Event) :=
  transcript (hints.length / 80) (s ++ (rows ++ hints)) tail

/-- Only public slices from the admitted request. A partial read, a failed
    equation, or an extra event all cause rejection. -/
def finish (st rows hints tail : Bytes) : Bool := Id.run do
  let some s := decodeStatement st | return false
  let some r := decodeRows s rows | return false
  if rosterDigest r ≠ s.rosterRoot then return false
  let some events := readEvents st rows hints tail | return false
  return equations s r hints events

def afterFrame (st data : Bytes) : Bool :=
  match RosterReference.admit st data with
  | none => false
  | some (rows, hints, tail) => finish st rows hints tail

def verify (c : Config) (req : Request) : Bool :=
  if lengths req.statement.length req.proof.length && configOK c then
    match unframe req.proof with
    | none => false
    | some data => afterFrame req.statement data
  else false

theorem finish_encoded (s : Statement) (r : Roster s) (hs tail : Bytes) :
    finish s.encode (rosterBytes r) hs tail =
      if rosterDigest r = s.rosterRoot then
        match readEvents s.encode (rosterBytes r) hs tail with
        | none => false
        | some events => equations s r hs events
      else false := by
  have dec := (decode_iff s.encode s).mpr rfl
  simp only [finish, dec, decodeRows_encoded, Id.run]
  by_cases h : rosterDigest r = s.rosterRoot <;> simp [h] <;>
    cases readEvents s.encode (rosterBytes r) hs tail <;> rfl

theorem finish_iff (s : Statement) (r : Roster s) (hs tail : Bytes)
    (len : hs.length = 80 * s.signers.card) :
    finish s.encode (rosterBytes r) hs tail = true ↔
      rosterDigest r = s.rosterRoot ∧
      ∃ events, transcript s.signers.card (s.encode ++ (rosterBytes r ++ hs)) tail =
        some events ∧
        (Algebra.equations Algebra.tables (shape s.signers.card) s r hs).run events =
          some ((), []) := by
  rw [finish_encoded]
  have count : hs.length / 80 = s.signers.card := by omega
  unfold readEvents
  rw [count]
  split
  · rename_i ok
    cases transcript s.signers.card (s.encode ++ (rosterBytes r ++ hs)) tail <;>
      simp [ok, equations, exhausted_iff]
  · rename_i bad
    simp [bad]

theorem after_iff (st : Bytes) (b : Body) (size : (encode b).length ≤ cap) :
    afterFrame st b.2.val = true ↔
      ∃ s : Statement, st = s.encode ∧ Eligible s ∧ checks s b := by
  rw [frame_size] at size
  have bound : b.2.val.length ≤ 1048576 := by
    rw [b.2.property]
    unfold cap at size
    omega
  constructor
  · unfold afterFrame
    split
    · simp
    · rename_i rows hs tail part
      obtain ⟨s, r, rfl, rfl, good, len, data, _⟩ :=
        (parts_iff ..).mp ((RosterReference.admit_iff ..).mp part)
      intro h
      obtain ⟨root, es, rd, eqns⟩ := (finish_iff _ _ _ _ len).mp h
      exact ⟨s, rfl, ⟨⟨good.vote, good.size.1, good.size.2, good.highBits⟩,
        good.signers_nonempty⟩, r, hs, tail, es, good, root, len, data, rd, eqns⟩
  · rintro ⟨s, rfl, _, r, hs, tail, es, good, root, len, data, rd, eqns⟩
    have part := (RosterReference.admit_iff s.encode b.2.val (rosterBytes r) hs tail).mpr
      ((parts_iff ..).mpr ⟨s, r, rfl, rfl, good, len, data, bound⟩)
    simp only [afterFrame, part]
    exact (finish_iff _ _ _ _ len).mpr ⟨root, es, rd, eqns⟩

/-- The complete public decision, for arbitrary byte lists. This includes
    unsupported configurations, truncated frames and any unconsumed data.
    The emitter plays no role. -/
theorem verify_iff (emit : Emit) (c : Config) (req : Request) :
    verify c req = true ↔ Accepts (system emit) c req := by
  rw [accepts]
  unfold verify
  constructor
  · split
    · rename_i gate
      rw [Bool.and_eq_true, lengths, decide_eq_true_eq, config_iff] at gate
      split
      · simp
      · rename_i data rd
        obtain ⟨b, wire, rfl⟩ := (unframe_iff ..).mp rd
        have fits : (encode b).length ≤ cap := wire ▸ gate.1.2.1
        intro h
        obtain ⟨s, dec, elig, body⟩ := (after_iff _ _ fits).mp h
        exact ⟨gate.2, gate.1.2.1, s, b, dec, elig, wire, body⟩
    · simp
  · rintro ⟨rfl, fit, s, b, dec, elig, wire, body⟩
    rw [wire] at fit
    have lens : lengths req.statement.length req.proof.length = true := by
      rw [lengths, decide_eq_true_eq, dec, s.encode_length, wire]
      exact ⟨rfl, fit, by rw [frame_size]; omega⟩
    rw [lens, (config_iff cfg).mpr rfl, wire, read_encoded]
    exact (after_iff _ _ fit).mpr ⟨s, dec, elig, body⟩

def reference : Verifier := fun c req => .answer (verify c req)

theorem reference_refines (n : Nat) : Refines candidate n reference :=
  fun c req _ => ⟨_, rfl, verify_iff Honest.emit c req⟩

end Compact
