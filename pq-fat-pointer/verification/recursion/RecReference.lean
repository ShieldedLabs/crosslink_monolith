module

public import RecFrame

/-!
An executable reader for the recursive envelope. All size and roster
checks run before accepting the split. No child or parent cryptographic
verification takes place here. Only the correspondence proofs use the
writer and the declarative grammar.
-/

@[expose] public section
namespace RecursiveV3.Reader
open FlatSpec

def cut (n : Nat) (bs : Bytes) : Option (Bytes × Bytes) :=
  if n ≤ bs.length then some (bs.take n, bs.drop n) else none

def flag : Bytes → Option (Bool × Bytes)
  | [] => none
  | b :: rest =>
    if b = 0 then some (false, rest)
    else if b = 1 then some (true, rest)
    else none

def length32 (bs : Bytes) : Option (Nat × Bytes) := do
  let (size, rest) ← cut 4 bs
  return (RosterSpec.le size, rest)

def one (slots : Nat) (bs : Bytes) : Option (Record × Bytes) := do
  let (reuse, buf) ← flag bs
  let (n, contents) ← length32 buf
  if n ≤ cap then
    let (payload, after) ← cut n contents
    let (scalars, rest) ← cut (24 * slots) after
    return (⟨reuse, payload, scalars⟩, rest)
  else none

def readRecords (slots : Nat) : Nat → Bytes → Option (List Record × Bytes)
  | 0, bs => some ([], bs)
  | count + 1, bs => do
    let (r, next) ← one slots bs
    let (rs, rest) ← readRecords slots count next
    return (r :: rs, rest)

def restoreOne (first : Option Bytes) (size : Nat) (r : Record) : Option Part := do
  let full ← if r.reuse then do
      let roster ← first
      if roster.length = size then some (roster ++ r.payload) else none
    else some r.payload
  if size ≤ full.length ∧ full.length ≤ cap then some ⟨full, r.scalars⟩ else none

def restore : Option Bytes → List Nat → List Record → Option (List Part)
  | _, [], [] => some []
  | first, n :: ns, r :: rs => do
    let p ← restoreOne first n r
    let saved := match first with
      | some old => old
      | none => p.reduction.take n
    let ps ← restore (some saved) ns rs
    return p :: ps
  | _, _, _ => none

def read (slots : Nat) (ns : List Nat) (bs : Bytes) : Option Envelope := do
  let (header, data) ← cut 8 bs
  if header = tag then
    let (records, tail) ← readRecords slots ns.length data
    if tail.length ≤ cap then
      let parts ← restore none ns records
      return ⟨records, parts, tail⟩
    else none
  else none

theorem cut_iff (n : Nat) (bs xs rest : Bytes) :
    cut n bs = some (xs, rest) ↔ xs.length = n ∧ bs = xs ++ rest := by
  constructor
  · unfold cut
    split
    · rename_i h
      rintro e
      cases e
      exact ⟨by simp [Nat.min_eq_left h], (List.take_append_drop ..).symm⟩
    · simp
  · rintro ⟨rfl, rfl⟩
    simp [cut]

theorem flag_iff (bs : Bytes) (b : Bool) (rest : Bytes) :
    flag bs = some (b, rest) ↔ bs = (if b then 1 else 0) :: rest := by
  cases bs with
  | nil => simp [flag]
  | cons x xs =>
    by_cases h : x = 0
    · cases b <;> simp [flag, h]
    · cases b <;> by_cases g : x = 1 <;> simp [flag, h, g]

theorem length32_iff (bs : Bytes) (n : Nat) (rest : Bytes) :
    length32 bs = some (n, rest) ↔ n < 256 ^ 4 ∧ bs = littleEndian 4 n ++ rest := by
  simp only [length32, Option.bind_eq_bind, Option.bind_eq_some_iff, Prod.exists, cut_iff,
    pure, Option.some.injEq, Prod.mk.injEq]
  constructor
  · rintro ⟨l, xs, ⟨hl, rfl⟩, rfl, rfl⟩
    have h : RosterSpec.le l < 256 ^ 4 := by simpa [hl] using RosterSpec.le_lt l
    have e : l = littleEndian 4 (RosterSpec.le l) :=
      (RosterSpec.le_injective (hl.trans (littleEndian_length ..).symm)).mp
        (littleEndian_read h).symm
    exact ⟨h, congrArg (· ++ xs) e⟩
  · rintro ⟨h, rfl⟩
    exact ⟨_, _, ⟨littleEndian_length .., rfl⟩, littleEndian_read h, rfl⟩

