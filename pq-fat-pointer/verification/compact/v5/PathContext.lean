module
public import PathCheck
public import RosterTree
import all TapeDigest

/-! Exact signer ordering, hint association and reconstruction of the
    inputs used by the independent signature wiring plan. -/
@[expose] public section
namespace Compact.Portable.PathReader
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol PathWords PathCount

set_option maxHeartbeats 1200000
set_option maxRecDepth 2048

private def pieces : Nat → Bytes → List Nat
  | 0, _ => []
  | n+1, bs => low 8 bs :: pieces n (bs.drop 8)

private theorem roundtrip (n : Nat) (bs : Bytes) (sz : bs.length = 8*n) :
    (pieces n bs).flatMap (littleEndian 8) = bs := by
  induction n generalizing bs with
  | zero =>
    have e : bs = [] := List.eq_nil_of_length_eq_zero (by omega)
    simp [pieces, e]
  | succ n ih =>
    rw [pieces, List.flatMap_cons, TapeDigest.word_roundtrip bs (by omega),
      ih (bs.drop 8) (by rw [List.length_drop]; omega), List.take_append_drop]

def recover (p : Path) : Bytes × Bytes :=
  (p.key.flatMap (littleEndian 8), (p.digest ++ p.messages.flatten).flatMap (littleEndian 8))

theorem recover_decode (key hint : Bytes) (hk : key.length = 48) (hh : hint.length = 80) :
    recover (decode key hint) = (key, hint) := by
  have pk : keyWords key = pieces 6 key := by
    simp only [keyWords, pieces, List.drop_drop]
  have slot : digestWords hint ++ (messageWords hint).flatten = pieces 10 hint := by
    simp only [digestWords, messageWords, pieces, List.drop_drop, List.flatten_cons,
      List.flatten_nil, List.cons_append, List.nil_append]
  simp only [recover, decode, pk, slot, roundtrip 6 key hk, roundtrip 10 hint hh]

/-- Exactly the row/hint pairs consumed by Algebra.linkMap, before any
    downstream circuit arithmetic. The ordinal is the selected rank. -/
def inputs (i : Input) : List (Bytes × Bytes) :=
  (seats i.s).zipIdx.map fun (j,k) =>
    ((i.r j).key.val, ((bytes i.hints).drop (80*k)).take 80)

def expected (i : Input) : List Path := (inputs i).map fun (pk,hint) => decode pk hint

theorem expected_count (i : Input) : (expected i).length = i.s.signers.card := by
  simp [expected, inputs, cardinality]

theorem recover_expected (i : Input) : (expected i).map recover = inputs i := by
  unfold expected inputs
  rw [List.map_map, List.map_map]
  apply List.map_congr_left
  rintro ⟨j,k⟩ mem
  apply recover_decode _ _ (i.r j).key.property
  have lt : k < i.s.signers.card := by
    simpa [cardinality] using List.snd_lt_of_mem_zipIdx mem
  rw [List.length_take, List.length_drop, i.count]
  omega

theorem member (s : Statement) (r : Roster s) (j : Fin s.seats.val) :
    keyWords ((rosterBytes r).drop (56*j.val)) = keyWords (r j).key.val := by
  have key : ((rosterBytes r).drop (56*j.val)).take 48 = (r j).key.val := by
    have e := congrArg (List.take 48) (Tree.individual s r j)
    have left := List.take_left (l₁ := (r j).key.val) (l₂ := littleEndian 8 (r j).stake.val)
    rw [(r j).key.property] at left
    rw [List.take_take, Member.leafInput, left] at e
    exact e
  rw [← key_prefix, key]

theorem ordered (i : Input) :
    model (bytes i.rows) (bytes i.hints) ((seats i.s).map Fin.val) 0 = expected i := by
  rw [i.roster]
  unfold model expected inputs
  rw [List.zipIdx_map, List.map_map, List.map_map]
  apply List.map_congr_left
  rintro ⟨j,k⟩ _
  simp [decode, member, digest_prefix, messages_prefix]

/-- An admitted context suffices for every preflight check. Row selection
    uses the translated u32 bitmap and no hypothesis about hint contents. -/
theorem admitted {S : Type} (sink : RustPaths.Sink S) (view : S → List Path)
    (push : Appends sink view) (out : S) (i : Input) (f : RustDecode.Fields)
    (matchFields : ReaderDecode.Matches f i.s) (n : Usize) (hn : n.val = f.seats.val) :
    RustPaths.read sink out n f.bitmap i.rows i.hints ⦃ result =>
      result.1 = .Ok () ∧ view result.2 = view out ++ expected i ⦄ := by
  have size := i.admissible.size
  have eq : marked f.bitmap 0 n.val = (seats i.s).map Fin.val := by
    rw [hn, matchFields.seats, enumerate f i.s matchFields size.2]
  have good : reject n.val i.rows.val.length i.hints.val.length
      (marked f.bitmap 0 n.val).length = none := by
    rw [accepts, eq, List.length_map, cardinality, hn, matchFields.seats,
      ← bytes_length i.rows, ← bytes_length i.hints, i.roster, roster_length, i.count]
    exact ⟨size.1, size.2, rfl, Finset.card_pos.mpr i.admissible.signers_nonempty, rfl⟩
  apply spec_mono (success sink view push out n f.bitmap i.rows i.hints good)
  intro result h
  rw [eq, ordered] at h
  exact h

/-- Composition of the translated statement parser and path reader with
    an executable list sink. Context admission remains a caller check. -/
def readContext (st rows hints : Slice U8) : Result (Option (List Path)) := do
  let parsed ← RustDecode.statement st
  match parsed with
  | none => ok none
  | some f => do
    let n ← lift (UScalar.cast .Usize f.seats)
    let (status, paths) ← RustPaths.read adapter [] n f.bitmap rows hints
    match status with
    | .Err _ => ok none
    | .Ok () => ok (some paths)

theorem readContext_eq (i : Input) :
    readContext i.st i.rows i.hints ⦃ result => result = some (expected i) ⦄ := by
  unfold readContext
  apply spec_bind (ReaderDecode.statement_encoded i.st i.s i.statement)
  rintro _ ⟨f,rfl,hf⟩
  dsimp only
  apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
  intro n hn
  apply spec_bind (admitted adapter id appends [] i f hf n hn)
  rintro ⟨status,paths⟩ ⟨eq, hp⟩
  change status = .Ok () at eq
  change paths = [] ++ expected i at hp
  simp [eq, hp, spec_ok]

def plan (identity : Bytes) (args : Bytes × Bytes) : Algebra.Plan :=
  ((Algebra.signature identity args.1 args.2).run {}).2

/-- Reading the words and reconstructing their bytes preserves every
    independent signature plan in order. This compares inputs to the Lean
    plan builder. Rust wiring and the native identity remain separate. -/
theorem plans (i : Input) :
    readContext i.st i.rows i.hints ⦃ result =>
      ∃ paths, result = some paths ∧ paths.length = i.s.signers.card ∧
        paths.map recover = inputs i ∧
        paths.map (plan i.s.vote.identity.val ∘ recover) =
          (seats i.s).zipIdx.map fun (j,k) =>
            ((Algebra.signature i.s.vote.identity.val (i.r j).key.val
              (((bytes i.hints).drop (80*k)).take 80)).run {}).2 ⦄ := by
  apply spec_mono (readContext_eq i)
  intro result h
  refine ⟨expected i, h, expected_count i, recover_expected i, ?_⟩
  rw [← List.map_map, recover_expected, inputs, List.map_map]
  rfl

end Compact.Portable.PathReader
