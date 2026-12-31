module
public import ReaderDecode
import all TapeBufferReader

/-!
Typed projection from the seven translated fields to a public statement.
It neither reparses the original bytes nor tests vote validity. The Rust
struct literal at the adapter boundary is compared separately by tests.
-/
@[expose] public section
namespace Compact.Portable.TypedStatement
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec ReaderDecode
set_option maxHeartbeats 850000

def octets32 (a : Std.Array U8 32#usize) : Octets 32 :=
  ⟨bytes a.to_slice, by rw [bytes_length,Array.to_slice,Slice.from_val,a.property];rfl⟩

theorem bitmap_size (ws : List U32) :
    (ws.flatMap fun w => littleEndian 4 w.val).length = 4 * ws.length := by
  induction ws with
  | nil => rfl
  | cons w ws ih =>
    rw [List.flatMap_cons,List.length_append,littleEndian_length,ih,List.length_cons]
    omega

def toStatement (f : RustDecode.Fields) : Statement where
  vote := ⟨octets32 f.«namespace»,octets32 f.tfc_hash,
    ⟨f.height.val,f.height.hBounds⟩,⟨f.round.val,f.round.hBounds⟩⟩
  seats := ⟨f.seats.val,f.seats.hBounds⟩
  bitmap := ⟨bitmapBytes f.bitmap, by unfold bitmapBytes; rw [bitmap_size,f.bitmap.property];rfl⟩
  rosterRoot := octets32 f.roster

theorem fields (f : RustDecode.Fields) : Matches f (toStatement f) :=
  ⟨rfl,rfl,rfl,rfl,rfl,rfl,rfl⟩

theorem exact_fields {f : RustDecode.Fields} {s : Statement} :
    toStatement f = s ↔ Matches f s := by
  constructor
  · rintro rfl; exact fields f
  · intro eq
    apply statementWire.injective
    exact Subtype.ext ((fields f).encode_eq.symm.trans eq.encode_eq)

def decode (raw : Slice U8) : Result (Option Statement) := do
  let out ← RustDecode.statement raw
  ok (out.map toStatement)

theorem decode_eq (raw : Slice U8) :
    decode raw = ok (decodeStatement (bytes raw)) := by
  obtain ⟨out,result,same⟩ := TapeBufferReader.found (statement_exact raw)
  rw [decode,result,bind_ok]
  cases h : decodeStatement (bytes raw) with
  | none =>
    rw [same.1.mpr ((decode_none_iff _).mp h)]
    rfl
  | some s =>
    obtain ⟨f,rfl,matchFields,_⟩ := (same.2 s).mp h
    rw [Option.map_some,exact_fields.mpr matchFields]

theorem bitmap_agrees (f : RustDecode.Fields) (i : Nat) (hi : i < 1024) :
    (f.bitmap.val[i / 32]'(by rw [f.bitmap.property]; scalar_tac)).val.testBit (i % 32) =
      (toStatement f).selected i :=
  bitmap_selected f _ (fields f) i hi

end Compact.Portable.TypedStatement
