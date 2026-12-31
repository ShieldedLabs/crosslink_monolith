module

public import StandardParts

/-! A keyed BLAKE3 chunk. The final block, including an exact 64-byte
block, is handled once with CHUNK_END. The two outputs determine the
challenge and continuation in a transcript squeeze. -/

@[expose] public section
namespace Compact.Portable.Standard
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol

set_option maxHeartbeats 2000000
set_option maxRecDepth 4096


private theorem word_view (v : U32) : BitVec.ofNat 32 v.val = v.bv := by
  change BitVec.ofNat 32 v.bv.toNat = v.bv
  simp

theorem output_hash (cv : Key) (m : Block) (counter len flags : U32)
    (bs : Bytes) (rep : words m = Blake3Chunk.load 16 bs)
    (size : len.val = bs.length) :
    RustRoster.output cv m counter 0#u32 len flags ⦃ z =>
      pair z = Hash.output (words cv) bs counter.val flags.val ⦄ := by
  apply spec_mono (output cv m counter _ len flags)
  intro z eq
  have bound : counter.val < 2^32 := by scalar_tac
  rw [eq, rep, Hash.output, ← size, Nat.div_eq_of_lt bound,
    word_view, word_view, word_view]
  rfl

theorem compress_hash (cv : Key) (m : Block) (counter len flags : U32)
    (bs : Bytes) (rep : words m = Blake3Chunk.load 16 bs)
    (size : len.val = bs.length) :
    RustRoster.compress cv m counter 0#u32 len flags ⦃ z =>
      words z = (Hash.output (words cv) bs counter.val flags.val).1 ⦄ := by
  unfold RustRoster.compress
  apply spec_bind (output_hash cv m counter len flags bs rep size)
  rintro ⟨x,y⟩ eq
  change ok x ⦃ z => words z = (Hash.output (words cv) bs counter.val flags.val).1 ⦄
  rw [spec_ok]
  exact congrArg Prod.fst eq

private def prior (key : Key) (bs : Bytes) (counter i : Nat) :=
  (List.range i).foldl (fun cv j =>
    (Hash.output cv ((bs.drop (64*j)).take 64) counter
       (16 + if j = 0 then 1 else 0)).1) (words key)

private def Ready (key : Key) (bs : Bytes) (counter i : Nat)
    (pos : Usize) (cv : Key) (first : U32) : Prop :=
  pos.val = 64*i ∧ words cv = prior key bs counter i ∧
  first.val = if i = 0 then 1 else 0

theorem suffix (p : Parts) (start len offset : Nat) :
    (span p start len).drop offset = span p (start+offset) (len-offset) := by
  simp only [span,List.drop_take,List.drop_drop]

private theorem chunk_loop (a b c : Slice U8) (start len : Usize) (counter : U32)
    (key : Key) (pos : Usize) (cv : Key) (first : U32) (i : Nat)
    (cap : (contents (a,b,c)).length ≤ 1048576)
    (fits : start.val + len.val ≤ (contents (a,b,c)).length)
    (bound : i ≤ (len.val - 1)/64)
    (ready : Ready key (span (a,b,c) start.val len.val) counter.val i pos cv first) :
    RustRoster.keyed_chunk_loop a b c start len counter pos cv first ⦃ z =>
      Ready key (span (a,b,c) start.val len.val) counter.val ((len.val-1)/64)
        z.1 z.2.1 z.2.2 ⦄ := by
  obtain ⟨offset,hcv,hfirst⟩ := ready
  have hpos : pos.val ≤ 1048576 := by omega
  have hstart : start.val + pos.val ≤ 1048576 := by omega
  rw [RustRoster.keyed_chunk_loop]
  step as ⟨next,hn⟩
  split
  · have small : pos.val + 64 < len.val := by scalar_tac
    step as ⟨atBlock,hat⟩
    have hf : atBlock.val + 64 ≤ (contents (a,b,c)).length := by omega
    apply spec_bind (block_bytes (a,b,c) atBlock 64#usize cap hf le_rfl)
    intro buf hbuf
    rw [List.take_of_length_le (by simp)] at hbuf
    simp only [lift,bind_ok]
    apply spec_bind (load buf.to_slice)
    intro m hm
    rw [hbuf, show (64#usize).val = 64 by rfl] at hm
    have bit : first.val ≤ 1 := by split at hfirst <;> omega
    step as ⟨flags,hflags⟩
    apply spec_bind (compress_hash cv m counter _ flags _ hm (by rw [span_size _ _ _ hf]; rfl))
    intro v hv
    apply chunk_loop a b c start len counter key next v 0#u32 (i+1) cap fits (by omega)
    refine ⟨by omega, ?_, by simp⟩
    rw [hv, hflags, hfirst, hcv, hat, offset]
    unfold prior
    rw [List.range_succ, List.foldl_append, List.foldl_cons, List.foldl_nil]
    rw [suffix]
    have take : (span (a,b,c) (start.val + 64*i) (len.val - 64*i)).take 64 =
        span (a,b,c) (start.val + 64*i) 64 := by
      rw [span, List.take_take, Nat.min_eq_left (by omega)]
      rfl
    rw [take]
  · have done : len.val ≤ pos.val + 64 := by scalar_tac
    rw [spec_ok, show (len.val - 1)/64 = i by omega]
    exact ⟨offset,hcv,hfirst⟩
termination_by (len.val - 1)/64 - i
decreasing_by omega

theorem keyed_chunk (key : Key) (p : Parts) (start len : Usize) (counter flags : U32)
    (cap : (contents p).length ≤ 1048576)
    (fits : start.val + len.val ≤ (contents p).length)
    (chunkSize : len.val ≤ 1024) (mode : flags.val ≤ 24) :
    RustRoster.keyed_chunk key p start len counter flags ⦃ z =>
      pair z = Hash.chunk (words key) (span p start.val len.val) counter.val flags.val ⦄ := by
  rcases p with ⟨a,b,c⟩
  unfold RustRoster.keyed_chunk
  apply spec_bind (chunk_loop a b c start len counter key 0#usize key 1#u32 0
    cap fits (Nat.zero_le _) ⟨rfl,rfl,rfl⟩)
  rintro ⟨pos,cv,first⟩ ⟨offset,hcv,hfirst⟩
  dsimp only at offset hcv hfirst
  have posBound : pos.val ≤ len.val := by omega
  have hstart : start.val + pos.val ≤ 1048576 := by omega
  step as ⟨n,hn⟩
  step as ⟨atBlock,hat⟩
  have hf : atBlock.val + n.val ≤ (contents (a,b,c)).length := by omega
  have small : n.val ≤ 64 := by omega
  apply spec_bind (block_bytes (a,b,c) atBlock n cap hf small)
  intro buf hbuf
  rw [lift, bind_ok]
  step as ⟨tail,_,_,_,left,_⟩
  have eq : bytes tail = span (a,b,c) atBlock.val n.val := by
    rw [bytes, left, List.map_take]
    exact hbuf
  apply spec_bind (load tail)
  intro m hm
  rw [eq] at hm
  apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
  intro size hs
  have bit : first.val ≤ 1 := by split at hfirst <;> omega
  step as ⟨mode2,hm2⟩
  step as ⟨mode3,hm3⟩
  apply spec_mono (output_hash cv m counter size mode3 _ hm
    (by rw [span_size _ _ _ hf]; scalar_tac))
  intro z val
  rw [val, hm3, hm2, hfirst, hcv, hat, hn, offset, Hash.chunk]
  simp only [span_size _ _ _ fits, suffix, prior]

end Compact.Portable.Standard
