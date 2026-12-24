module
public import NamedInstance

/-! Canonical public statement encoding by the extracted compact::encode.
Every byte written by the bounded word loop is accounted for. -/
@[expose] public section
namespace NamedRoster.Instance
open Aeneas Aeneas.Std Result WP RustPilot RustInstance
set_option maxHeartbeats 1500000
set_option maxRecDepth 4096

abbrev Wire := Aeneas.Std.Array U8 238#usize

theorem put (a b : Wire) (i k : Nat) (s : Slice U8)
    (write : b.val = a.val.setSlice! i s.val) (next : i+s.val.length=k) (limit : k ≤ 238) :
    (bytes b.to_slice).take k = (bytes a.to_slice).take i ++ bytes s := by
  have eq : bytes b.to_slice = (bytes a.to_slice).setSlice! i (bytes s) := by
    simp only [bytes,Array.to_slice,Slice.from_val,write,List.map_setSlice!]
  have len : (bytes a.to_slice).length = 238 := by simp
  have fit : (bytes s).length ≤ (bytes a.to_slice).length - i := by
    rw [len,bytes_length]; omega
  rw [eq,List.setSlice!,Nat.min_eq_left fit,List.take_length]
  have size : ((bytes a.to_slice).take i ++ bytes s).length = k := by
    rw [List.length_append,List.length_take,len,Nat.min_eq_left (by omega),bytes_length,next]
  exact List.take_left' size

theorem bitmap_loop (out : Wire) (a : Aeneas.Std.Array U32 32#usize)
    (i : Usize) (hi : i.val ≤ 32) :
    compact.encode_loop out a i ⦃ dst =>
      (bytes dst.to_slice).take 206 = (bytes out.to_slice).take (78+i.val*4) ++
        (a.val.drop i.val).flatMap (fun w => bytes (core.num.U32.to_le_bytes w).to_slice) ⦄ := by
  rw [compact.encode_loop]
  simp only [lift,bind_ok]
  split
  · have low : i.val < 32 := by scalar_tac
    step as ⟨offset,hofs⟩
    step as ⟨start,hs⟩
    step as ⟨stop,he⟩
    step as ⟨dst,back,_,length,write⟩
    step as ⟨word,hw⟩
    step as ⟨part,hpart⟩
    step as ⟨j,hj⟩
    apply spec_mono (bitmap_loop (back part) a j (by scalar_tac))
    intro result eq
    have slot := put out (back part) start.val (78+j.val*4) part (write part)
      (by rw [hpart]; scalar_tac) (by scalar_tac)
    have idx : i.val < a.val.length := by scalar_tac
    rw [eq,slot,hpart,hw,List.drop_eq_getElem_cons idx,List.flatMap_cons,hs,hofs,hj,
      List.append_assoc]
  · have done : i.val = 32 := by scalar_tac
    simp [spec_ok,done]
termination_by 32 - i.val
decreasing_by scalar_tac


def voteMaterial (v : statement.Vote) : Bytes :=
  bytes v.«namespace».to_slice ++ bytes v.tfc_hash.to_slice ++
    bytes (core.num.U64.to_le_bytes v.height).to_slice ++ bytes (core.num.U32.to_le_bytes v.round).to_slice

def canonical (st : statement.Statement) : Bytes :=
  voteMaterial st.context.vote ++ bytes (core.num.U16.to_le_bytes st.context.seats).to_slice ++
    st.context.bitmap.val.flatMap (fun w => bytes (core.num.U32.to_le_bytes w).to_slice) ++
    bytes st.roster.to_slice

theorem encode (st : statement.Statement) :
    compact.encode st ⦃ out => bytes out.to_slice = canonical st ⦄ := by
  unfold compact.encode
  simp only [lift,bind_ok]
  step as ⟨dst0,back0,_,length0,write0⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 dst0 _ (by rw [length0]; simp))
  intro part0 h0
  have p0 := put _ _ 0 32 part0 (write0 part0) (by rw [h0]; simp) (by decide)
  step as ⟨dst1,back1,_,length1,write1⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 dst1 _ (by rw [length1]; simp))
  intro part1 h1
  have p1 := put _ _ 32 64 part1 (write1 part1) (by rw [h1]; simp) (by decide)
  step as ⟨dst2,back2,_,length2,write2⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 dst2 _ (by rw [length2]; simp))
  intro part2 h2
  have p2 := put _ _ 64 72 part2 (write2 part2) (by rw [h2]; simp) (by decide)
  step as ⟨dst3,back3,_,length3,write3⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 dst3 _ (by rw [length3]; simp))
  intro part3 h3
  have p3 := put _ _ 72 76 part3 (write3 part3) (by rw [h3]; simp) (by decide)
  step as ⟨dst4,back4,_,length4,write4⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 dst4 _ (by rw [length4]; simp))
  intro part4 h4
  have p4 := put _ _ 76 78 part4 (write4 part4) (by rw [h4]; simp) (by decide)

  apply spec_bind (bitmap_loop _ _ 0#usize (by scalar_tac))
  intro out bitmap
  change (bytes out.to_slice).take 206 =
    (bytes (back4 part4).to_slice).take 78 ++ st.context.bitmap.val.flatMap (fun w => bytes (core.num.U32.to_le_bytes w).to_slice) at bitmap
  step as ⟨dst5,back5,_,length5,write5⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 dst5 _ (by rw [length5]; simp))
  intro part5 h5
  have p5 := put _ _ 206 238 part5 (write5 part5) (by rw [h5]; simp) (by decide)

  rw [spec_ok]
  rw [List.take_of_length_le (show (bytes (back5 part5).to_slice).length ≤ 238 by simp)] at p5
  rw [p5,bitmap,p4,p3,p2,p1,p0,h5,h4,h3,h2,h1,h0]
  simp only [canonical,voteMaterial,List.take_zero,List.nil_append,List.append_assoc]

