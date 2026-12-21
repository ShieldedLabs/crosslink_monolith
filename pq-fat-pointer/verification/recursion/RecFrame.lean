module

public import FlatStatement

/-!
# v3 recursive certificate grammar

A record is the transmitted representation. A part is the child prefix after
restoring any reference to the first roster, together with its projection bytes.
The opaque suffix goes to a separate parent proof verifier. Decoding the
envelope alone cannot establish acceptance.
-/

@[expose] public section
namespace RecursiveV3
open FlatSpec

def tag : Bytes := [67, 76, 66, 51, 77, 82, 48, 51] -- CLB3MR03
def cap : Nat := 1048576

def Supported (rate arity : Nat) : Prop :=
  1 ≤ rate ∧ rate ≤ 4 ∧ 2 ≤ arity ∧ arity ≤ 8

structure Record where
  reuse : Bool
  payload : Bytes
  scalars : Bytes
  deriving DecidableEq, Repr

structure Part where
  reduction : Bytes
  scalars : Bytes
  deriving DecidableEq, Repr

def Record.Fits (slots : Nat) (r : Record) : Prop :=
  r.payload.length ≤ cap ∧ r.scalars.length = 24 * slots

def Record.wire (r : Record) : Bytes :=
  (if r.reuse then 1 else 0) ::
    (littleEndian 4 r.payload.length ++ (r.payload ++ r.scalars))

def recordsWire (rs : List Record) : Bytes := tag ++ rs.flatMap Record.wire

/-- The same tagged raw records are hashed for both inline and shared rosters.
Only the reader restores a reference. -/
def seedBytes (rate : Nat) (statements : List Statement) (records : Bytes) : Bytes :=
  UInt8.ofNat rate :: UInt8.ofNat statements.length ::
    (statements.flatMap (fun s => littleEndian 8 s.encode.length ++ s.encode) ++
      (littleEndian 8 records.length ++ records))

def sizes (ss : List Statement) : List Nat := ss.map fun s => s.seats.val * 52

/-- The first roster is fixed for the entire certificate. A later inline
roster never changes the target of subsequent references. -/
def firstAfter (first : Option Bytes) (size : Nat) (p : Part) : Bytes :=
  first.getD (p.reduction.take size)

/-- This is a structural check only. Child admission still has to check
the roster against that child's independently supplied public statement. -/
def Represents (first : Option Bytes) (size : Nat) (r : Record) (p : Part) : Prop :=
  p.scalars = r.scalars ∧ size ≤ p.reduction.length ∧ p.reduction.length ≤ cap ∧
    if r.reuse then
      ∃ base, first = some base ∧ base.length = size ∧ p.reduction = base ++ r.payload
    else p.reduction = r.payload

inductive Restores : Option Bytes → List Nat → List Record → List Part → Prop where
  | nil (first) : Restores first [] [] []
  | cons {first size ns r rs p ps} :
      Represents first size r p →
      Restores (some (firstAfter first size p)) ns rs ps →
      Restores first (size :: ns) (r :: rs) (p :: ps)

/-- The caller fixes the number of child records and the number of
nonfinal scalar slots. The body of the parent lies after the last slot. -/
structure Envelope where
  records : List Record
  parts : List Part
  body : Bytes

def Framed (slots : Nat) (ns : List Nat) (wire : Bytes) (e : Envelope) : Prop :=
  e.records.length = ns.length ∧ (∀ r ∈ e.records, Record.Fits slots r) ∧
  Restores none ns e.records e.parts ∧ e.body.length ≤ cap ∧
  wire = recordsWire e.records ++ e.body

def Ready (slots : Nat) (ns : List Nat) (ps : List Part) : Prop :=
  List.Forall₂ (fun n p => n ≤ p.reduction.length ∧ p.reduction.length ≤ cap ∧
    p.scalars.length = 24 * slots) ns ps

/-- Honest compression is optional in the grammar. The writer chooses it
only for exact matches of length and contents with the very first roster. -/
def chooseRecord (first : Option Bytes) (size : Nat) (p : Part) : Record :=
  match first with
  | some base =>
    if base.length = size ∧ p.reduction.take size = base then
      ⟨true, p.reduction.drop size, p.scalars⟩
    else ⟨false, p.reduction, p.scalars⟩
  | none => ⟨false, p.reduction, p.scalars⟩

def writeRecords : Option Bytes → List Nat → List Part → List Record
  | first, n :: ns, p :: ps =>
    chooseRecord first n p :: writeRecords (some (firstAfter first n p)) ns ps
  | _, _, _ => []

def write (ns : List Nat) (ps : List Part) (body : Bytes) : Bytes :=
  recordsWire (writeRecords none ns ps) ++ body

theorem represents_write (first : Option Bytes) (n : Nat) (p : Part)
    (h : n ≤ p.reduction.length) (capOk : p.reduction.length ≤ cap) :
    Represents first n (chooseRecord first n p) p := by
  cases first with
  | none => simp [Represents, chooseRecord, h, capOk]
  | some first =>
    simp only [chooseRecord]
    split
    · rename_i e
      exact ⟨rfl, h, capOk, first, rfl, e.1, by change p.reduction = first ++ p.reduction.drop n; rw [← e.2, List.take_append_drop]⟩
    · simp [Represents, h, capOk]

