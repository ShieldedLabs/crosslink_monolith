module

public import FlatRelay

/-!
# M3-08. What remains after reading a public candidate frame?

A test adapter takes the public roster from the frame and *separately
supplied* signature slots. Its output is an alleged application opening.
An honest proof supplies the former. Existence of the latter does not give
an algorithm to obtain it. This file supplies neither a reader for those
signatures nor a compact verifier.
-/

@[expose] public section
namespace FlatRelay.Payload
open FlatSpec FlatContract FlatProtocol Disclosed

def members (s : Statement) : Codec (Roster s) :=
  (Codec.field memberWire).vector s.seats.val

@[simp] theorem member_bytes (s : Statement) (r : Roster s) :
    (members s).encode r = rosterBytes r := by
  rw [members, Codec.vector_encoding]
  rfl

def slot := (Codec.field (octets 6656)).optional

def slots (s : Statement) := slot.vector s.seats.val

def fragment (s : Statement) (w : Witness s) := (slots s).encode w.signatureAt

theorem fragment_length {s : Statement} {w : Witness s} (ok : ValidFatPointer s w) :
    (fragment s w).length = s.seats.val + 6656 * s.signers.card := by
  have size : ∀ i : Fin s.seats.val,
      (slot.encode (w.signatureAt i)).length = 1 + if i ∈ s.signers then 6656 else 0 := by
    intro i
    simp only [ok.selected_iff i]
    cases w.signatureAt i with
    | none => rfl
    | some sig =>
      change (1 :: sig.val).length = 1 + 6656
      rw [List.length_cons, sig.property]
  rw [fragment, slots, Codec.vector_length, Finset.sum_congr rfl (fun i _ => size i),
      Finset.sum_add_distrib, ← Finset.sum_filter]
  simp [Nat.mul_comm]

def rosterPrefix (s : Statement) (b : Body) := b.2.val.take (52 * s.seats.val)

private theorem prefix_eq {s : Statement} {b : Body} {r : Roster s} {hs tail : Bytes}
    (layout : b.2.val = rosterBytes r ++ hs ++ tail) :
    rosterPrefix s b = rosterBytes r := by
  rw [rosterPrefix, layout, List.append_assoc, ← roster_length s r, List.take_left]

/-- Uniqueness describes only the literal rows in the authenticated layout.
    Equal roots alone are never used to deduce equality of two rosters. -/
theorem accepted_rows {req : Request} (ok : Accepts candidate cfg req) :
    ∃ s b, req.statement = Statement.encode s ∧ req.proof = encode b ∧
      ∃! r : Roster s, rosterPrefix s b = rosterBytes r ∧
        Admissible s r ∧ rosterDigest r = s.rosterRoot := by
  obtain ⟨_, _, s, b, st, _, wire, rows, hs, tail, _, adm, digest, _, parts, _⟩ :=
    (accepts Honest.emit ..).mp ok
  have actual := prefix_eq parts
  refine ⟨s, b, st, wire, rows, ⟨actual, adm, digest⟩, ?_⟩
  intro other h
  exact (roster_unique s (xs := []) (ys := []) (by rw [h.1.symm.trans actual])).1

/-- A successful *honest* generation writes the roster from its own
    witness. This holds for every emitter, without assuming completeness. -/
theorem made_rows {emit : Emit} {s : Statement} {w : Witness s} {b : Body}
    (made : make emit cfg s w = some b) : rosterPrefix s b = rosterBytes w.roster := by
  unfold make at made
  obtain ⟨_, _, rest⟩ := Option.bind_eq_some_iff.mp made
  obtain ⟨hs, _, rest⟩ := Option.bind_eq_some_iff.mp rest
  obtain ⟨out, _, rest⟩ := Option.bind_eq_some_iff.mp rest
  obtain ⟨x, framed, rest⟩ := Option.bind_eq_some_iff.mp rest
  obtain ⟨_, _, final⟩ := Option.bind_eq_some_iff.mp rest
  have same : x = b := Option.some.inj final
  subst b
  unfold frame at framed
  split at framed
  · cases framed
    exact prefix_eq (hs := hs) (tail := out) rfl
  · contradiction

/-- Build a proposed reply from a frame plus a separate vector. The vector
    must decode exactly. This adapter imposes size and framing checks only.
    Use `ValidReply` to check the result and `Accepts` to check the proof. -/
