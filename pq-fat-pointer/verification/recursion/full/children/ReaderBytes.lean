module
public import ReaderSqueeze

@[expose] public section
namespace RustFullReader
open Aeneas Aeneas.Std Result
open FlatSpec HistoricalProtocol
open NamedRoster.Recursion.Transcript (circuitBytes slotBuffer selected zeroSlot xof)
open HistoricalCompact.Portable.TapeSponge (Valid)

def wordBytes (words : List U64) : Bytes :=
  words.flatMap (fun x => littleEndian 8 x.val)

def bytesSponge (r : Reader) : Sponge :=
  ⟨wordBytes r.cv.val,r.pending.val.map (fun slot => wordBytes slot.val)⟩

theorem bytesValid (r : Reader) (width : r.pending.val.length ≤ 4) : Valid (bytesSponge r) := by
  have slotSize (x : Slot) : (wordBytes x.val).length = 32 := by
    unfold wordBytes
    rw [flatMap_length (fun a : U64 => littleEndian 8 a.val) _ 8 (fun a => littleEndian_length 8 a.val)]
    rw [show x.val.length = 4 from x.property]
  constructor
  · simp only [bytesSponge,slotSize]
  · simpa [bytesSponge] using width
  · intro s belongs
    obtain ⟨x,_,rfl⟩ := List.mem_map.mp belongs
    exact slotSize x

theorem zeroWords (n : Nat) : wordBytes (List.replicate n 0#u64) = List.replicate (8*n) 0 := by
  induction n with
  | zero => rfl
  | succ n ih =>
    rw [wordBytes,List.replicate_succ,List.flatMap_cons,Nat.mul_succ,Nat.add_comm,List.replicate_add]
    change List.replicate 8 0 ++ wordBytes (List.replicate n 0#u64) = _
    rw [ih]

theorem slotBytes (r : Reader) (width : r.pending.val.length ≤ 4) :
    wordBytes (frameWords r.cv r.pending.val) = (slotBuffer (bytesSponge r)).flatten := by
  unfold frameWords wordBytes bytesSponge slotBuffer zeroSlot
  simp only [List.flatMap_append,List.flatten_append,List.flatten_cons,
    List.length_map]
  have pad : 8*(24-4*(r.pending.val.length+1)) = 32*(5-r.pending.val.length) := by omega
  have zeros (n : Nat) : (List.replicate n (List.replicate 32 (0 : UInt8))).flatten =
      List.replicate (32*n) 0 := by
    induction n with
    | zero => rfl
    | succ n ih =>
      rw [List.replicate_succ,List.flatten_cons,ih,Nat.mul_succ,Nat.add_comm,List.replicate_add]
  rw [zeros]
  change _ ++ _ ++ wordBytes _ = _
  rw [zeroWords,pad]
  rw [List.flatMap_assoc]
  rfl

theorem squeezeBytes (r : Reader) (width : r.pending.val.length ≤ 4) :
    wordBytes ((frameWords r.cv r.pending.val).take (8*(r.pending.val.length/2+1))) =
      circuitBytes (bytesSponge r) := by
  unfold circuitBytes selected
  let f := fun x : U64 => littleEndian 8 x.val
  let slots := slotBuffer (bytesSponge r)
  have w : ∀ x ∈ slots, (x : Bytes).length = 32 := by
    have v := bytesValid r width
    intro x h
    simp only [slots,slotBuffer,List.mem_append,List.mem_cons,List.mem_replicate] at h
    rcases h with (rfl | h) | ⟨_, h⟩
    · exact v.chain
    · exact v.width _ h
    · simp [h,zeroSlot]
  have takeFlat : (slots.take (2*(r.pending.val.length/2+1))).flatten =
      slots.flatten.take (64*(r.pending.val.length/2+1)) := by
    simp only [List.flatten_eq_flatMap]
    rw [flatMap_take id _ 32 w]
    congr 1
    omega
  have pendingLength : (bytesSponge r).slots.length = r.pending.val.length := by simp [bytesSponge]
  rw [pendingLength,takeFlat,← slotBytes r width]
  change ((frameWords r.cv r.pending.val).take (8*(r.pending.val.length/2+1))).flatMap f = _
  rw [flatMap_take f _ 8 (fun x _ => littleEndian_length 8 x.val)]
  congr 1
  omega

/-- Conditional byte correspondence with the independent verifier. The
    only unverified operation here is the actual keyed gate callback.
    Its two output halves refer to one and the same compression. -/
theorem squeeze_xof [BlockHash] (r : Reader) (width : r.pending.val.length ≤ 4)
    (hash : ∀ blocks : Slice Block,
      wordBytes (blocks.val.flatMap (·.val)) = circuitBytes (bytesSponge r) →
      ∃ y, ops.hash.keyed stepKey blocks = ok y ∧
        (wordBytes (lowHalf y).val,wordBytes (highHalf y).val) = xof (bytesSponge r)) :
    ∃ low after, r.squeeze = ok (low,after) ∧
      (wordBytes low.val,(bytesSponge after).chain) = xof (bytesSponge r) ∧
      (bytesSponge after).slots = [] ∧ after.b = r.b := by
  obtain ⟨blocks,_,source,run⟩ := squeeze_exact r width
  obtain ⟨y,call,result⟩ := hash blocks (by rw [source,squeezeBytes r width])
  rw [run,call]
  refine ⟨lowHalf y,{r with cv := highHalf y, pending := emptyPending},?_,result,?_,rfl⟩
  · simp only [bind_ok]
  · simp [bytesSponge,emptyPending]

end RustFullReader