theorem identity (v : statement.Vote) :
    statement.Vote.identity v ⦃ out =>
      Compact.Portable.Standard.rootBytes out =
        RustInstance.identityDigest ("crosslink_zkp_epoch 2026-12-18 identity v1".toUTF8.data.toList)
          (voteMaterial v) ⦄ := by
  simp [statement.Vote.identity, RustInstance.statement.derive, RustInstance.identityRoot,
    Compact.Portable.Standard.rootBytes, voteMaterial, bind_ok, lift, spec_ok,
    Array.make, bytes, Array.to_slice, Slice.from_val, Function.comp_def, List.append_assoc, toStr]
  congr 1
  decide +kernel

open Compact.Portable.PathWords (low)

private theorem read_back {n : Usize} {w : Nat} (a : Array U8 n) (value : BitVec w)
    (aligned : w % 8 = 0) (enc : a.val = value.toLEBytes.map (@UScalar.mk .U8)) :
    low n.val (bytes a.to_slice) = value.toNat := by
  have h := congrArg BitVec.toNat (BitVec.fromLEBytes_toLEBytes aligned value)
  have content : (bytes a.to_slice).map UInt8.toBitVec = value.toLEBytes := by
    simp [bytes, enc, Function.comp_def, List.map_map]
  unfold low
  rw [List.take_of_length_le (by simp), content]
  simpa only [BitVec.toNat_cast] using h

theorem read16 (value : U16) :
    low 2 (bytes (core.num.U16.to_le_bytes value).to_slice) = value.val := by
  have h := core.num.U16.to_le_bytes.step_spec value
  simp only [lift, spec_ok] at h
  exact read_back _ value.bv (by decide) h

theorem read32 (value : U32) :
    low 4 (bytes (core.num.U32.to_le_bytes value).to_slice) = value.val := by
  have h := core.num.U32.to_le_bytes.step_spec value
  simp only [lift, spec_ok] at h
  exact read_back _ value.bv (by decide) h

