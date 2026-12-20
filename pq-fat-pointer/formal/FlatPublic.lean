module

public import FlatBitmap
public import FlatMasks

/-!
# Public statement screening and the caller's responsibility

Only the vote fields, advertised roster size and signer bitmap enter
the structural test. A separate comparison with the caller's context
checks the exact vote, length, ordered root and optional expected mask.
Neither test verifies a proof or authenticates the source of a context.
-/

@[expose] public section
namespace FlatContract
open FlatSpec

/-- Check all 1,024 wire bits, independently of the advertised length.
    No roster, hash, proof data or signing history is needed here. -/
def screen (s : Statement) : Bool :=
  s.vote.height.val != 0 && s.vote.round.val.testBit 31 &&
  decide (1 ≤ s.seats.val) && decide (s.seats.val ≤ 1024) &&
  (List.range 1024).all (fun i => !s.selected i || decide (i < s.seats.val)) &&
  (List.range 1024).any (fun i => s.selected i)

theorem screen_iff (s : Statement) : screen s = true ↔ ValidHeader s ∧ s.signers.Nonempty := by
  simp only [screen, Bool.and_eq_true, bne_iff_ne, decide_eq_true_eq, List.all_eq_true,
    List.any_eq_true, List.mem_range, Bool.or_eq_true, Bool.not_eq_true']
  constructor
  · rintro ⟨⟨⟨⟨⟨height, vote⟩, lo⟩, hi⟩, clean⟩, i, within, selected⟩
    have valid : ∀ i < 1024, s.selected i = true → i < s.seats.val :=
      fun j hj marked => (clean j hj).resolve_left (by simp [marked])
    refine ⟨⟨⟨height, vote⟩, lo, hi, valid⟩, ⟨i, valid i within selected⟩, ?_⟩
    exact Finset.mem_filter.mpr ⟨Finset.mem_univ _, selected⟩
  · rintro ⟨⟨⟨height, vote⟩, lo, hi, clean⟩, i, marked⟩
    refine ⟨⟨⟨⟨⟨height, vote⟩, lo⟩, hi⟩, ?_⟩, i.val, i.isLt.trans_le hi, ?_⟩
    · intro j hj
      by_cases yes : s.selected j = true
      · exact Or.inr (clean j hj yes)
      · exact Or.inl (by simp [yes])
    · exact (Finset.mem_filter.mp marked).2

theorem screen_valid {s : Statement} {w : Witness s} (ok : ValidFatPointer s w) :
    screen s = true :=
  (screen_iff _).mpr ⟨header_of_valid ok, ok.admission.signers_nonempty⟩

/-- This is an exact feasibility test when the roster is free to vary.
    No permission to choose a different authoritative root is implied. -/
theorem screen_possible (s : Statement) : screen s = true ↔
    ∃ (t : Statement) (w : Witness t), t.vote = s.vote ∧ t.seats = s.seats ∧
      t.bitmap = s.bitmap ∧ ValidFatPointer t w :=
  (screen_iff _).trans (MaskExample.possible_iff _).symm

/-- Consensus supplies the vote and the authoritative roster length
    and root. A caller who also knows the desired bitmap can pin it. -/
structure Caller where
  vote : Vote
  seats : Unsigned 2
  rosterRoot : Octets 32
  bitmap : Option (Octets 128)

namespace Caller

def fixed (s : Statement) : Caller := ⟨s.vote, s.seats, s.rosterRoot, some s.bitmap⟩

def submitted (s : Statement) : Caller := ⟨s.vote, s.seats, s.rosterRoot, none⟩

variable (ctx : Caller) (s : Statement)

def Matches : Prop := s.vote = ctx.vote ∧ s.seats = ctx.seats ∧ s.rosterRoot = ctx.rosterRoot ∧
  ∀ mask, ctx.bitmap = some mask → s.bitmap = mask

theorem fixed_iff (t : Statement) : (fixed s).Matches t ↔ t = s := by
  cases s
  cases t
  simp [Matches, fixed, and_comm]

theorem submitted_iff (t : Statement) : (submitted s).Matches t ↔
    t.vote = s.vote ∧ t.seats = s.seats ∧ t.rosterRoot = s.rosterRoot := by
  simp [Matches, submitted]

def compare : Bool :=
  decide (voteWire s.vote = voteWire ctx.vote) && decide (s.seats = ctx.seats) &&
    decide (s.rosterRoot = ctx.rosterRoot) &&
    match ctx.bitmap with
    | some mask => decide (s.bitmap = mask)
    | none => true

theorem compare_iff : ctx.compare s = true ↔ ctx.Matches s := by
  cases ctx with
  | mk _ _ _ mask =>
    cases mask <;> simp [compare, Matches, voteWire.injective.eq_iff, and_assoc]

/-- Read the actual statement once. A caller must still pass the same
    bytes to a verifier and pin its configuration independently. -/
def read (st : Bytes) : Option Statement := do
  let decoded ← decodeStatement st
  if screen decoded && ctx.compare decoded then some decoded else none

theorem read_iff (st : Bytes) : ctx.read st = some s ↔
    st = s.encode ∧ ValidHeader s ∧ s.signers.Nonempty ∧ ctx.Matches s := by
  rw [← decode_iff]
  unfold read
  cases h : decodeStatement st with
  | none => simp
  | some t =>
    change (if screen t && ctx.compare t then some t else none) = some s ↔ _
    simp only [Option.some.injEq]
    split
    · rename_i ok
      rw [Bool.and_eq_true, screen_iff, compare_iff] at ok
      simp only [Option.some.injEq]
      constructor
      · rintro rfl
        exact ⟨rfl, ok.1.1, ok.1.2, ok.2⟩
      · exact fun h => h.1
    · rename_i no
      simp only [reduceCtorEq, false_iff]
      rintro ⟨rfl, header, selected, pins⟩
      rw [Bool.and_eq_true] at no
      exact no ⟨(screen_iff _).mpr ⟨header, selected⟩, (compare_iff ..).mpr pins⟩

theorem valid {w : Witness s} (ok : ValidFatPointer s w) :
    ctx.read s.encode = some s ↔ ctx.Matches s := by
  simp only [read_iff, header_of_valid ok, ok.admission.signers_nonempty, true_and]

/-- If the verifier accepts, only the pins can still prevent the
    caller's statement reader from returning the actual statement. -/
theorem accepted_iff {S : System} {c : Config} (r : Request) :
    (ctx.read r.statement = some s ∧ Accepts S c r) ↔
    (r.statement = s.encode ∧ ctx.Matches s ∧ Accepts S c r) := by
  rw [read_iff]
  constructor
  · rintro ⟨⟨bytes, _, _, pins⟩, h⟩
    exact ⟨bytes, pins, h⟩
  · rintro ⟨bytes, pins, h⟩
    obtain ⟨t, ⟨same, ok⟩, _⟩ := accepts_header S c h
    have e := Statement.encode_injective (same.symm.trans bytes)
    subst t
    exact ⟨⟨bytes, ok.1, ok.2, pins⟩, h⟩

/-- With the bitmap supplied by the submitter, the observed bitmap is
    unique and the complete public bytes must match the caller's record. -/
theorem bitmap_iff (record : SigningRecord) {S : System} {c : Config} (x : Submission) :
    (∃ t, (submitted record.expected).read x.request.statement = some t ∧ Accepts S c x.request) ↔
    ∃! mask, (record.withBitmap mask).authority.Delivered S c x := by
  simp only [accepted_iff, submitted_iff]
  constructor
  · rintro ⟨t, bytes, ⟨v, n, root⟩, ok⟩
    have same : t = (record.withBitmap t.bitmap).expected := by
      cases t
      simp_all only [SigningRecord.withBitmap]
    have encoded := bytes.trans (congrArg Statement.encode same)
    refine ⟨t.bitmap, ⟨encoded, ok⟩, ?_⟩
    intro mask used
    exact congrArg Statement.bitmap (Statement.encode_injective (used.1.symm.trans encoded))
  · rintro ⟨mask, ⟨bytes, ok⟩, _⟩
    exact ⟨(record.withBitmap mask).expected, bytes, ⟨rfl, rfl, rfl⟩, ok⟩

theorem fixed_delivery (record : SigningRecord) {S : System} {c : Config} (x : Submission) :
    (∃ t, (fixed record.expected).read x.request.statement = some t ∧ Accepts S c x.request) ↔
      record.authority.Delivered S c x := by
  simp only [accepted_iff, fixed_iff, Authority.Delivered]
  constructor
  · rintro ⟨_, bytes, rfl, ok⟩
    exact ⟨bytes, ok⟩
  · rintro ⟨bytes, ok⟩
    exact ⟨record.expected, bytes, rfl, ok⟩

end Caller

end FlatContract
