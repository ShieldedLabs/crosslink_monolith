module
public import TapeSponge

/-!
The extracted Rust buffer for the v5 Fiat–Shamir transcript. The XOF
is an explicit callback. Its law is discharged for the portable
translation. The separate production BLAKE3 library needs its own proof.
-/
@[expose] public section
namespace Compact.Portable.TapeBuffer
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol TapeSponge

set_option maxHeartbeats 480000
abbrev Buffer := RustRoster.TapeBuffer

/-- Representation invariant includes every unused byte, not just the frame. -/
structure Represents (t : Buffer) (s : Sponge) : Prop where
  valid : Valid s
  data : bytes t.blocks.to_slice = storage s
  count : t.pending.val = s.slots.length

theorem clone_exact (t : Buffer) :
    RustRoster.TapeBuffer.Insts.CoreCloneClone.clone t ⦃ out => out = t ⦄ := by
  unfold RustRoster.TapeBuffer.Insts.CoreCloneClone.clone
  apply spec_bind (core.array.CloneArray.clone_spec _ _ (by intros; rfl))
  rintro _ rfl
  simp only [lift,bind_ok,spec_ok]

theorem snapshot (t : Buffer) (s : Sponge) (rep : Represents t s) :
    RustRoster.TapeBuffer.snapshot t ⦃ out =>
      bytes out.1.to_slice = storage s ∧ out.2.val = s.slots.length ∧ out.2.val ≤ 4 ⦄ := by
  unfold RustRoster.TapeBuffer.snapshot
  rw [spec_ok]
  exact ⟨rep.data,rep.count,rep.count.trans_le rep.valid.count⟩

theorem write (data : Slice U8) (start : Usize) (slot : Slice U8)
    (room : start.val + 32 ≤ data.val.length) (width : slot.val.length = 32) :
    RustRoster.tape_write data start slot ⦃ out =>
      out.val = data.val.take start.val ++ slot.val ++ data.val.drop (start.val+32) ∧
      out.val.length = data.val.length ⦄ := by
  unfold RustRoster.tape_write
  step as ⟨p,rest,b,h1,h2,left,right,hb⟩
  step as ⟨q,last,c,i1,i2,mid,tail,hc⟩
  step as ⟨y,hy⟩
  subst y
  have inner := hc slot last width i2
  have outer := hb p (c (slot,last)) h1 (inner.2.trans h2)
  exact ⟨by rw [outer.1,inner.1,left,tail,right,List.drop_drop,List.append_assoc],outer.2⟩

theorem slice_val {n : Usize} (x : Aeneas.Std.Array U8 n) :
    x.to_slice.val = x.val := by simp

