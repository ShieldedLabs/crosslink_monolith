module
public import Legacy.TapeSponge
public import QuorumAdd

/-! Normalized child transcript in the full parent. Frame placement
    follows the slot offsets of Reader::squeeze. The hash operation
    consumes complete blocks under the FS/step key and returns both
    output halves. The byte correspondence uses the flat verifier's
    independent transcript. -/
@[expose] public section
namespace NamedRoster.Recursion.Transcript

open FlatSpec HistoricalProtocol
open HistoricalCompact.Portable.TapeSponge (Valid)

def zeroSlot : Bytes := List.replicate 32 0

/-- The Rust two-dimensional indices address the same contiguous slot. -/
theorem offset (i : Nat) :
    8*((i+1)/2) + 4*((i+1)%2) = 4*(i+1) := by omega

def slotBuffer (s : Sponge) : List Bytes :=
  (s.chain :: s.slots) ++ List.replicate (5-s.slots.length) zeroSlot

def selected (s : Sponge) : List Bytes :=
  (slotBuffer s).take (2*(s.slots.length/2+1))

def circuitBytes (s : Sponge) : Bytes := (selected s).flatten

theorem slotBuffer_size (s : Sponge) (valid : Valid s) :
    (slotBuffer s).length = 6 := by
  simp [slotBuffer]
  have := valid.count
  omega

theorem frame (s : Sponge) (valid : Valid s) :
    circuitBytes s = HistoricalCompact.Portable.TapeSponge.frame s := by
  have count := valid.count
  have len : 2*(s.slots.length/2+1) =
      (s.chain :: s.slots).length + (if s.slots.length % 2 = 0 then 1 else 0) := by
    simp only [List.length_cons]
    split <;> omega
  unfold circuitBytes selected slotBuffer
  rw [len,List.take_add,List.take_left,List.drop_left,List.take_replicate]
  rw [HistoricalCompact.Portable.TapeSponge.frame_exact s valid,List.flatten_append]
  split <;> rename_i parity
  · have limit : min 1 (5-s.slots.length) = 1 := Nat.min_eq_left (by omega)
    rw [limit]
    simp [zeroSlot,List.append_assoc]
  · simp

def xof (s : Sponge) : Bytes × Bytes :=
  let (low,high) := Hash.chunk (Hash.key "FS/step") (circuitBytes s) 0 24
  (Blake3Chunk.write low,Blake3Chunk.write high)

def squeeze (s : Sponge) : Scalar × Nat × Sponge :=
  let (lo,hi) := xof s
  let d := low 8 (lo.drop 24)
  (low 24 lo ^^^ d ^^^ (d <<< 64),d,⟨hi,[]⟩)

theorem squeeze_agrees (s : Sponge) (valid : Valid s) :
    squeeze s = HistoricalProtocol.squeeze s := by
  unfold squeeze xof HistoricalProtocol.squeeze
  rw [frame s valid,HistoricalCompact.Portable.TapeSponge.frame_exact s valid]

def observe (s : Sponge) (value : Bytes) (tag : Nat) : Sponge :=
  let after := if s.slots.length = 4 then (squeeze s).2.2 else s
  { after with slots := after.slots ++ [value ++ littleEndian 8 tag] }

theorem observe_agrees (s : Sponge) (valid : Valid s) (value : Bytes) (tag : Nat) :
    observe s value tag = HistoricalProtocol.absorb s value tag := by
  rw [observe,HistoricalProtocol.absorb,squeeze_agrees s valid]

def digest (s : Sponge) (d : Bytes) : Sponge :=
  let padded a := a ++ List.replicate 8 0
  observe (observe s (padded (d.take 16)) 1) (padded (d.drop 16)) 1

theorem digest_agrees (s : Sponge) (valid : Valid s) (d : Bytes) (width : d.length = 32) :
    digest s d = HistoricalProtocol.absorb
      (HistoricalProtocol.absorb s (d.take 16 ++ List.replicate 8 0)) (d.drop 16 ++ List.replicate 8 0) := by
  have first : (d.take 16 ++ List.replicate 8 (0 : UInt8)).length = 24 := by simp [width]
  unfold digest
  dsimp only
  rw [observe_agrees s valid,observe_agrees _ (HistoricalCompact.Portable.TapeSponge.absorb_valid
    s valid _ first 1)]

/-- After a successful grind the already drawn value is used on exactly
    the first query request. That request does not squeeze the sponge. -/
def draw (s : Sponge) (cached : Option Scalar) : Scalar × Sponge × Option Scalar :=
  match cached with
  | some x => (x,s,none)
  | none => let (x,_,t) := squeeze s; (x,t,none)

theorem draw_agrees (s : Sponge) (valid : Valid s) (cached : Option Scalar) :
    draw s cached =
      (match cached with
        | some x => (x,s,none)
        | none => let (x,_,t) := HistoricalProtocol.squeeze s; (x,t,none)) := by
  cases cached <;> simp [draw,squeeze_agrees s valid]

theorem cached_once (s : Sponge) (x : Scalar) :
    draw s (some x) = (x,s,none) ∧
      draw (draw s (some x)).2.1 (draw s (some x)).2.2 =
        let (next,_,t) := squeeze s; (next,t,none) :=
  ⟨rfl,rfl⟩

/-- The parent constrains the packed low seventeen bits of the nonce
    output word to zero. This checks the submitted nonce and retains the
    derived first query challenge. -/
def nonceGate (d : Nat) : Prop :=
  Compact.Full.Quorum.word ((RustFullQuorum.parts 64 d).take 17) = 0

theorem nonce_gate (d : Nat) : nonceGate d ↔ d % 131072 = 0 := by
  have bits : (RustFullQuorum.parts 64 d).take 17 = RustFullQuorum.parts 17 d := by
    simp only [RustFullQuorum.parts,← List.map_take,List.take_range]
    rfl
  rw [nonceGate,bits,RustFullQuorum.bit_parts]
  rfl

open Classical in
noncomputable def grind (s : Sponge) (bytes : Bytes) : Option (Sponge × Scalar) :=
  if low 24 bytes < 2^64 then
    let (x,d,t) := squeeze (observe s bytes 4)
    if nonceGate d then some (t,x) else none
  else none

open Classical in
theorem grind_agrees (s : Sponge) (valid : Valid s) (bytes : Bytes) (width : bytes.length = 24) :
    grind s bytes =
      if low 24 bytes < 2^64 then
        let (x,d,t) := HistoricalProtocol.squeeze (HistoricalProtocol.absorb s bytes 4)
        if d % 131072 = 0 then some (t,x) else none
      else none := by
  rw [grind,observe_agrees s valid,squeeze_agrees _ (HistoricalCompact.Portable.TapeSponge.absorb_valid
    s valid bytes width 4)]
  simp only [nonce_gate]

end NamedRoster.Recursion.Transcript
