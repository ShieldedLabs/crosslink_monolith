module
public import KeyedEncoding

@[expose] public section
namespace RustFullKeyed

open Aeneas Aeneas.Std Result Blake3Chunk HistoricalProtocol
open RustFullReader (wordBytes lowHalf highHalf bytesSponge stepKey squeeze_exact squeezeBytes)

def halves (x : Block) : Bytes × Bytes :=
  (wordBytes (lowHalf x).val,wordBytes (highHalf x).val)

def specHalves (x : CV × CV) : Bytes × Bytes := (write x.1,write x.2)

/-- Functional interface for an emitted full-output compression gate,
    scoped to the complete keyed blocks used by the child verifier. -/
def CompressionMatches [Compress] : Prop :=
  ∀ (cv : Slot) (m : Block) (reference : CV) (first last : Bool),
    wordBytes cv.val = write reference →
    ∃ out, ops.Builder.compress ()
        (inputWords cv m 0#u64 64#usize (flagWord first last)) = ok out ∧
      halves out = specHalves
        (Hash.output reference (wordBytes m.val) 0 (if last then rootFlags first else prefixFlags first))

theorem runBlocks_agree [Compress] (verified : CompressionMatches) (cv : Slot) (reference : CV)
    (same : wordBytes cv.val = write reference) (first : Bool) (bs : List Block)
    (nonempty : bs ≠ []) :
    ∃ out, runBlocks cv first bs = ok out ∧
      halves out = specHalves (hashBlocks reference first (bs.map (fun b => wordBytes b.val))) := by
  induction bs generalizing cv reference first with
  | nil => exact (nonempty rfl).elim
  | cons m tail ih =>
    cases tail with
    | nil =>
      obtain ⟨out,run,h⟩ := verified cv m reference first true same
      exact ⟨out,run,h⟩
    | cons n rest =>
      obtain ⟨intermediate,run,correct⟩ := verified cv m reference first false same
      have chain : wordBytes (lowHalf intermediate).val =
          write (Hash.output reference (wordBytes m.val) 0 (prefixFlags first)).1 :=
        congrArg Prod.fst correct
      obtain ⟨out,result,compare⟩ := ih (lowHalf intermediate) _ chain false (by simp)
      refine ⟨out,?_,compare⟩
      rw [runBlocks,run,bind_ok]
      exact result

set_option maxHeartbeats 1000000 in
theorem keyed_agrees [Compress] (verified : CompressionMatches) (key : Key) (blocks : Slice Block)
    (count : 1 ≤ blocks.val.length ∧ blocks.val.length ≤ 16) :
    ∃ out, keyed key blocks = ok out ∧ halves out =
      specHalves (Hash.chunk (load 8 (keyBytes key)) (wordBytes (blocks.val.flatMap (·.val))) 0 24) := by
  have keyEq : wordBytes (keyWords key).val = write (load 8 (keyBytes key)) := by
    rw [key_words_bytes,write_load_key _ (keyBytes_len key)]
  have nonempty : blocks.val ≠ [] := by
    intro empty
    rw [empty] at count
    have := count.1
    simp at this
  obtain ⟨out,run,agreement⟩ := runBlocks_agree verified (keyWords key)
    (load 8 (keyBytes key)) keyEq true blocks.val nonempty
  refine ⟨out,by rw [keyed_exact,ite_eq_left count,run],?_⟩
  have width : ∀ bytes ∈ blocks.val.map (fun b => wordBytes b.val), List.length bytes = 64 := by
    intro bytes member
    obtain ⟨b,_,rfl⟩ := List.mem_map.mp member
    rw [wordBytes,RustFullReader.flatMap_length (fun (x : U64) => FlatSpec.littleEndian 8 x.val)
      (k := 8) _ (fun x => FlatSpec.littleEndian_length 8 x.val)]
    rw [show b.val.length = 8 from b.property]
  have flatten : (blocks.val.map (fun b => wordBytes b.val)).flatten =
      wordBytes (blocks.val.flatMap (·.val)) := by
    exact List.flatMap_assoc.symm
  have present : (blocks.val.map (fun b => wordBytes b.val)) ≠ [] := by simpa using nonempty
  rw [hashBlocks_chunk _ _ width present,flatten] at agreement
  exact agreement

theorem key_step : load 8 (keyBytes stepKey) = Hash.key "FS/step" := by
  have roundTrip : ∀ x : UInt8, UInt8.ofNat ((⟨x.toBitVec⟩ : U8).val) = x := by
    intro x
    apply UInt8.toNat_inj.mp
    rw [UInt8.toNat_ofNat']
    exact Nat.mod_eq_of_lt x.toNat_lt
  simp only [keyBytes,RustFullReader.step_key_bytes,List.map_map,Function.comp_def,roundTrip,List.map_id']
  rw [padded_key]
  unfold Hash.key
  have labelEq : "Crosslink/v3/" ++ "FS/step" = "Crosslink/v3/FS/step" := by
    apply String.toList_injective
    rw [String.toList_append]
    decide +kernel
  rw [labelEq]

@[instance_reducible] def childBlockHash [Compress] : RustFullReader.BlockHash where
  keyed := keyed

/-- Connecting the source-projected squeeze to source-projected keyed
    hashing leaves just the stated functional compression premise. -/
theorem child_squeeze [Compress] (verified : CompressionMatches) (r : RustFullReader.Reader)
    (width : r.pending.val.length ≤ 4) :
    ∃ low after, @RustFullReader.Reader.squeeze childBlockHash r = ok (low,after) ∧
      (wordBytes low.val,(bytesSponge after).chain) = NamedRoster.Recursion.Transcript.xof (bytesSponge r) ∧
      (bytesSponge after).slots = [] ∧ after.b = r.b := by
  let _ := childBlockHash
  obtain ⟨blocks,count,source,run⟩ := squeeze_exact r width
  obtain ⟨y,call,result⟩ := keyed_agrees verified stepKey blocks (by rw [count]; omega)
  have actual : RustFullReader.ops.hash.keyed stepKey blocks = ok y := call
  rw [key_step,source,squeezeBytes r width] at result
  unfold specHalves at result
  refine ⟨lowHalf y,{r with cv := highHalf y, pending := RustFullReader.emptyPending},?_,result,?_,rfl⟩
  · rw [run,actual,bind_ok]
  · simp [bytesSponge,RustFullReader.emptyPending]

end RustFullKeyed
