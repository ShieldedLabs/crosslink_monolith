module
public import RustDecode
public import Pilot.Read
public import PilotBridge
public import RosterEncoding

/-!
Exact v5 public statement decoding. Every 238-byte input has fields.
These statements concern parsing and byte agreement, not vote validity.
-/
@[expose] public section
namespace Compact.Portable.ReaderDecode
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec

set_option maxHeartbeats 1000000

def bitmapBytes (bitmap : Std.Array U32 32#usize) : Bytes :=
  bitmap.val.flatMap fun w => littleEndian 4 w.val

structure Matches (f : RustDecode.Fields) (s : Statement) : Prop where
  namespaceId : bytes f.«namespace».to_slice = s.vote.namespaceId.val
  tfcHash : bytes f.tfc_hash.to_slice = s.vote.tfcHash.val
  height : f.height.val = s.vote.height.val
  round : f.round.val = s.vote.round.val
  seats : f.seats.val = s.seats.val
  bitmap : bitmapBytes f.bitmap = s.bitmap.val
  rosterRoot : bytes f.roster.to_slice = s.rosterRoot.val

private theorem word (ws : List U32) (i : Nat) (hi : i < ws.length) :
    RosterSpec.read (ws.flatMap fun w => littleEndian 4 w.val) (4*i) 4 = ws[i].val := by
  induction ws generalizing i with
  | nil => simp at hi
  | cons x xs ih =>
    cases i with
    | zero =>
      simp only [RosterSpec.read,List.flatMap_cons,Nat.mul_zero,List.drop_zero,
        List.take_append_of_le_length (show 4 ≤ (littleEndian 4 x.val).length by simp),
        List.take_of_length_le (show (littleEndian 4 x.val).length ≤ 4 by simp),List.getElem_cons_zero]
      apply littleEndian_read
      change x.val < 2^32
      exact x.hBounds
    | succ j =>
      have e : 4*j.succ = (littleEndian 4 x.val).length + 4*j := by simp; omega
      simp only [RosterSpec.read,List.flatMap_cons,e,← List.drop_drop,List.drop_left,
        List.getElem_cons_succ]
      exact ih j (by simpa using hi)

/-- The native representation and the independent bitmap select the same
    position for every representable roster index. -/
theorem bitmap_selected (f : RustDecode.Fields) (s : Statement) (h : Matches f s)
    (i : Nat) (hi : i < 1024) :
    (f.bitmap.val[i/32]'(by rw [f.bitmap.property]; scalar_tac)).val.testBit (i%32) =
      s.selected i := by
  have bound : i/32 < f.bitmap.val.length := by rw [f.bitmap.property]; scalar_tac
  have decoded := word f.bitmap.val (i/32) bound
  change RosterSpec.read (bitmapBytes f.bitmap) _ _ = _ at decoded
  rw [h.bitmap] at decoded
  have bit := PilotBridge.read_bit s.bitmap.val (4*(i/32)) 4 (i%32/8) (i%8) (by omega) (by omega)
  rw [show 8*(i%32/8)+i%8 = i%32 by omega, show 4*(i/32)+i%32/8 = i/8 by omega] at bit
  rw [← decoded, bit]
  rfl

/-- Full correspondence between Aeneas's bit-vector conversion and the
    independent little-endian definition for an arbitrary byte list. -/
theorem from_le (xs : List U8) :
    (BitVec.fromLEBytes (xs.map U8.bv)).toNat =
      RosterSpec.le (xs.map fun x => UInt8.ofBitVec x.bv) := by
  let raw := xs.map fun x => UInt8.ofBitVec x.bv
  change _ = RosterSpec.le raw
  have len : raw.length = xs.length := List.length_map _
  apply Nat.eq_of_testBit_eq
  intro i
  by_cases hi : i < 8 * xs.length
  · have inBounds : i < 8 * (xs.map U8.bv).length := by simpa
    have bit := BitVec.fromLEBytes_getElem (xs.map U8.bv) i inBounds
    rw [BitVec.getElem_eq_testBit_toNat,List.getElem_map] at bit
    have rd := PilotBridge.read_bit raw 0 raw.length (i/8) (i%8) (by omega) (by omega)
    rw [show 8*(i/8)+i%8=i by omega, Nat.zero_add, RosterSpec.read,
      List.drop_zero,List.take_length] at rd
    rw [bit,rd]
    simp only [Pilot.byte,raw,List.getElem?_map,
      List.getElem?_eq_getElem (show i/8 < xs.length by omega),Option.map_some,Option.getD_some]
    rfl
  · have low := RosterSpec.le_lt raw
    rw [len, show 256 = 2^8 by decide,← pow_mul] at low
    rw [BitVec.testBit_toNat_eq_false _ _ (by simp; omega),
      Nat.testBit_lt_two_pow (Nat.lt_of_lt_of_le low (Nat.pow_le_pow_right (by decide) (by omega)))]

theorem block (n : Usize) (raw : Slice U8) (start : Usize)
    (fits : start.val + n.val ≤ raw.val.length) :
    RustDecode.block n raw start ⦃ a =>
      bytes a.to_slice = ((bytes raw).drop start.val).take n.val ⦄ := by
  unfold RustDecode.block
  step as ⟨s,back,hs,hb⟩
  step as ⟨stop,he⟩
  step as ⟨part,hp,hl⟩
  have length : part.val.length = n.val := by simp only [Slice.length] at hl; omega
  have size : s.length = part.length := by simp [hs,length]
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 s part size)
  intro result eq
  rw [spec_ok,eq,hb]
  simp only [bytes,Array.to_slice,Slice.from_val,Array.from_slice_val _ part length,
    hp,List.slice,he,Nat.add_sub_cancel_left,List.map_take,List.map_drop]

theorem le16 (x : Std.Array U8 2#usize) :
    (core.num.U16.from_le_bytes x).val = RosterSpec.le (bytes x.to_slice) := by
  simp only [core.num.U16.from_le_bytes, UScalar.val, BitVec.toNat_cast, from_le,
    bytes, Array.val_to_slice]

theorem le32 (x : Std.Array U8 4#usize) :
    (core.num.U32.from_le_bytes x).val = RosterSpec.le (bytes x.to_slice) := by
  simp only [core.num.U32.from_le_bytes, UScalar.val, BitVec.toNat_cast, from_le,
    bytes, Array.val_to_slice]

theorem le64 (x : Std.Array U8 8#usize) :
    (core.num.U64.from_le_bytes x).val = RosterSpec.le (bytes x.to_slice) := by
  simp only [core.num.U64.from_le_bytes, UScalar.val, BitVec.toNat_cast, from_le,
    bytes, Array.val_to_slice]

private theorem wordBytes (x : Std.Array U8 4#usize) :
    littleEndian 4 (core.num.U32.from_le_bytes x).val = bytes x.to_slice := by
  rw [le32]
  have size : (bytes x.to_slice).length = 4 := by simp
  exact congrArg Subtype.val ((unsigned 4).apply_symm_apply ⟨bytes x.to_slice,size⟩)

/-- A prefix of the native bitmap array encodes exactly these input bytes. -/
def copied (raw : Slice U8) (ws : Std.Array U32 32#usize) (i : Nat) : Prop :=
  (ws.val.take i).flatMap (fun x => littleEndian 4 x.val) =
    ((bytes raw).drop 78).take (4*i)

private theorem store (raw : Slice U8) (ws : Std.Array U32 32#usize) (i : Usize)
    (old : copied raw ws i.val) (hi : i.val < 32) (a : Std.Array U8 4#usize)
    (read : bytes a.to_slice = ((bytes raw).drop (78+4*i.val)).take 4) :
    copied raw (ws.set i (core.num.U32.from_le_bytes a)) (i.val+1) := by
  unfold copied at *
  rw [Array.set_val_eq, List.take_succ_eq_append_getElem (by simp [hi]),
    List.getElem_set_self, List.take_set_of_le (Nat.le_refl _), List.flatMap_append,
    old, show 4*(i.val+1) = 4*i.val + 4 by omega, List.take_add, List.drop_drop]
  simp only [List.flatMap_cons,List.flatMap_nil,List.append_nil,wordBytes,read]

theorem bitmap_loop (raw : Slice U8) (length : raw.val.length = 238)
    (ws : Std.Array U32 32#usize) (i : Usize)
    (bound : i.val ≤ 32) (old : copied raw ws i.val) :
    RustDecode.bitmap_loop raw ws i ⦃ out =>
      bitmapBytes out = ((bytes raw).drop 78).take 128 ⦄ := by
  rw [RustDecode.bitmap_loop]
  split
  · have hi : i.val < 32 := by scalar_tac
    step as ⟨off,hoff⟩
    step as ⟨start,hs⟩
    apply spec_bind (block 4#usize raw start (by scalar_tac))
    intro a read
    simp only [lift,bind_ok]
    apply spec_bind (Array.update_spec ws i (core.num.U32.from_le_bytes a) (by simp [hi]))
    rintro updated rfl
    step as ⟨next,hn⟩
    have eq : next.val = i.val+1 := by scalar_tac
    apply bitmap_loop raw length _ next (by omega)
    rw [eq]
    apply store raw ws i old hi a
    simpa [hs,hoff] using read
  · have done : i.val = 32 := by scalar_tac
    rw [spec_ok]
    unfold copied at old
    rw [done,List.take_of_length_le (by simp)] at old
    exact old
termination_by 32 - i.val
decreasing_by scalar_tac

theorem bitmap (raw : Slice U8) (length : raw.val.length = 238) :
    RustDecode.bitmap raw ⦃ out => bitmapBytes out = ((bytes raw).drop 78).take 128 ⦄ := by
  unfold RustDecode.bitmap
  exact bitmap_loop raw length _ _ (by scalar_tac) (by simp [copied])

/-- Re-encode the extracted fields in the independent field order. -/
def encode (f : RustDecode.Fields) : Bytes :=
  bytes f.«namespace».to_slice ++ (bytes f.tfc_hash.to_slice ++
  (littleEndian 8 f.height.val ++ (littleEndian 4 f.round.val ++
  (littleEndian 2 f.seats.val ++ (bitmapBytes f.bitmap ++ bytes f.roster.to_slice)))))

theorem Matches.encode_eq {f : RustDecode.Fields} {s : Statement} (h : Matches f s) :
    encode f = s.encode := by
  rw [encode,h.namespaceId,h.tfcHash,h.height,h.round,h.seats,h.bitmap,h.rosterRoot,
    statement_bytes,voteWire_bytes]
  simp only [List.append_assoc]

private theorem layout (s : Statement) :
    s.encode.take 32 = s.vote.namespaceId.val ∧
    (s.encode.drop 32).take 32 = s.vote.tfcHash.val ∧
    RosterSpec.le ((s.encode.drop 64).take 8) = s.vote.height.val ∧
    RosterSpec.le ((s.encode.drop 72).take 4) = s.vote.round.val ∧
    RosterSpec.le ((s.encode.drop 76).take 2) = s.seats.val ∧
    (s.encode.drop 78).take 128 = s.bitmap.val ∧
    (s.encode.drop 206).take 32 = s.rosterRoot.val := by
  let tail := littleEndian 2 s.seats.val ++ (s.bitmap.val ++ s.rosterRoot.val)
  let afterHash := littleEndian 8 s.vote.height.val ++ (littleEndian 4 s.vote.round.val ++ tail)
  have first : s.encode = s.vote.namespaceId.val ++ (s.vote.tfcHash.val ++ afterHash) := by
    simp only [statement_bytes,voteWire_bytes,List.append_assoc,afterHash,tail]
  have a : s.encode.drop 32 = s.vote.tfcHash.val ++ afterHash := by
    rw [first,List.drop_left' s.vote.namespaceId.property]
  have b : s.encode.drop 64 = afterHash := by
    rw [show 64 = 32 + 32 by rfl, ← List.drop_drop, a, List.drop_left' s.vote.tfcHash.property]
  have c : s.encode.drop 72 = littleEndian 4 s.vote.round.val ++ tail := by
    rw [show 72 = 64 + 8 by rfl, ← List.drop_drop,b]
    exact List.drop_left' (littleEndian_length ..)
  have d : s.encode.drop 76 = tail := by
    rw [show 76 = 72 + 4 by rfl, ← List.drop_drop,c]
    exact List.drop_left' (littleEndian_length ..)
  have e : s.encode.drop 78 = s.bitmap.val ++ s.rosterRoot.val := by
    rw [show 78 = 76 + 2 by rfl, ← List.drop_drop,d]
    exact List.drop_left' (littleEndian_length ..)
  have f : s.encode.drop 206 = s.rosterRoot.val := by
    rw [show 206 = 78 + 128 by rfl, ← List.drop_drop,e,List.drop_left' s.bitmap.property]
  refine ⟨?_,?_,?_,?_,?_,?_,?_⟩
  · rw [first, List.take_left' s.vote.namespaceId.property]
  · rw [a,List.take_left' s.vote.tfcHash.property]
  · rw [b]
    unfold afterHash
    rw [List.take_left' (littleEndian_length ..)]
    exact littleEndian_read s.vote.height.isLt
  · rw [c,List.take_left' (littleEndian_length ..)]
    exact littleEndian_read s.vote.round.isLt
  · rw [d]
    unfold tail
    rw [List.take_left' (littleEndian_length ..)]
    exact littleEndian_read s.seats.isLt
  · rw [e,List.take_left' s.bitmap.property]
  · rw [f,List.take_of_length_le (by rw [s.rosterRoot.property])]

theorem statement_encoded (raw : Slice U8) (s : Statement) (input : bytes raw = s.encode) :
    RustDecode.statement raw ⦃ out => ∃ f, out = some f ∧ Matches f s ⦄ := by
  have length := congrArg List.length input
  rw [bytes_length,Statement.encode_length] at length
  simp only [RustDecode.statement,RustDecode.BYTES]
  split
  · scalar_tac
  obtain ⟨ns,hash,height,round,seats,bits,root⟩ := layout s
  apply spec_bind (block 32#usize raw 0#usize (by scalar_tac))
  intro n hn
  apply spec_bind (block 32#usize raw 32#usize (by scalar_tac))
  intro t ht
  apply spec_bind (block 8#usize raw 64#usize (by scalar_tac))
  intro h hh
  simp only [lift,bind_ok]
  apply spec_bind (block 4#usize raw 72#usize (by scalar_tac))
  intro r hr
  apply spec_bind (block 2#usize raw 76#usize (by scalar_tac))
  intro a ha
  apply spec_bind (bitmap raw length)
  intro b hb
  apply spec_bind (block 32#usize raw 206#usize (by scalar_tac))
  intro z hz
  rw [spec_ok]
  refine ⟨_,rfl,?_⟩
  constructor
  · rw [hn,input]
    change (s.encode.drop 0).take 32 = _
    rw [List.drop_zero]
    exact ns
  · rw [ht,input]
    exact hash
  · rw [le64,hh,input]
    exact height
  · rw [le32,hr,input]
    exact round
  · rw [le16,ha,input]
    exact seats
  · rw [hb,input]
    exact bits
  · rw [hz,input]
    exact root

/-- On every representable slice, rejection is exactly a length error.
    Otherwise all seven fields agree with the independent decoder and
    reconstruct the exact original bytes. -/
theorem statement_exact (raw : Slice U8) :
    RustDecode.statement raw ⦃ out =>
      (out = none ↔ (bytes raw).length ≠ 238) ∧
      ∀ s, decodeStatement (bytes raw) = some s ↔
        ∃ f, out = some f ∧ Matches f s ∧ encode f = bytes raw ⦄ := by
  by_cases size : (bytes raw).length = 238
  · let s := statementWire.symm ⟨bytes raw,size⟩
    have decoded : decodeStatement (bytes raw) = some s := by
      rw [decodeStatement,dite_eq_left size]
    have input := (decode_iff _ _).mp decoded
    apply spec_mono (statement_encoded raw s input)
    rintro out ⟨f,rfl,m⟩
    refine ⟨by simp [size],?_⟩
    intro t
    constructor
    · intro accepted
      have same := Option.some.inj (accepted.symm.trans decoded)
      subst t
      exact ⟨f,rfl,m,m.encode_eq.trans input.symm⟩
    · rintro ⟨g,_,w,e⟩
      exact (decode_iff _ _).mpr (e.symm.trans w.encode_eq)
  · have rejected := (decode_none_iff _).mpr size
    rw [bytes_length] at size
    simp only [RustDecode.statement,RustDecode.BYTES]
    split
    · simp [size,rejected]
    · scalar_tac

theorem rejected_iff (raw : Slice U8) :
    RustDecode.statement raw ⦃ out =>
      out = none ↔ decodeStatement (bytes raw) = none ⦄ := by
  apply spec_mono (statement_exact raw)
  intro out h
  exact h.1.trans (decode_none_iff _).symm

/-- Every 238-byte list is representable and yields exactly the specified
    fields, even if a subsequent admission check rejects the statement. -/
theorem every_statement (bs : Bytes) (size : bs.length = 238) :
    ∃ raw : Slice U8, bytes raw = bs ∧
      RustDecode.statement raw ⦃ out => ∃ f s,
        out = some f ∧ decodeStatement bs = some s ∧ Matches f s ∧ encode f = bs ⦄ := by
  let raw : Slice U8 := .from (bs.map (fun x => (⟨x.toBitVec⟩ : U8)))
    (by simp only [List.length_map,size]; scalar_tac)
  have input : bytes raw = bs := by simp [raw,bytes,Function.comp_def]
  let s := statementWire.symm ⟨bs,size⟩
  have decoded : decodeStatement bs = some s := by rw [decodeStatement,dite_eq_left size]
  have same := (decode_iff bs s).mp decoded
  refine ⟨raw,input,?_⟩
  apply spec_mono (statement_encoded raw s (input.trans same))
  rintro out ⟨f,eq,h⟩
  exact ⟨f,s,eq,decoded,h,h.encode_eq.trans same.symm⟩

end Compact.Portable.ReaderDecode