theorem reset (chain : Root) :
    RustRoster.tape_buffer chain ⦃ t => Represents t ⟨rootBytes chain,[]⟩ ⦄ := by
  unfold RustRoster.tape_buffer
  step as ⟨a,b,ha,hb⟩
  step as ⟨p,hp⟩
  apply spec_bind (write a 0#usize p (by scalar_tac) (by scalar_tac))
  rintro s ⟨eq,len⟩
  rw [spec_ok]
  constructor
  · constructor <;> simp [rootBytes]
  · have n : s.val.length = (192#usize).val := by scalar_tac
    simp only [bytes,hb,slice_val,Aeneas.Std.Array.from_slice_val _ _ n,eq,ha,hp]
    simp only [Aeneas.Std.Array.repeat_val,show (0#usize).val = 0 by rfl,List.take_zero,
      List.nil_append,Nat.zero_add,List.drop_replicate,List.map_append,List.map_replicate,
      storage,occupied,List.flatten_nil,List.append_nil]
    have len : (rootBytes chain).length = 32 := by simp [rootBytes]
    rw [len]
    rfl
  · rfl

def image (data : Bytes) : Bytes × Bytes :=
  let z := Hash.chunk (Hash.key "FS/step") data 0 24
  (Blake3Chunk.write z.1,Blake3Chunk.write z.2)

def Law {τ : Type} (h : RustRoster.TapeXof τ) : Prop :=
  ∀ (p : Slice U8), (bytes p).length ≤ 192 →
    h.output p ⦃ out => written out = image (bytes p) ⦄

def portable : RustRoster.TapeXof Unit where
  output p :=
    if small : (bytes p).length ≤ 1024 then
      xof "FS/step" (by simp [label]; decide +kernel) (bytes p) small
    else fail .panic

theorem portable_law : Law portable := by
  intro p size
  simp only [portable,dite_eq_left (show (bytes p).length ≤ 1024 by omega)]
  exact xof_spec _ _ _ _

theorem extract {τ : Type} (h : RustRoster.TapeXof τ) (law : Law h)
    (t : Buffer) (s : Sponge) (rep : Represents t s) :
    RustRoster.tape_squeeze h t ⦃ out =>
      rootBytes out.1 = (image (frame s)).1 ∧ Represents out.2 (squeeze s).2.2 ⦄ := by
  rcases t with ⟨data,count⟩
  have c : count.val = s.slots.length := rep.count
  have bound : count.val ≤ 4 := c ▸ rep.valid.count
  unfold RustRoster.tape_squeeze
  step as ⟨i,hi⟩
  step as ⟨j,hj⟩
  step as ⟨len,hl⟩
  step as ⟨a,ha⟩
  step as ⟨p,r,hp,hr,h1,h2⟩
  have read : bytes p = frame s := by
    have use : len.val = used s := by rw [hl,hj,hi,c,used]
    have imageEq : bytes data.to_slice = storage s := rep.data
    rw [TapeSponge.frame,← imageEq,bytes,bytes,h1,ha,use,List.map_take]
  apply spec_bind (law p (by rw [bytes_length]; scalar_tac))
  rintro ⟨lo,hi'⟩ ans
  rw [read] at ans
  apply spec_bind (reset hi')
  intro rest valid
  rw [spec_ok]
  refine ⟨congrArg Prod.fst ans,?_⟩
  have high : rootBytes hi' = (image (frame s)).2 := congrArg Prod.snd ans
  rw [high,frame_exact s rep.valid] at valid
  exact valid

theorem push (t : Buffer) (s : Sponge) (rep : Represents t s) (space : s.slots.length < 4)
    (slot : Root) (msg : Bytes) (size : msg.length = 24) (tag : Nat)
    (contents : rootBytes slot = msg ++ littleEndian 8 tag) :
    RustRoster.tape_push t slot ⦃ out => Represents out (absorb s msg tag) ⦄ := by
  rcases t with ⟨data,count⟩
  have c : count.val = s.slots.length := rep.count
  have bound : count.val < 4 := c ▸ space
  unfold RustRoster.tape_push
  step as ⟨i,hi⟩
  step as ⟨a,b,ha,hb⟩
  step as ⟨j,hj⟩
  step as ⟨p,hp⟩
  apply spec_bind (write a j p (by scalar_tac) (by scalar_tac))
  rintro r ⟨eq,len⟩
  rw [spec_ok]
  have fresh : flush s = s := ite_eq_right (by omega)
  constructor
  · exact absorb_valid s rep.valid msg size tag
  · have n : r.val.length = (192#usize).val := by scalar_tac
    rw [slot_update s rep.valid msg size tag]
    simp only [bytes,hb,slice_val,Aeneas.Std.Array.from_slice_val _ _ n,eq,ha,hp,hj,hi,c,
      List.map_append,List.map_take,List.map_drop,overwrite,fresh]
    have imageEq : bytes data.to_slice = storage s := rep.data
    simp only [bytes,slice_val] at imageEq
    rw [imageEq]
    simp only [rootBytes] at contents
    rw [contents,List.append_assoc _ msg]
  · simp [absorb,show s.slots.length ≠ 4 by omega,hi,c]

theorem observe {τ : Type} (h : RustRoster.TapeXof τ) (law : Law h)
    (t : Buffer) (s : Sponge) (rep : Represents t s)
    (slot : Root) (msg : Bytes) (size : msg.length = 24) (tag : Nat)
    (contents : rootBytes slot = msg ++ littleEndian 8 tag) :
    RustRoster.tape_absorb h t slot ⦃ out => Represents out (absorb s msg tag) ⦄ := by
  rcases t with ⟨data,count⟩
  have c : count.val = s.slots.length := rep.count
  have bound := rep.valid.count
  unfold RustRoster.tape_absorb
  change (if count = 4#usize then do
      let (_,next) ← RustRoster.tape_squeeze h ⟨data,count⟩
      RustRoster.tape_push next slot
    else RustRoster.tape_push ⟨data,count⟩ slot) ⦃ out => Represents out (absorb s msg tag) ⦄
  split
  · rename_i full
    have eq : s.slots.length = 4 := by rw [← c, full]; rfl
    apply spec_bind (extract h law _ s rep)
    rintro ⟨_,next⟩ ⟨_,ready⟩
    have unchanged : absorb s msg tag = absorb (squeeze s).2.2 msg tag := by
      simp [absorb,eq,squeeze]
    rw [unchanged]
    exact push next _ ready (by simp [squeeze]) slot msg size tag contents
  · rename_i notFull
    have space : s.slots.length < 4 := by scalar_tac
    exact push _ _ rep space slot msg size tag contents

/-- The reference challenge mixer consumes exactly the low XOF half. -/
def mix (x : Bytes) : Scalar × Nat :=
  let d := low 8 (x.drop 24)
  (low 24 x ^^^ d ^^^ (d <<< 64), d)

theorem squeeze_portable (t : Buffer) (s : Sponge) (rep : Represents t s) :
    RustRoster.tape_squeeze portable t ⦃ out =>
      mix (rootBytes out.1) = ((squeeze s).1,(squeeze s).2.1) ∧
      Represents out.2 (squeeze s).2.2 ⦄ := by
  apply spec_mono (extract portable portable_law t s rep)
  rintro out ⟨raw,ready⟩
  rw [raw,frame_exact s rep.valid]
  exact ⟨rfl,ready⟩

theorem observe_portable (t : Buffer) (s : Sponge) (rep : Represents t s)
    (slot : Root) (x : TapeDigest.Triple) (tag : Nat)
    (mode : tag = 1 ∨ tag = 4)
    (contents : rootBytes slot = TapeDigest.slot (TapeDigest.triple x) ++ littleEndian 8 tag) :
    RustRoster.tape_absorb portable t slot ⦃ out =>
      tag ≠ 0 ∧ Represents out (absorb s (TapeDigest.slot (TapeDigest.triple x)) tag) ⦄ := by
  have size : (TapeDigest.slot (TapeDigest.triple x)).length = 24 := by
    simp [TapeDigest.slot,littleEndian_length]
  apply spec_mono (observe portable portable_law t s rep slot _ size tag contents)
  exact fun _ ok => ⟨by omega,ok⟩

/-- The last observation can be read through the same block and half-block
    offset used by a nonce search. This includes rollover. -/
theorem last_slot (t : Buffer) (s : Sponge) (valid : Valid s)
    (msg : Bytes) (size : msg.length = 24) (tag : Nat)
    (rep : Represents t (absorb s msg tag)) :
    RustRoster.TapeBuffer.snapshot t ⦃ out =>
      let i := out.2.val / 2
      let j := (out.2.val % 2) * 32
      0 < out.2.val ∧ i < 3 ∧ j + 32 ≤ 64 ∧
        (((bytes out.1.to_slice).drop (i*64)).take 64 |>.drop j).take 32 =
          msg ++ littleEndian 8 tag ⦄ := by
  apply spec_mono (snapshot _ _ rep)
  rintro out ⟨data,count,limit⟩
  have c : out.2.val = (flush s).slots.length + 1 := by
    simp [count,absorb,flush]
  refine ⟨by omega,by omega,by omega,?_⟩
  have plain : (out.2.val / 2) * 64 + (out.2.val % 2) * 32 = (flush s).slots.length.succ * 32 :=
    by omega
  have pos : (flush s).slots.length.succ * 32 ≤ (storage (flush s)).length := by
    rw [storage_length _ (flush_ready _ valid).1]
    omega
  rw [List.drop_take, List.take_take, List.drop_drop,plain,
    Nat.min_eq_left (by omega),data,slot_update _ valid _ size tag]
  unfold overwrite
  dsimp only
  have pref := List.length_take_of_le pos
  have slotLen : (msg ++ littleEndian 8 tag).length = 32 := by simp [size,littleEndian_length]
  rw [List.append_assoc _ msg, List.append_assoc, List.drop_left' pref, List.take_left' slotLen]

end Compact.Portable.TapeBuffer