theorem one_iff (slots : Nat) (bs : Bytes) (r : Record) (rest : Bytes) :
    one slots bs = some (r, rest) ↔ Record.Fits slots r ∧ bs = r.wire ++ rest := by
  constructor
  · simp only [one, Option.bind_eq_bind, Option.bind_eq_some_iff, Prod.exists, flag_iff, length32_iff]
    rintro ⟨b, buf, rfl, n, contents, ⟨_, rfl⟩, hr⟩
    split at hr
    · rename_i bound
      simp only [Option.bind_eq_some_iff, Prod.exists, cut_iff,
        pure, Option.some.injEq, Prod.mk.injEq] at hr
      rcases hr with ⟨payload, after, ⟨rfl, rfl⟩, scalars, rest, ⟨hs, rfl⟩, rfl, rfl⟩
      exact ⟨⟨bound, hs⟩, by simp [Record.wire]⟩
    · contradiction
  · rintro ⟨⟨hn, hs⟩, rfl⟩
    have h : r.payload.length < 256 ^ 4 := lt_of_le_of_lt hn (by decide : cap < 256 ^ 4)
    have f := (flag_iff _ r.reuse (littleEndian 4 r.payload.length ++
      (r.payload ++ (r.scalars ++ rest)))).mpr rfl
    have l := (length32_iff _ r.payload.length (r.payload ++ (r.scalars ++ rest))).mpr ⟨h, rfl⟩
    have p := (cut_iff r.payload.length _ r.payload (r.scalars ++ rest)).mpr ⟨rfl, rfl⟩
    have s := (cut_iff (24 * slots) _ r.scalars rest).mpr ⟨hs, rfl⟩
    simp [one, Record.wire, f, l, p, s, hn]

theorem records_iff (slots count : Nat) (bs : Bytes) (rs : List Record) (rest : Bytes) :
    readRecords slots count bs = some (rs, rest) ↔
      rs.length = count ∧ (∀ r ∈ rs, Record.Fits slots r) ∧ bs = rs.flatMap Record.wire ++ rest := by
  induction count generalizing bs rs with
  | zero => cases rs <;> simp [readRecords]
  | succ count ih =>
    constructor
    · rw [readRecords]
      intro h
      obtain ⟨⟨r, buf⟩, a, h⟩ := Option.bind_eq_some_iff.mp h
      obtain ⟨⟨xs, tail⟩, b, h⟩ := Option.bind_eq_some_iff.mp h
      cases h
      obtain ⟨hr, rfl⟩ := (one_iff ..).mp a
      obtain ⟨hlen, hxs, rfl⟩ := (ih ..).mp b
      exact ⟨by simp [hlen], List.forall_mem_cons.mpr ⟨hr, hxs⟩, by simp⟩
    · cases rs with
      | nil => simp
      | cons r rs =>
        rintro ⟨hn, h, rfl⟩
        obtain ⟨hr, hxs⟩ := List.forall_mem_cons.mp h
        have first := (one_iff slots _ r (rs.flatMap Record.wire ++ rest)).mpr ⟨hr, rfl⟩
        have next := (ih _ rs).mpr ⟨Nat.succ.inj hn, hxs, rfl⟩
        simp [readRecords, first, next]

theorem restoreOne_iff (first : Option Bytes) (n : Nat) (r : Record) (p : Part) :
    restoreOne first n r = some p ↔ Represents first n r p := by
  rcases r with ⟨b, xs, values⟩
  rcases p with ⟨ys, zs⟩
  cases first <;> cases b <;>
    simp [restoreOne, Represents] <;>
    grind

theorem restore_iff (first : Option Bytes) (ns : List Nat) (rs : List Record) (ps : List Part) :
    restore first ns rs = some ps ↔ Restores first ns rs ps := by
  constructor
  · induction ns generalizing first rs ps with
    | nil =>
      cases rs with
      | nil => intro h; cases h; exact .nil first
      | cons => simp [restore]
    | cons n ns ih =>
      cases rs with
      | nil => simp [restore]
      | cons r rs =>
        intro h
        rw [restore] at h
        obtain ⟨p, a, h⟩ := Option.bind_eq_some_iff.mp h
        obtain ⟨tail, b, h⟩ := Option.bind_eq_some_iff.mp h
        cases h
        refine .cons ((restoreOne_iff ..).mp a) (ih _ _ _ ?_)
        cases first <;> exact b
  · intro h
    induction h with
    | nil => rfl
    | @cons first n ns r rs p ps a _ ih =>
      have h := (restoreOne_iff ..).mpr a
      cases first <;> simp [restore, h, firstAfter] at ih ⊢ <;> simp [ih]

