module

public import CompactReference
public import CompactRoot

/-!
Specify the three remaining primitives separately, including complete
failure behavior and event order. An executable Lean instance discharges
all obligations. Any other implementation, including a native Rust one,
has to establish them for itself.
-/

@[expose] public section
namespace Compact.Portable
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol FlatContract

/-- Every reachable call has these properties by the extracted admission proof.
    There is no hypothesis that a hint, transcript or algebra check succeeds. -/
structure Input where
  st : Slice U8
  rows : Slice U8
  hints : Slice U8
  tail : Slice U8
  s : Statement
  r : Roster s
  statement : bytes st = s.encode
  roster : bytes rows = rosterBytes r
  admissible : Admissible s r
  count : (bytes hints).length = 80 * s.signers.card
  size : (bytes rows ++ bytes hints ++ bytes tail).length + 12 ≤ cap

def Input.events (i : Input) :=
  readEvents i.s.encode (rosterBytes i.r) (bytes i.hints) (bytes i.tail)

variable {K T : Type}

def Reads (rel : T → List Event → Prop) (out : Option T) (expected : Option (List Event)) : Prop :=
  match out with
  | none => expected = none
  | some t => ∃ events, expected = some events ∧ rel t events

/-- A backend may use a different event representation. Failure or divergence
    in any of these calls can never stand for a negative Boolean. -/
structure Laws (k : RustRoster.Kernel K T) (rel : T → List Event → Prop) : Prop where
  digest (i : Input) :
    k.root i.rows ⦃ d => rootBytes d = (rosterDigest i.r).val ⦄
  reader (i : Input) (root : rosterDigest i.r = i.s.rosterRoot) :
    k.read i.st i.rows i.hints i.tail ⦃ out => Reads rel out i.events ⦄
  algebra (i : Input) (root : rosterDigest i.r = i.s.rosterRoot)
      (t : T) (es : List Event) (rd : i.events = some es) (repr : rel t es) :
    k.equations i.st i.rows i.hints t ⦃ b => b = equations i.s i.r (bytes i.hints) es ⦄

def hashRows (n : Nat) (rows : Bytes) : Digest :=
  match ((Disclosed.Codec.field memberWire).vector n).read rows with
  | some (r, []) => rosterDigest r
  | _ => padding

theorem hashRows_correct (s : Statement) (r : Roster s) :
    hashRows ((rosterBytes r).length / 52) (rosterBytes r) = rosterDigest r := by
  rw [roster_length s r, Nat.mul_div_cancel_left _ (by decide)]
  have read := ((FlatRelay.Payload.members s).law (rosterBytes r) r []).mpr (by simp)
  unfold FlatRelay.Payload.members at read
  simp only [hashRows, read]

def runEquations (st rows hints : Bytes) (events : List Event) : Bool := Id.run do
  let some s := decodeStatement st | return false
  let some r := decodeRows s rows | return false
  return equations s r hints events

theorem runEquations_correct (s : Statement) (r : Roster s) (hs : Bytes) (es : List Event) :
    runEquations s.encode (rosterBytes r) hs es = equations s r hs es := by
  simp [runEquations, (decode_iff s.encode s).mpr rfl, decodeRows_encoded]

/-- A real, executable interpretation for every call in the extracted
    Rust driver. This instance uses Lean for all three cryptographic stages. -/
def leanKernel : RustRoster.Kernel Unit (List Event) where
  root rows := ok (asRoot (hashRows ((bytes rows).length / 52) (bytes rows)))
  read st rows hs tail := ok (readEvents (bytes st) (bytes rows) (bytes hs) (bytes tail))
  equations st rows hs es := ok (runEquations (bytes st) (bytes rows) (bytes hs) es)

theorem lean_laws : Laws leanKernel Eq where
  digest i := by simp only [leanKernel, spec_ok, root_bytes, i.roster, hashRows_correct]
  reader i _ := by
    simp only [leanKernel, spec_ok, i.roster, i.statement]
    change Reads Eq i.events i.events
    cases i.events <;> simp [Reads]
  algebra i _ t es _ repr := by
    simp only [leanKernel, spec_ok, i.statement, i.roster, repr, runEquations_correct]

def complete (k : RustRoster.Kernel K T) (st rows hs tail : Slice U8) : Result Bool := do
  let root ← k.root rows
  let yes ← RustRoster.matches_root st root
  if yes then
    let events ← k.read st rows hs tail
    match events with
    | none => ok false
    | some t => k.equations st rows hs t
  else ok false

theorem complete_spec {k : RustRoster.Kernel K T} {rel : T → List Event → Prop}
    (laws : Laws k rel) (i : Input) :
    complete k i.st i.rows i.hints i.tail ⦃ b =>
      b = finish (bytes i.st) (bytes i.rows) (bytes i.hints) (bytes i.tail) ⦄ := by
  have len : i.st.val.length = 238 := by rw [← bytes_length, i.statement, i.s.encode_length]
  rw [i.statement, i.roster, finish_encoded]
  unfold complete
  apply spec_bind (laws.digest i)
  intro root digest
  apply spec_bind (compare_root _ _ len)
  intro good hg
  have iff : good = true ↔ rosterDigest i.r = i.s.rosterRoot := by
    rw [hg, i.statement, root_field, digest, eq_comm]
    exact ⟨Subtype.ext, fun h => congrArg Subtype.val h⟩
  split
  · rename_i yes
    have matchRoot := iff.mp yes
    rw [ite_eq_left matchRoot]
    apply spec_bind (laws.reader i matchRoot)
    intro out read
    change Reads rel out (readEvents i.s.encode (rosterBytes i.r) _ _) at read
    cases out with
    | none =>
      simp only [Reads] at read
      simp only [read, spec_ok]
    | some t =>
      obtain ⟨es, observed, repr⟩ := read
      simp only [observed]
      exact laws.algebra i matchRoot t es observed repr
  · rename_i no
    rw [ite_eq_right (mt iff.mpr no), spec_ok]

end Compact.Portable
