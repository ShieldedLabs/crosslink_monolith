module

public import FlatRouting

/-!
# M3-08. The bitmap can change

Earlier checked requests for the identical vote and ordered roster may
contain different subsets of signatures. Use only the exposed classical
bytes. Check the full vote, literal public rows including stakes, and
each selected key. The target is checked anew against the application
relation. No access to an external signing log is assumed.
-/

@[expose] public section
namespace FlatOrigin.Selection
open FlatSpec FlatContract FlatRelay

structure Piece where
  key : Octets 48
  bytes : Signature

def splitRows {t : Statement} (w : Witness t) : List Piece :=
  (List.finRange t.seats.val).filterMap fun i =>
    (w.signatureAt i).map fun σ => ⟨(w.roster i).key, σ⟩

theorem split_iff {t : Statement} (w : Witness t) (p : Piece) :
    p ∈ splitRows w ↔
      ∃ i, w.signatureAt i = some p.bytes ∧ (w.roster i).key = p.key := by
  simp only [splitRows, List.mem_filterMap, List.mem_finRange, true_and]
  constructor
  · rintro ⟨i, eq⟩
    obtain ⟨σ, same, rfl⟩ := Option.map_eq_some_iff.mp eq
    exact ⟨i, same, rfl⟩
  · rintro ⟨i, σ, key⟩
    exact ⟨i, by rw [σ, Option.map_some, key]⟩

variable (s : Statement) (rows : Roster s)

/-- Only decode inputs the recorder has already checked. Pool entries
    cannot be admitted by comparing two roster commitments alone. -/
def pieces (b : Input) : List Piece :=
  match Disclosed.decode b.statement b.batch with
  | none => []
  | some ⟨t, w⟩ =>
    if voteWire t.vote = voteWire s.vote ∧ rosterBytes w.roster = rosterBytes rows
    then splitRows w else []

def pool (xs : List Notice) : List Piece := (entries xs).flatMap (pieces s rows)

def FromCall (past : List Event) (p : Piece) : Prop :=
  ∃ b y, ∃ (t : Statement) (w : Witness t), Event.call .managed b y ∈ past ∧
    b.opening = some ⟨t, w⟩ ∧ t.vote = s.vote ∧ rosterBytes w.roster = rosterBytes rows ∧
    ∃ i, w.signatureAt i = some p.bytes ∧ (w.roster i).key = p.key

theorem pool_iff (past : List Event) (p : Piece) :
    p ∈ pool s rows (past.map observe) ↔ FromCall s rows past p := by
  rw [pool, List.mem_flatMap]
  constructor
  · rintro ⟨b, mem, part⟩
    obtain ⟨ok, y, prior⟩ := (entry_iff ..).mp mem
    obtain ⟨⟨t, w⟩, opened⟩ := (valid_iff b).mp ok
    obtain ⟨st, raw, valid⟩ := (opening_iff ..).mp opened
    have decode := (Disclosed.decode_exact t b.statement b.batch w).mpr
      ⟨st, valid.admission.size, raw⟩
    simp only [pieces, decode] at part
    split at part
    · rename_i aligned
      exact ⟨b, y, t, w, prior, opened, voteWire.injective aligned.1, aligned.2, (split_iff ..).mp part⟩
    · contradiction
  · rintro ⟨b, y, t, w, prior, opened, vote, same, row⟩
    obtain ⟨st, raw, valid⟩ := (opening_iff ..).mp opened
    have decode := (Disclosed.decode_exact t b.statement b.batch w).mpr
      ⟨st, valid.admission.size, raw⟩
    have mem := (entry_iff past b).mpr ⟨(valid_iff b).mpr ⟨_, opened⟩, y, prior⟩
    exact ⟨b, mem, by simp [pieces, decode, vote, same, split_iff, row]⟩

theorem genuine {past : List Event} {p : Piece} (h : FromCall s rows past p) :
    Signed s.vote p.key p.bytes := by
  obtain ⟨_, _, t, w, _, opened, vote, _, i, sig, key⟩ := h
  have checked := ((opening_iff ..).mp opened).2.2.signatures i
  rw [SignatureAt, sig] at checked
  rw [← vote, ← key]
  exact checked.2

def pick (ps : List Piece) (k : Octets 48) : Option Signature :=
  (ps.find? fun p => decide (p.key = k)).map Piece.bytes

def build (ps : List Piece) : Witness s where
  roster := rows
  signatureAt i := if s.selected i.val then pick ps (rows i).key else none

/-- Existence of an earlier, permitted and checked signature for each
    individual target key. Different keys may come from different calls. -/
def Available (past : List Event) : Prop :=
  ∀ i : Fin s.seats.val, s.selected i.val = true →
    ∃ p, FromCall s rows past p ∧ p.key = (rows i).key

theorem pick_iff (ps : List Piece) (k : Octets 48) :
    (∃ σ, pick ps k = some σ) ↔ ∃ p ∈ ps, p.key = k := by
  unfold pick
  cases h : ps.find? (fun p => decide (p.key = k)) with
  | none =>
    have miss := List.find?_eq_none.mp h
    simp only [decide_eq_true_eq] at miss
    simpa using miss
  | some p =>
    have matchKey := of_decide_eq_true (List.find?_some (p := fun p : Piece => decide (p.key = k)) h)
    exact iff_of_true ⟨_, rfl⟩ ⟨p, List.mem_of_find?_eq_some h, matchKey⟩

theorem picked {past : List Event} {k : Octets 48} {σ : Signature}
    (h : pick (pool s rows (past.map observe)) k = some σ) : Signed s.vote k σ := by
  obtain ⟨p, found, rfl⟩ := Option.map_eq_some_iff.mp h
  have mem := List.mem_of_find?_eq_some found
  have same : p.key = k := of_decide_eq_true (List.find?_some (p := fun p : Piece => decide (p.key = k)) found)
  rw [← same]
  exact genuine s rows ((pool_iff ..).mp mem)

/-- No assumptions about the origin of the target or the order in which
    its bitmap was selected. The target roster must itself be admitted. -/
theorem build_iff (past : List Event) (admit : Admissible s rows)
    (root : rosterDigest rows = s.rosterRoot) :
    ValidFatPointer s (build s rows (pool s rows (past.map observe))) ↔
      Available s rows past := by
  constructor
  · intro valid i yes
    have signed := valid.signatures i
    simp only [SignatureAt, build, yes, ↓reduceIte] at signed
    have someSig : ∃ σ, pick (pool s rows (past.map observe)) (rows i).key = some σ := by
      split at signed
      · simp at signed
      · rename_i σ eq
        exact ⟨_, eq⟩
    obtain ⟨p, mem, key⟩ := (pick_iff ..).mp someSig
    exact ⟨p, (pool_iff ..).mp mem, key⟩
  · intro avail
    refine ⟨admit, root, ?_⟩
    intro i
    by_cases yes : s.selected i.val = true
    · obtain ⟨p, h, key⟩ := avail i yes
      have possible := (pick_iff (pool s rows (past.map observe)) (rows i).key).mpr
        ⟨p, (pool_iff ..).mpr h, key⟩
      obtain ⟨σ, eq⟩ := possible
      simp only [SignatureAt, build, yes, ↓reduceIte, eq]
      exact ⟨trivial, picked s rows eq⟩
    · simp [SignatureAt, build, yes]

end FlatOrigin.Selection