/-- This is an exact characterization on arbitrary byte lists, including
truncations and malformed lengths, for the caller's dimensions. -/
theorem read_iff (slots : Nat) (ns : List Nat) (bs : Bytes) (e : Envelope) :
    read slots ns bs = some e ↔ Framed slots ns bs e := by
  constructor
  · intro h
    unfold read at h
    obtain ⟨⟨header, raw⟩, a, h⟩ := Option.bind_eq_some_iff.mp h
    dsimp only at h
    split at h
    · rename_i ht
      subst header
      obtain ⟨⟨rs, tail⟩, b, h⟩ := Option.bind_eq_some_iff.mp h
      dsimp only at h
      split at h
      · rename_i bound
        obtain ⟨parts, c, h⟩ := Option.bind_eq_some_iff.mp h
        cases h
        obtain ⟨_, rfl⟩ := (cut_iff ..).mp a
        obtain ⟨hn, hfit, rfl⟩ := (records_iff ..).mp b
        exact ⟨hn, hfit, (restore_iff ..).mp c, bound, by simp [recordsWire]⟩
      · contradiction
    · contradiction
  · rcases e with ⟨rs, ps, tail⟩
    rintro ⟨hn, hfit, hrestore, bound, rfl⟩
    have a := (cut_iff 8 _ tag (rs.flatMap Record.wire ++ tail)).mpr ⟨rfl, rfl⟩
    have b := (records_iff slots ns.length _ rs tail).mpr ⟨hn, hfit, rfl⟩
    have c := (restore_iff none ns rs ps).mpr hrestore
    change tail.length ≤ cap at bound
    simp [read, recordsWire, a, b, c, bound]

theorem unique {slots : Nat} {ns : List Nat} {bs : Bytes} {a b : Envelope}
    (ha : Framed slots ns bs a) (hb : Framed slots ns bs b) : a = b :=
  Option.some.inj (((read_iff ..).mpr ha).symm.trans ((read_iff ..).mpr hb))

theorem rejected (slots : Nat) (ns : List Nat) (bs : Bytes) :
    read slots ns bs = none ↔ ¬ ∃ e, Framed slots ns bs e := by
  simp only [← read_iff]
  cases read slots ns bs <;> simp

theorem roundtrip {slots : Nat} {ns : List Nat} {ps : List Part} {body : Bytes}
    (h : Ready slots ns ps) (ok : body.length ≤ cap) :
    read slots ns (write ns ps body) = some ⟨writeRecords none ns ps, ps, body⟩ :=
  (read_iff ..).mpr (framed_write h ok)

theorem raw_prefix {slots : Nat} {ns : List Nat} {bs : Bytes} {e : Envelope}
    (h : read slots ns bs = some e) :
    bs.take (bs.length - e.body.length) = recordsWire e.records := by
  rw [((read_iff ..).mp h).2.2.2.2]
  simp

/-- Equal preimages bind every ordered public input and restored child.
The parent proof body is intentionally outside the seed. -/
theorem bound_inputs {p q slots : Nat} {a b : List Statement} {u v : Bytes}
    {e f : Envelope} (ha : Supported p a.length) (hb : Supported q b.length)
    (ra : read slots (sizes a) u = some e) (rb : read slots (sizes b) v = some f)
    (h : seedBytes p a (u.take (u.length - e.body.length)) =
         seedBytes q b (v.take (v.length - f.body.length))) :
    p = q ∧ a = b ∧ e.records = f.records ∧ e.parts = f.parts := by
  rw [raw_prefix ra, raw_prefix rb] at h
  obtain ⟨rfl, rfl, eq⟩ := seed_injective ha hb h
  obtain ⟨he, fe, se, _⟩ := (read_iff ..).mp ra
  obtain ⟨hf, ff, sf, _⟩ := (read_iff ..).mp rb
  have stripped (rs : List Record) (ps : List Part) (hn : rs.length = (sizes a).length)
      (fits : ∀ r ∈ rs, Record.Fits slots r) (ok : Restores none (sizes a) rs ps) :
      Framed slots (sizes a) (recordsWire rs) ⟨rs, ps, []⟩ :=
    ⟨hn, fits, ok, Nat.zero_le _, (List.append_nil _).symm⟩
  have e' := stripped _ _ he fe se
  rw [eq] at e'
  have both := unique e' (stripped _ _ hf ff sf)
  have r := congrArg Envelope.records both
  have s := congrArg Envelope.parts both
  exact ⟨rfl, rfl, r, s⟩

end RecursiveV3.Reader
