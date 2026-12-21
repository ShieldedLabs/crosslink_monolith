module
public import CompactCaller

/-!
Full two-child recursion. This is the verifier relation to prove inside
the parent. Only the relay has the child proof bytes. All definitions
here use the exact enabled flat verifier, including each final opening.
-/

@[expose] public section
namespace Compact.Pair
open FlatSpec FlatContract FlatProtocol

structure Public where
  first : Bytes
  second : Bytes

structure Children where
  first : Bytes
  second : Bytes

/-- One child's complete standalone decision, in its original bytes. -/
def Child (c : Config) (s p : Bytes) : Prop :=
  Accepts candidate c ⟨s, p⟩

def Relation (c : Config) (s : Public) (p : Children) : Prop :=
  Child c s.first p.first ∧ Child c s.second p.second

/-- The ideal statement of the recursive proof. A recipient need not
    reconstruct or possess either witness. -/
def Claim (c : Config) (s : Public) : Prop := ∃ p, Relation c s p

def check (c : Config) (s : Public) (p : Children) : Bool :=
  verify c ⟨s.first, p.first⟩ && verify c ⟨s.second, p.second⟩

theorem child_iff (c : Config) (s p : Bytes) :
    verify c ⟨s, p⟩ = true ↔ Child c s p := verify_iff Honest.emit ..

theorem check_iff (c : Config) (s : Public) (p : Children) :
    check c s p = true ↔ Relation c s p := by
  simp only [check, Bool.and_eq_true, child_iff, Relation]

theorem same_statement_twice (c : Config) (s p : Bytes) :
    Relation c ⟨s, s⟩ ⟨p, p⟩ ↔ Child c s p := and_self_iff

/-- Public input accounting excludes the independently selected configuration
    and the parent proof. The two child lengths are independently bounded. -/
theorem lengths {c : Config} {s : Public} {p : Children} (ok : Relation c s p) :
    c = cfg ∧ s.first.length = 238 ∧ s.second.length = 238 ∧
    (s.first ++ s.second).length = 476 ∧ p.first.length ≤ cap ∧ p.second.length ≤ cap := by
  have a : s.first.length = 238 := ok.1.2.1
  have b : s.second.length = 238 := ok.2.2.1
  exact ⟨ok.1.1, a, b, by rw [List.length_append, a, b], ok.1.2.2.1, ok.2.2.2.1⟩

theorem ordered {c d : Config} {s t : Public} (a : Claim c s) (b : Claim d t)
    (bytes : s.first ++ s.second = t.first ++ t.second) : c = d ∧ s = t := by
  obtain ⟨ca, sa, _⟩ := lengths a.choose_spec
  obtain ⟨cb, ta, _⟩ := lengths b.choose_spec
  have first : s.first = t.first := by
    have h := congrArg (List.take 238) bytes
    change (s.first ++ s.second).take 238 = (t.first ++ t.second).take 238 at h
    have l : (s.first ++ s.second).take 238 = s.first := by rw [← sa, List.take_left]
    have r : (t.first ++ t.second).take 238 = t.first := by rw [← ta, List.take_left]
    exact l.symm.trans (h.trans r)
  have last : s.second = t.second := List.append_cancel_left (first ▸ bytes)
  exact ⟨ca.trans cb.symm, by cases s; cases t; simp_all⟩

def Admission (ctx : Caller) (st proof : Bytes) : Prop :=
  ∃ s : Statement, st = s.encode ∧ ctx.Matches s ∧ Eligible s ∧
    ∃! rows : Roster s,
      (proof.drop 12).take (56 * s.seats.val) = rosterBytes rows ∧
      rosterDigest rows = ctx.rosterRoot ∧ Admissible s rows

theorem child_admission {c : Config} {s p : Bytes} {ctx : Caller}
    (pin : ∃ t, ctx.read s = some t) (ok : Child c s p) :
    Admission ctx s p := pinned_admission (r := ⟨s, p⟩) ⟨pin, ok⟩

theorem both_admitted {c : Config} {s : Public} {p : Children} {a b : Caller}
    (first : ∃ x, a.read s.first = some x) (second : ∃ y, b.read s.second = some y)
    (ok : Relation c s p) : Admission a s.first p.first ∧ Admission b s.second p.second :=
  ⟨child_admission first ok.1, child_admission second ok.2⟩

/-- One canonical private witness. There is no trusted transcript, free
    selector for a skipped check, or child acceptance bit. -/
structure Opening where
  statement : Statement
  rows : Roster statement
  hints : Bytes
  tail : Bytes
  events : List Event

def Opening.payload (w : Opening) : Bytes := rosterBytes w.rows ++ w.hints ++ w.tail

def Opening.Valid (w : Opening) : Prop :=
  Admissible w.statement w.rows ∧
  rosterDigest w.rows = w.statement.rosterRoot ∧
  w.hints.length = 80 * w.statement.signers.card ∧
  12 + w.payload.length ≤ cap ∧
  transcript w.statement.signers.card
    (w.statement.encode ++ (rosterBytes w.rows ++ w.hints)) w.tail = some w.events ∧
  (Algebra.equations Algebra.tables (shape w.statement.signers.card)
    w.statement w.rows w.hints).run w.events = some ((), [])

