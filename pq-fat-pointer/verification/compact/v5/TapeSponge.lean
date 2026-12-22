module
public import TapeSchedule

/-!
Transcript framing and two-output BLAKE3 in the v5 verifier. The physical
layout follows proof-hash::Transcript: three 64-byte blocks including the
32-byte chain, at most four tagged slots and zero-filled unused bytes.

The byte layout below is a Lean model. Compression uses the translated
portable Rust implementation, not the native blake3::Hasher library.
-/
@[expose] public section
namespace Compact.Portable.TapeSponge
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol

set_option maxHeartbeats 480000

/-- The unchanged native library stores one chain and at most four
    32-byte slots. The last half-block is always unused. -/
structure Valid (s : Sponge) : Prop where
  chain : s.chain.length = 32
  count : s.slots.length ≤ 4
  width : ∀ z ∈ s.slots, z.length = 32

def occupied (s : Sponge) : Bytes := s.chain ++ s.slots.flatten

def storage (s : Sponge) : Bytes :=
  occupied s ++ List.replicate (192 - (occupied s).length) 0

def used (s : Sponge) : Nat := (s.slots.length / 2 + 1) * 64

def frame (s : Sponge) : Bytes := (storage s).take (used s)

private theorem flat_length (xs : List Bytes) (width : ∀ z ∈ xs, z.length = 32) :
    xs.flatten.length = xs.length * 32 := by
  induction xs with
  | nil => rfl
  | cons x xs ih =>
    have hs := ih (fun z hz => width z (by simp [hz]))
    have hx := width x (by simp)
    simp [hx,hs,Nat.add_mul,Nat.add_comm]

theorem occupied_length (s : Sponge) (ok : Valid s) :
    (occupied s).length = (1 + s.slots.length) * 32 := by
  rw [occupied,List.length_append,ok.chain,flat_length _ ok.width,Nat.add_mul,Nat.one_mul]

theorem storage_length (s : Sponge) (ok : Valid s) : (storage s).length = 192 := by
  have := ok.count
  rw [storage,List.length_append,List.length_replicate,occupied_length s ok]
  omega

/-- Hash one, two or three complete blocks as selected by pending/2.
    On an even pending count the last 32 bytes hashed are zero. -/
theorem frame_exact (s : Sponge) (ok : Valid s) :
    frame s = s.chain ++ s.slots.flatten ++
      (if s.slots.length % 2 = 0 then List.replicate 32 0 else []) := by
  have count := ok.count
  have size := occupied_length s ok
  have split : used s = (occupied s).length + (if s.slots.length % 2 = 0 then 32 else 0) := by
    unfold used
    split <;> omega
  rw [frame,storage,split,List.take_add,List.take_left,List.drop_left,List.take_replicate]
  change occupied s ++ _ = occupied s ++ _
  split
  · rw [Nat.min_eq_left (by omega)]
  · rw [Nat.min_eq_left (by omega)]
    rfl

theorem frame_size (s : Sponge) (ok : Valid s) :
    (frame s).length = used s ∧ (used s = 64 ∨ used s = 128 ∨ used s = 192) := by
  have count := ok.count
  rw [frame,List.length_take,storage_length s ok]
  unfold used
  omega

theorem squeeze_valid (s : Sponge) : Valid (squeeze s).2.2 := by
  constructor <;> simp [squeeze,Blake3Chunk.write]

/-- A full buffer is squeezed *before* adding the next observation. -/
def flush (s : Sponge) := if s.slots.length = 4 then (squeeze s).2.2 else s

theorem flush_ready (s : Sponge) (ok : Valid s) :
    Valid (flush s) ∧ (flush s).slots.length < 4 := by
  unfold flush
  split
  · exact ⟨squeeze_valid _,by simp [squeeze]⟩
  · have := ok.count
    exact ⟨ok,by omega⟩