def assemble (r : Request) (data : Bytes) : Reply := do
  let s ← decodeStatement r.statement
  guard (1 ≤ s.seats.val ∧ s.seats.val ≤ 1024 ∧ r.proof.length ≤ cap)
  let (b, []) ← parse r.proof | none
  let roster ← (members s).complete (rosterPrefix s b)
  let signatures ← (slots s).complete data
  return (batch s).encode ⟨roster, signatures⟩

theorem assemble_exact {s : Statement} {w : Witness s} {b : Body}
    (size : 1 ≤ s.seats.val ∧ s.seats.val ≤ 1024) (fits : (encode b).length ≤ cap)
    (rows : rosterPrefix s b = rosterBytes w.roster) :
    assemble ⟨s.encode, encode b⟩ (fragment s w) = some ((batch s).encode w) := by
  have dec := (decode_iff s.encode s).mpr rfl
  have rm := ((members s).complete_iff _ w.roster).mpr (member_bytes ..).symm
  have rs := ((slots s).complete_iff (fragment s w) w.signatureAt).mpr rfl
  simp [assemble, dec, size.1, size.2, fits, roundtrip, rows, rm, rs]

/-- Given the *separate* signatures of an issued vote, the original
    witness (including every stake and key) can be reconstructed exactly.
    The existential statement has no algorithm for obtaining the fragment. -/
theorem issued_fragment {req : Request} (issued : Issuable candidate cfg req) :
    ∃ (s : Statement) (w : Witness s), req.statement = s.encode ∧ ValidFatPointer s w ∧
      (fragment s w).length = s.seats.val + 6656 * s.signers.card ∧
      assemble req (fragment s w) = some ((batch s).encode w) ∧
      ValidReply req.statement (assemble req (fragment s w)) := by
  obtain ⟨s, w, eq, valid, made, ok⟩ := issued
  have fact : some req.proof = Option.map encode (make Honest.emit cfg s w) := by
    simpa [proveBytes, candidate, system] using made
  cases gen : make Honest.emit cfg s w with
  | none => simp [gen] at fact
  | some b =>
    rw [gen, Option.map_some, Option.some.injEq] at fact
    have fits : (encode b).length ≤ cap := fact ▸ ok.2.2.1
    have r : req = ⟨s.encode, encode b⟩ := congrArg₂ Request.mk eq fact
    have rhs := assemble_exact valid.admission.size fits (made_rows gen)
    rw [← r] at rhs
    exact ⟨s, w, eq, valid, fragment_length valid, rhs, _, rhs,
      (check_iff ..).mpr ⟨s, w, eq, rfl, valid⟩⟩

/-- If an alleged opening uses other rows, the two rosters are different
    with the same digest. There is no assumption of digest injectivity and
    no inference that an opening equals the original signatures. -/
theorem opening_rows {req : Request} {reply : Reply} (ok : Accepts candidate cfg req)
    (valid : ValidReply req.statement reply) :
    ∃ (s : Statement) (b : Body) (r : Roster s) (w : Witness s),
      req.statement = s.encode ∧ req.proof = encode b ∧ rosterPrefix s b = rosterBytes r ∧
      Admissible s r ∧ rosterDigest r = s.rosterRoot ∧
      reply = some ((batch s).encode w) ∧ ValidFatPointer s w ∧
      ((w.roster = r ∧ assemble req (fragment s w) = reply) ∨
       (w.roster ≠ r ∧ rosterDigest w.roster = rosterDigest r)) := by
  obtain ⟨s, b, eq, wire, r, ⟨rows, adm, digest⟩, _⟩ := accepted_rows ok
  obtain ⟨bytes, rep, check⟩ := valid
  obtain ⟨t, w, st, rfl, good⟩ := (check_iff ..).mp check
  cases Statement.encode_injective (eq.symm.trans st)
  refine ⟨s, b, r, w, eq, wire, rows, adm, digest, rep, good, ?_⟩
  by_cases same : w.roster = r
  · have fits : (encode b).length ≤ cap := wire ▸ ok.2.2.1
    have rq : req = ⟨s.encode, encode b⟩ := congrArg₂ Request.mk eq wire
    rw [← same] at rows
    rw [rq, rep]
    exact Or.inl ⟨same, assemble_exact good.admission.size fits rows⟩
  · exact Or.inr ⟨same, good.commitment.trans digest.symm⟩

end FlatRelay.Payload