def Opening.Matches (w : Opening) (st p : Bytes) : Prop :=
  st = w.statement.encode ∧ ∃ b, p = encode b ∧ b.2.val = w.payload

theorem child_opening (c : Config) (st p : Bytes) :
    Child c st p ↔ c = cfg ∧ ∃ w : Opening, w.Matches st p ∧ w.Valid := by
  unfold Child candidate
  rw [accepts]
  constructor
  · rintro ⟨rfl, capOK, s, b, rfl, _, rfl, r, hs, tail, es, adm, root, len, data, read, eqns⟩
    rw [frame_size, ← b.2.property, data] at capOK
    exact ⟨rfl, ⟨s, r, hs, tail, es⟩, ⟨rfl, b, rfl, data⟩,
      adm, root, len, capOK, read, eqns⟩
  · rintro ⟨rfl, w, ⟨rfl, b, rfl, data⟩, adm, root, len, bound, rd, eqns⟩
    refine ⟨rfl, ?_, w.statement, b, rfl,
      ⟨⟨adm.vote, adm.size.1, adm.size.2, adm.highBits⟩, adm.signers_nonempty⟩, rfl,
      w.rows, w.hints, w.tail, w.events, adm, root, len, data, rd, eqns⟩
    rw [frame_size, ← b.2.property, data]
    exact bound

/-- Every satisfying normalized opening has a standalone serialization.
    The recipient does not require that serialization. -/
theorem Opening.serializable (w : Opening) (ok : w.Valid) :
    ∃ p, Child cfg w.statement.encode p ∧ w.Matches w.statement.encode p := by
  have h := ok.2.2.2.1
  have small : w.payload.length < 256 ^ 4 := by unfold cap at h; omega
  let b : Body := ⟨⟨_, small⟩, w.payload, rfl⟩
  have matchWire : w.Matches w.statement.encode (encode b) := ⟨rfl, b, rfl, rfl⟩
  exact ⟨encode b, (child_opening ..).mpr ⟨rfl, w, matchWire, ok⟩, matchWire⟩

/-- Single-child interface for circuit refinement. -/
theorem normalized (c : Config) (st : Bytes) :
    (∃ p, Child c st p) ↔ c = cfg ∧ ∃ w : Opening, st = w.statement.encode ∧ w.Valid := by
  constructor
  · rintro ⟨p, ok⟩
    obtain ⟨rfl, w, ⟨same, _⟩, h⟩ := (child_opening ..).mp ok
    exact ⟨rfl, w, same, h⟩
  · rintro ⟨rfl, w, rfl, h⟩
    obtain ⟨p, ok, _⟩ := w.serializable h
    exact ⟨p, ok⟩

theorem claim_iff (c : Config) (s : Public) :
    Claim c s ↔ c = cfg ∧ ∃ a b : Opening, s.first = a.statement.encode ∧
      s.second = b.statement.encode ∧ a.Valid ∧ b.Valid := by
  constructor
  · rintro ⟨p, x, y⟩
    obtain ⟨rfl, a, sta, va⟩ := (normalized ..).mp ⟨_, x⟩
    obtain ⟨_, b, stb, vb⟩ := (normalized ..).mp ⟨_, y⟩
    exact ⟨rfl, a, b, sta, stb, va, vb⟩
  · rintro ⟨rfl, a, b, sta, stb, va, vb⟩
    obtain ⟨x, hx⟩ := (normalized cfg s.first).mpr ⟨rfl, a, sta, va⟩
    obtain ⟨y, hy⟩ := (normalized cfg s.second).mpr ⟨rfl, b, stb, vb⟩
    exact ⟨⟨x, y⟩, hx, hy⟩

open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot Portable
variable {K T : Type} {k : RustRoster.Kernel K T} {rel : T → List Event → Prop}

theorem translated (laws : Laws k rel) (v f : Usize) (args s p t q : Slice U8) :
    RustRoster.check_children k v f args s p t q ⦃ yes =>
      yes = true ↔ Relation (config v f args) ⟨bytes s, bytes t⟩ ⟨bytes p, bytes q⟩ ⦄ := by
  unfold RustRoster.check_children
  apply spec_bind (driver laws v f args s p)
  intro hit eq
  rw [← check_iff]
  simp only [check, ← eq]
  split
  · rename_i valid
    apply spec_mono (driver laws v f args t q)
    intro yes out
    simp [valid, out]
  · rename_i invalid
    simp [spec_ok, invalid]

theorem mixed (v f : Usize) (args s p t q : Slice U8) :
    RustRoster.check_children leanKernel v f args s p t q ⦃ yes =>
      yes = true ↔ Relation (config v f args) ⟨bytes s, bytes t⟩ ⟨bytes p, bytes q⟩ ⦄ :=
  translated lean_laws v f args s p t q

end Compact.Pair