theorem absorb_valid (s : Sponge) (ok : Valid s) (msg : Bytes) (size : msg.length = 24)
    (tag : Nat) : Valid (absorb s msg tag) := by
  obtain ⟨valid,room⟩ := flush_ready s ok
  change Valid {(flush s) with slots := (flush s).slots ++ [msg ++ littleEndian 8 tag]}
  constructor
  · exact valid.chain
  · simpa using room
  · intro z hz
    simp only [List.mem_append,List.mem_singleton] at hz
    rcases hz with h|rfl
    · exact valid.width _ h
    · simp [size,littleEndian_length]

/-- A single slot update at the physical offset in the three-block
    buffer. Both the prefix and the trailing bytes remain unchanged. -/
def overwrite (s : Sponge) (msg : Bytes) (tag : Nat) : Bytes :=
  let base := flush s
  let pos := (base.slots.length + 1) * 32
  (storage base).take pos ++ msg ++ littleEndian 8 tag ++ (storage base).drop (pos+32)

theorem slot_update (s : Sponge) (ok : Valid s) (msg : Bytes) (size : msg.length = 24)
    (tag : Nat) : storage (absorb s msg tag) = overwrite s msg tag := by
  obtain ⟨valid,room⟩ := flush_ready s ok
  have start : ((flush s).slots.length+1)*32 = (occupied (flush s)).length := by
    rw [occupied_length _ valid,Nat.add_comm]
  have pref : occupied (absorb s msg tag) =
      occupied (flush s) ++ msg ++ littleEndian 8 tag := by
    simp [occupied,absorb,flush,List.append_assoc]
  unfold overwrite
  dsimp only
  rw [start,storage,storage,pref,List.take_left,← List.drop_drop,List.drop_left,List.drop_replicate]
  simp only [List.length_append,size,littleEndian_length, Nat.sub_sub]

/-- Wire observations and nonces use the same 24-byte limb serializer.
    The verifier permits observation tag 1 and nonce tag 4. -/
theorem limb_update (s : Sponge) (ok : Valid s) (x : TapeDigest.Triple) (tag : Nat)
    (mode : tag = 1 ∨ tag = 4) :
    let slot := TapeDigest.slot (TapeDigest.triple x)
    tag ≠ 0 ∧ Valid (absorb s slot tag) ∧
      storage (absorb s slot tag) = overwrite s slot tag := by
  have size : (TapeDigest.slot (TapeDigest.triple x)).length = 24 := by
    simp [TapeDigest.slot,littleEndian_length]
  exact ⟨by omega,absorb_valid s ok _ size tag,slot_update s ok _ size tag⟩

/-- FS/init and FS/step are keyed BLAKE3 with a zero-extended label,
    a zero chunk counter and a root output. Both fit a single chunk. -/
def label (domainTag : String) : Bytes := ("Crosslink/v3/" ++ domainTag).toUTF8.toList

theorem shortFits (xs : Bytes) (small : xs.length ≤ 1024) : fitsWord xs.length := by
  unfold fitsWord
  scalar_tac

def xof (domainTag : String) (short : (label domainTag).length ≤ 32)
    (data : Bytes) (small : data.length ≤ 1024) : Result (Root × Root) := do
  let key ← RustRoster.domain_key (packedSlice (label domainTag) (shortFits _ (by omega)))
  let empty := packedSlice [] (shortFits _ (by decide))
  let parts := (packedSlice data (shortFits _ small), empty, empty)
  let (lo,hi) ← RustRoster.keyed_chunk key parts 0#usize
    (machine data.length (shortFits _ small)) 0#u32 24#u32
  let a ← RustRoster.write lo
  let b ← RustRoster.write hi
  ok (a,b)

def written (out : Root × Root) := (rootBytes out.1,rootBytes out.2)

