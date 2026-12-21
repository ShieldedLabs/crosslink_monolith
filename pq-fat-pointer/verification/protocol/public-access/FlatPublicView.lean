module

public import FlatPayload

/-!
# M3-08. A view of the public v4 verifier

An observer sees only the two public byte strings. We use the M3 decoder,
schedule and algebra predicates directly to identify their public events.
This is a projection of the mathematical specification. It supplies neither
the independent M4 verifier nor any witness or secret proving state.
-/

@[expose] public section
namespace FlatAccess
open FlatSpec FlatContract FlatProtocol FlatRelay

/-- The exact ordered inputs to the public algebra check. -/
structure View (s : Statement) where
  rows : Roster s
  hints : Octets (80 * s.signers.card)
  events : List Event

abbrev Observation := (s : Statement) × View s

def readView (s : Statement) (data : Bytes) : Option (View s) := do
  let (r, rest) ← (Payload.members s).read data
  let (h, tail) ← (Disclosed.Codec.field (octets (80 * s.signers.card))).read rest
  let events ← transcript s.signers.card (s.encode ++ (rosterBytes r ++ h.val)) tail
  return ⟨r, h, events⟩

/-- A v4 projection with length checks. Even a successful projection can still fail the
    eligibility, roster, digest or algebra checks. No external event list,
    private messages or inferred witness enter this computation. -/
def inspect (r : Request) : Option Observation := do
  guard (r.proof.length ≤ cap)
  let s ← decodeStatement r.statement
  guard (1 ≤ s.seats.val ∧ s.seats.val ≤ 1024)
  let (b, []) ← parse r.proof | none
  let v ← readView s b.2.val
  return ⟨s, v⟩

def Layout {s : Statement} (data : Bytes) (v : View s) : Prop :=
  ∃ tail, data = rosterBytes v.rows ++ v.hints.val ++ tail ∧
    transcript s.signers.card (s.encode ++ (rosterBytes v.rows ++ v.hints.val)) tail =
      some v.events

theorem read_iff (s : Statement) (data : Bytes) (v : View s) :
    readView s data = some v ↔ Layout data v := by
  constructor
  · intro h
    unfold readView at h
    obtain ⟨⟨rows, rest⟩, rd, h⟩ := Option.bind_eq_some_iff.mp h
    obtain ⟨⟨hs, tail⟩, hd, h⟩ := Option.bind_eq_some_iff.mp h
    obtain ⟨events, ed, eq⟩ := Option.bind_eq_some_iff.mp h
    have same : (⟨rows, hs, events⟩ : View s) = v := Option.some.inj eq
    subst v
    have a := ((Payload.members s).law ..).mp rd
    have b := ((Disclosed.Codec.field (octets (80*s.signers.card))).law ..).mp hd
    refine ⟨tail, ?_, ed⟩
    rw [a, b, Payload.member_bytes, List.append_assoc]
    rfl
  · rintro ⟨tail, rfl, ed⟩
    have rd := ((Payload.members s).law
      (rosterBytes v.rows ++ (v.hints.val ++ tail)) v.rows (v.hints.val ++ tail)).mpr
        (by rw [Payload.member_bytes])
    have hd := ((Disclosed.Codec.field (octets (80*s.signers.card))).law
      (v.hints.val ++ tail) v.hints tail).mpr rfl
    simp [readView, List.append_assoc, rd, hd, ed]

def Matches (r : Request) (o : Observation) : Prop :=
  r.proof.length ≤ cap ∧ r.statement = o.1.encode ∧
    (1 ≤ o.1.seats.val ∧ o.1.seats.val ≤ 1024) ∧
    ∃ b, r.proof = encode b ∧ Layout b.2.val o.2

theorem inspect_iff (r : Request) (o : Observation) :
    inspect r = some o ↔ Matches r o := by
  constructor
  · intro h
    unfold inspect at h
    obtain ⟨_, fits, h⟩ := Option.bind_eq_some_iff.mp h
    obtain ⟨s, st, h⟩ := Option.bind_eq_some_iff.mp h
    obtain ⟨_, size, h⟩ := Option.bind_eq_some_iff.mp h
    obtain ⟨⟨b, rest⟩, parsed, h⟩ := Option.bind_eq_some_iff.mp h
    obtain ⟨wire, rfl⟩ := exact_parse parsed
    obtain ⟨v, read, eq⟩ := Option.bind_eq_some_iff.mp h
    have same : (⟨s, v⟩ : Observation) = o := Option.some.inj eq
    subst o
    simp [guard] at fits size
    exact ⟨fits, (decode_iff ..).mp st, size, b, wire, (read_iff ..).mp read⟩
  · rintro ⟨fits, st, size, b, wire, good⟩
    have parsed : parse r.proof = some (b, []) := wire ▸ roundtrip b
    have read := (read_iff ..).mpr good
    have dec := (decode_iff ..).mpr st
    simp [inspect, fits, dec, size.1, size.2, parsed, read]

theorem unique (r : Request) {x y : Observation} (hx : Matches r x) (hy : Matches r y) :
    x = y :=
  Option.some.inj (((inspect_iff ..).mpr hx).symm.trans ((inspect_iff ..).mpr hy))

/-- Exactly the remaining checks from the existing v4 specification. -/
def Pass (o : Observation) : Prop :=
  Eligible o.1 ∧ Admissible o.1 o.2.rows ∧ rosterDigest o.2.rows = o.1.rosterRoot ∧
    (Algebra.equations Algebra.tables (shape o.1.signers.card) o.1 o.2.rows o.2.hints.val).run
      o.2.events = some ((), [])

theorem accepted_iff (r : Request) :
    Accepts candidate cfg r ↔ ∃ o, inspect r = some o ∧ Pass o := by
  rw [candidate, accepts Honest.emit]
  constructor
  · rintro ⟨_, fits, s, b, st, eligible, wire, rows, hs, tail, events, adm, root,
      len, body, read, equations⟩
    let o : Observation := ⟨s, rows, ⟨hs, len⟩, events⟩
    exact ⟨o, (inspect_iff ..).mpr ⟨fits, st, ⟨eligible.1.2.1, eligible.1.2.2.1⟩,
       b, wire, tail, body, read⟩, eligible, adm, root, equations⟩
  · rintro ⟨o, view, eligible, adm, root, equations⟩
    obtain ⟨fits, st, _, b, wire, tail, body, read⟩ := (inspect_iff ..).mp view
    exact ⟨rfl, fits, o.1, b, st, eligible, wire, o.2.rows, o.2.hints.val, tail, o.2.events,
      adm, root, o.2.hints.property, body, read, equations⟩

theorem accepted_view {r : Request} (ok : Accepts candidate cfg r) :
    ∃! o, Matches r o ∧ Pass o := by
  obtain ⟨o, seen, valid⟩ := (accepted_iff r).mp ok
  have h := (inspect_iff ..).mp seen
  exact ⟨o, ⟨h, valid⟩, fun _ x => unique r x.1 h⟩

end FlatAccess