theorem write_spec {slots : Nat} {ns : List Nat} {ps : List Part} (h : Ready slots ns ps)
    (first : Option Bytes) :
    Restores first ns (writeRecords first ns ps) ps ∧
    (∀ r ∈ writeRecords first ns ps, Record.Fits slots r) ∧
    (writeRecords first ns ps).length = ns.length := by
  induction h generalizing first with
  | nil => exact ⟨.nil first, by simp [writeRecords], rfl⟩
  | @cons n p ns ps hp _ ih =>
    obtain ⟨rest, fits, len⟩ := ih (some (firstAfter first n p))
    rw [writeRecords]
    refine ⟨.cons (represents_write first n p hp.1 hp.2.1) rest, ?_, by simp [len]⟩
    intro r hr
    rcases List.mem_cons.mp hr with eq | mem
    · subst r
      cases first with
      | none => exact ⟨hp.2.1, hp.2.2⟩
      | some first =>
        simp only [chooseRecord]
        split
        · exact ⟨by simpa [List.length_drop] using
            Nat.le_trans (Nat.sub_le p.reduction.length n) hp.2.1, hp.2.2⟩
        · exact ⟨hp.2.1, hp.2.2⟩
    · exact fits _ mem

theorem framed_write {slots : Nat} {ns : List Nat} {ps : List Part} {body : Bytes}
    (h : Ready slots ns ps) (ok : body.length ≤ cap) :
    Framed slots ns (write ns ps body) ⟨writeRecords none ns ps, ps, body⟩ := by
  obtain ⟨restore, fits, len⟩ := write_spec h none
  exact ⟨len, fits, restore, ok, rfl⟩

private theorem byte_inj {a b : Nat} (ha : a < 256) (hb : b < 256)
    (e : UInt8.ofNat a = UInt8.ofNat b) : a = b := by
  have h := congrArg UInt8.toNat e
  change a % 256 = b % 256 at h
  simpa only [Nat.mod_eq_of_lt ha, Nat.mod_eq_of_lt hb] using h

private theorem split_statements {a b : List Statement} {u v : Bytes}
    (n : a.length = b.length)
    (e : a.flatMap (fun s => littleEndian 8 s.encode.length ++ s.encode) ++ u =
      b.flatMap (fun s => littleEndian 8 s.encode.length ++ s.encode) ++ v) :
    a = b ∧ u = v := by
  induction a generalizing b with
  | nil =>
    cases b with
    | nil => exact ⟨rfl, e⟩
    | cons => simp at n
  | cons x a ih =>
    cases b with
    | nil => simp at n
    | cons y b =>
      simp only [List.flatMap_cons, List.append_assoc, Statement.encode_length] at e
      have h := List.append_cancel_left e
      obtain ⟨eq, rest⟩ := List.append_inj h (by simp)
      obtain ⟨rfl, rfl⟩ := ih (Nat.succ.inj n) (by simpa only [Statement.encode_length] using rest)
      exact ⟨congrArg (· :: a) (Statement.encode_injective eq), rfl⟩

/-- Separation of the actual bytes **before** hashing. This makes no
assumption that the keyed hash is injective. -/
theorem seed_injective {p q : Nat} {a b : List Statement} {u v : Bytes}
    (ha : Supported p a.length) (hb : Supported q b.length)
    (h : seedBytes p a u = seedBytes q b v) :
    p = q ∧ a = b ∧ u = v := by
  unfold Supported at ha hb
  simp only [seedBytes, List.cons.injEq] at h
  have arity := byte_inj (by omega) (by omega) h.2.1
  obtain ⟨statements, rest⟩ := split_statements arity h.2.2
  exact ⟨byte_inj (by omega) (by omega) h.1, statements,
    List.append_inj_right rest (by simp)⟩

theorem record_limit {slots : Nat} {rs : List Record} (small : slots ≤ 5)
    (fits : ∀ r ∈ rs, Record.Fits slots r) :
    (rs.flatMap Record.wire).length ≤ rs.length * 1048701 := by
  induction rs with
  | nil => simp
  | cons r rs ih =>
    obtain ⟨hr, hs⟩ := fits r (by simp)
    have ht := ih (fun x hx => fits x (by simp [hx]))
    unfold cap at hr
    rw [List.flatMap_cons, List.length_append, Record.wire]
    simp only [List.length_cons, List.length_append, littleEndian_length]
    omega

/-- The 1 MiB cap is local to each reduction and the parent body. -/
theorem frame_limit {slots : Nat} {ns : List Nat} {bs : Bytes} {e : Envelope}
    (h : Framed slots ns bs e) (small : slots ≤ 5) (arity : ns.length ≤ 8) :
    (recordsWire e.records).length ≤ 8389616 ∧ bs.length ≤ 9438192 := by
  obtain ⟨hn, fits, _, bound, rfl⟩ := h
  have hr := record_limit small fits
  have ht : tag.length = 8 := rfl
  unfold cap at bound
  simp only [recordsWire, List.length_append]
  omega

end RecursiveV3