theorem xof_spec (domainTag : String) (short : (label domainTag).length ≤ 32)
    (data : Bytes) (small : data.length ≤ 1024) :
    xof domainTag short data small ⦃ out =>
      let z := Hash.chunk (Hash.key domainTag) data 0 24
      written out = (Blake3Chunk.write z.1, Blake3Chunk.write z.2) ⦄ := by
  let tag := packedSlice (label domainTag) (shortFits _ (by omega))
  let empty := packedSlice [] (shortFits _ (by decide))
  let parts := (packedSlice data (shortFits _ small), empty, empty)
  let n := machine data.length (shortFits _ small)
  have exactBytes : Standard.contents parts = data := by
    simp [parts,Standard.contents,empty,packed_eq]
  have size : n.val = data.length := rfl
  unfold xof
  apply spec_bind (Standard.domain_key tag)
  intro key hk
  have exactKey : Standard.words key = Hash.key domainTag := by
    simpa only [tag,packed_eq,bytes_asSlice,Hash.key,label] using hk
  apply spec_bind (Standard.keyed_chunk key parts 0#usize n 0#u32 24#u32
    (by rw [exactBytes]; omega) (by simp [size,exactBytes]) (by omega) (by decide))
  rintro ⟨a,b⟩ h
  simp only [Standard.pair,Standard.span,exactKey,exactBytes,size,
    show (0#usize).val = 0 by rfl,List.drop_zero,List.take_length] at h
  apply spec_bind (Standard.write a)
  intro l hl
  apply spec_bind (Standard.write b)
  intro r hr
  have lo := congrArg Prod.fst h
  have hi := congrArg Prod.snd h
  dsimp only at lo hi
  simp only [spec_ok,written,hl,hr,lo,hi]
  rfl

theorem init_hash (iv seed : Bytes) (a : iv.length = 32) (b : seed.length = 32) :
    xof "FS/init" (by simp [label]; decide +kernel) (iv ++ seed) (by rw [List.length_append,a,b]; decide)
      ⦃ out => rootBytes out.1 = Hash.hash "FS/init" (iv ++ seed) ∧
        Valid ⟨rootBytes out.1,[]⟩ ⦄ := by
  have short : (label "FS/init").length ≤ 32 := by simp [label]; decide +kernel
  have size : (iv ++ seed).length ≤ 1024 := by rw [List.length_append,a,b]; decide
  apply spec_mono (xof_spec _ short _ size)
  intro out eq
  have lo := congrArg Prod.fst eq
  dsimp only [written] at lo
  constructor
  · rw [lo,Hash.hash,Hash.tree,dite_eq_left size]
    rfl
  · constructor <;> simp [lo,Blake3Chunk.write]

def challenge (out : Root × Root) : Scalar × Nat × Sponge :=
  let lowHalf := rootBytes out.1
  let d := low 8 (lowHalf.drop 24)
  (low 24 lowHalf ^^^ d ^^^ (d <<< 64), d, ⟨rootBytes out.2, []⟩)

theorem short_frame (s : Sponge) (h : Valid s) : (frame s).length ≤ 1024 := by
  obtain ⟨size,blocks⟩ := frame_size s h
  omega

def step (s : Sponge) (ok : Valid s) : Result (Root × Root) :=
  xof "FS/step" (by simp [label]; decide +kernel) (frame s) (short_frame s ok)

theorem squeeze_exact (s : Sponge) (ok : Valid s) :
    step s ok ⦃ out => challenge out = squeeze s ∧ Valid (challenge out).2.2 ⦄ := by
  apply spec_mono (xof_spec "FS/step" (by simp [label]; decide +kernel) _ (short_frame s ok))
  intro out eq
  have lo := congrArg Prod.fst eq
  have hi := congrArg Prod.snd eq
  dsimp only [written] at lo hi
  have same : challenge out = squeeze s := by
    simp only [challenge,lo,hi,frame_exact s ok,squeeze]
  exact ⟨same, same.symm ▸ squeeze_valid _⟩

/-- On overflow, obtain the replacement chain from a real invocation of
    the translated output routine. The low output is discarded here. -/
def rollover (s : Sponge) (h : Valid s) : Result Sponge := do
  if s.slots.length = 4 then
    let z ← step s h
    ok (challenge z).2.2
  else ok s

theorem rollover_exact (s : Sponge) (h : Valid s) :
    rollover s h ⦃ t => t = flush s ⦄ := by
  unfold rollover flush
  split
  · apply spec_bind (squeeze_exact s h)
    intro out eq
    simp [eq.1]
  · simp

/-- Layout and buffer writes are modeled in Lean. Only the hash used
    on rollover is a Charon/Aeneas translation of portable Rust. -/
def put (s : Sponge) (h : Valid s) (x : TapeDigest.Triple) (tag : Nat) :
    Result (Sponge × Bytes) := do
  let base ← rollover s h
  let msg := TapeDigest.slot (TapeDigest.triple x)
  let pos := (base.slots.length + 1)*32
  let data := (storage base).take pos ++ msg ++ littleEndian 8 tag ++ (storage base).drop (pos+32)
  ok ({base with slots := base.slots ++ [msg ++ littleEndian 8 tag]},data)

theorem put_exact (s : Sponge) (h : Valid s) (x : TapeDigest.Triple) (tag : Nat)
    (mode : tag = 1 ∨ tag = 4) :
    put s h x tag ⦃ out =>
      let target := absorb s (TapeDigest.slot (TapeDigest.triple x)) tag
      out.1 = target ∧ out.2 = storage target ∧ Valid out.1 ∧ out.2.length = 192 ⦄ := by
  unfold put
  apply spec_bind (rollover_exact s h)
  rintro _ rfl
  obtain ⟨_,valid,eq⟩ := limb_update s h x tag mode
  rw [spec_ok]
  exact ⟨rfl,eq.symm,valid,(congrArg List.length eq.symm).trans (storage_length _ valid)⟩

private theorem draws_valid (n : Nat) (c : Cursor) (ready : Valid c.sponge) :
    Valid (TapeOod.draws n c).sponge := by
  induction n generalizing c with
  | zero => exact ready
  | succ n ih =>
    rw [TapeOod.draws]
    apply ih
    cases h : c.ground with
    | none => simpa only [TapeOod.advance,h] using squeeze_valid c.sponge
    | some => simpa only [TapeOod.advance,h] using ready

private theorem root_valid (c : Cursor) (h : Valid c.sponge) (space : 32 ≤ c.front.length) :
    Valid (TapeOod.rootState c).sponge := by
  let d := c.front.take 32
  have len : d.length = 32 := by simp only [d, List.length_take, Nat.min_eq_left space]
  have lo : (TapeDigest.padded (d.take 16)).length = 24 := by
    simp [TapeDigest.padded,len]
  have hi : (TapeDigest.padded (d.drop 16)).length = 24 := by
    simp [TapeDigest.padded,len]
  exact absorb_valid _ (absorb_valid c.sponge h _ lo 1) _ hi 1

theorem frontier_valid (n : Nat) (c : Cursor) (h : Valid c.sponge) :
    Valid (TapeOod.frontier n c).2.sponge := by
  unfold TapeOod.frontier
  split
  · rename_i first
    have ready := draws_valid n _ (root_valid c h first)
    dsimp only
    split
    · rename_i last
      exact absorb_valid _ ready _ (by rw [List.length_take,Nat.min_eq_left last]) 1
    · exact ready
  · exact h

/-- The translated opening, even when truncated, leaves a well-formed
    state for a subsequent transcript squeeze. A rejected opening still
    stops the verifier. This theorem does not cause an extra draw. -/
theorem after_opening (s : TapeOod.Reader) (h : Valid s.sponge) (n : Usize) :
    RustRoster.read_ood TapeOod.adapter s n ⦃ out =>
      ∃ ready : Valid out.2.sponge,
        step out.2.sponge ready ⦃ z => challenge z = squeeze out.2.sponge ∧
          Valid (challenge z).2.2 ⦄ ⦄ := by
  apply spec_mono (TapeOod.exact_read s n)
  intro out eq
  have ready : Valid out.2.sponge := by
    change Valid (TapeOod.answer out).2.sponge
    rw [eq]
    exact frontier_valid _ _ h
  exact ⟨ready,squeeze_exact _ ready⟩

end Compact.Portable.TapeSponge