theorem read64 (value : U64) :
    low 8 (bytes (core.num.U64.to_le_bytes value).to_slice) = value.val := by
  have h := core.num.U64.to_le_bytes.step_spec value
  simp only [lift, spec_ok] at h
  exact read_back _ value.bv (by decide) h

private theorem field_length (raw : Bytes) (start width : Nat) (fits : start + width ≤ raw.length) :
    (Decode.field raw start width).length = width := by
  simp only [Decode.field, List.length_take, List.length_drop]
  omega

private theorem field_join (raw : Bytes) (start a b : Nat) :
    Decode.field raw start a ++ Decode.field raw (start + a) b =
      Decode.field raw start (a + b) := by
  simp only [Decode.field, List.take_add, List.drop_drop]

private theorem bitmap_canonical (raw : Bytes) (st : statement.Statement)
    (size : raw.length = 238) (parsed : Decode.Matches raw (flatten st))
    (i : Nat) (cap : i ≤ 32) :
    (st.context.bitmap.val.drop i).flatMap (fun w => bytes (core.num.U32.to_le_bytes w).to_slice) =
      Decode.field raw (78 + 4*i) (4*(32-i)) := by
  by_cases more : i < 32
  · have fits : i < st.context.bitmap.val.length := by simpa
    rw [List.drop_eq_getElem_cons fits, List.flatMap_cons,
      bitmap_canonical raw st size parsed (i+1) (by omega)]
    have one : bytes (core.num.U32.to_le_bytes st.context.bitmap.val[i]).to_slice =
        Decode.field raw (78 + 4*i) 4 := by
      apply PathInput.low_injective _ _ 4 (by simp) (field_length _ _ _ (by omega))
      rw [read32]
      exact parsed.bitmap i more more
    rw [one, show 78 + 4*(i+1) = (78+4*i)+4 by omega, field_join]
    congr 1
    omega
  · have done : i = 32 := by omega
    subst i
    simp [Decode.field, List.drop_of_length_le]
termination_by 32-i
decreasing_by omega

theorem canonical_eq (raw : Bytes) (st : statement.Statement)
    (size : raw.length = 238) (parsed : Decode.Matches raw (flatten st)) :
    canonical st = raw := by
  have height : bytes (core.num.U64.to_le_bytes st.context.vote.height).to_slice = Decode.field raw 64 8 := by
    apply PathInput.low_injective _ _ 8 (by simp) (field_length _ _ _ (by omega))
    rw [read64]
    exact parsed.height
  have round : bytes (core.num.U32.to_le_bytes st.context.vote.round).to_slice = Decode.field raw 72 4 := by
    apply PathInput.low_injective _ _ 4 (by simp) (field_length _ _ _ (by omega))
    rw [read32]
    exact parsed.round
  have seats : bytes (core.num.U16.to_le_bytes st.context.seats).to_slice = Decode.field raw 76 2 := by
    apply PathInput.low_injective _ _ 2 (by simp) (field_length _ _ _ (by omega))
    rw [read16]
    exact parsed.seats
  have bitmap := bitmap_canonical raw st size parsed 0 (by decide)
  simp only [List.drop_zero] at bitmap
  have ns : bytes st.context.vote.«namespace».to_slice = Decode.field raw 0 32 := parsed.namespaceBytes
  have tfc : bytes st.context.vote.tfc_hash.to_slice = Decode.field raw 32 32 := parsed.tfc
  have roster : bytes st.roster.to_slice = Decode.field raw 206 32 := parsed.roster
  unfold canonical voteMaterial
  rw [ns, tfc, height, round, seats, bitmap, roster]
  repeat rw [field_join]
  change raw.take 238 = raw
  exact List.take_of_length_le size.le

end NamedRoster.Instance
