module

public import StandardChunk

/-! The extracted tree processes each child with its own chunk counter. Only the root carries the ROOT flag. -/

@[expose] public section
namespace Compact.Portable.Standard
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol

set_option maxHeartbeats 2000000
set_option maxRecDepth 4096

theorem keyed_tree (key : Key) (p : Parts) (start len : Usize) (counter : U32) (root : Bool)
    (cap : (contents p).length ≤ 1048576)
    (fits : start.val + len.val ≤ (contents p).length)
    (limit : counter.val + len.val ≤ 1048576) :
    RustRoster.keyed_tree key p start len counter root ⦃ z =>
      words z = (Hash.tree (words key) (span p start.val len.val) counter.val root).1 ⦄ := by
  have e := span_size p start.val len.val fits
  have mode : (if root then ok 24#u32 else ok 16#u32) ⦃ f =>
      f.val = 16 + if root then 8 else 0 ⦄ := by
    cases root <;> simp [spec_ok]
  rw [RustRoster.keyed_tree]
  apply spec_bind mode
  intro flags hflags
  have flagBound : flags.val ≤ 24 := by split at hflags <;> omega
  split
  · have small : len.val ≤ 1024 := by scalar_tac
    apply spec_bind (keyed_chunk key p start len counter flags cap fits small flagBound)
    rintro ⟨a,b⟩ h
    change ok a ⦃ z =>
      words z = (Hash.tree (words key) (span p start.val len.val) counter.val root).1 ⦄
    rw [spec_ok, Hash.tree, dite_eq_left (by omega)]
    rw [hflags] at h
    exact congrArg Prod.fst h
  · have big : 1024 < len.val := by scalar_tac
    apply spec_bind (left_chunks len (by omega) big)
    intro k hk
    have pos : 0 < k.val := by rw [hk]; exact Nat.pow_pos (by decide)
    have up : k.val ≤ (len.val - 1)/1024 := by rw [hk]; exact Nat.log2_self_le (by omega)
    have cut : 1024 * k.val < len.val := by omega
    step as ⟨n,hn⟩
    change n.val = 1024 * k.val at hn
    apply spec_bind (keyed_tree key p start n counter false cap (by omega) (by omega))
    intro a ha
    step as ⟨i,hi⟩
    step as ⟨size,hs⟩
    apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
    intro inc hinc
    step as ⟨ctr,hctr⟩
    apply spec_bind (keyed_tree key p i size ctr false cap (by omega) (by scalar_tac))
    intro b hb
    apply spec_bind (write a)
    intro wa hwa
    apply spec_bind (write b)
    intro wb hwb
    apply spec_bind (join wa wb)
    intro buf hbuf
    rw [lift,bind_ok]
    apply spec_bind (load buf.to_slice)
    intro m hm
    rw [hbuf, hwa, hwb] at hm
    step as ⟨f,hf⟩
    apply spec_mono (compress_hash key m 0#u32 64#u32 f _ hm (by simp [Blake3Chunk.write]))
    intro z hz
    have pref : (span p start.val len.val).take n.val = span p start.val n.val := by
      rw [span, List.take_take, Nat.min_eq_left (by omega)]
      rfl
    have rest : (span p start.val len.val).drop n.val = span p i.val size.val := by
      rw [suffix, hi, hs]
    have ctrEq : ctr.val = counter.val + k.val := by scalar_tac
    have flagsEq : f.val = 20 + if root then 8 else 0 := by rw [hf,hflags]; omega
    rw [Hash.tree, dite_eq_right (by omega), hz, ha, hb, flagsEq, ← pref, ← rest, ctrEq]
    simp only [e, Nat.add_sub_cancel, hn, hk]
    rfl
termination_by len.val
decreasing_by
  all_goals simp only [show (1024#usize).val = 1024 by rfl] at *
  all_goals omega

theorem domain_key (label : Slice U8) :
    RustRoster.domain_key label ⦃ z => words z = Blake3Chunk.load 8 (bytes label) ⦄ := by
  unfold RustRoster.domain_key
  apply spec_bind (load label)
  intro v eq
  simp (disch := decide) only [index, bind_ok, spec_ok]
  apply Vector.ext
  intro j hj
  change j < 8 at hj
  have cell : (words v)[j]'(by simp; omega) = (Blake3Chunk.load 8 (bytes label))[j] := by
    rw [eq]
    simp [Blake3Chunk.load]
  rw [← cell]
  simp only [get, Array.make_val]
  interval_cases j <;> rfl

/-- Hash exactly the statement, explicit roster and hints in that order.
    The tree is independent of the two internal slice boundaries. -/
theorem statement_hash (st rows hints : Slice U8)
    (cap : (contents (st,rows,hints)).length ≤ 1048576) :
    RustRoster.statement_hash st rows hints ⦃ out =>
      ∃ seed, out = some seed ∧ rootBytes seed =
        Hash.hash "flat/input" (contents (st,rows,hints)) ⦄ := by
  have sum := cap
  rw [total] at sum
  unfold RustRoster.statement_hash
  dsimp only
  split
  · scalar_tac
  split
  · scalar_tac
  split
  · scalar_tac
  step as ⟨pairSize,hp⟩
  step as ⟨len,hl⟩
  have size : len.val = (contents (st,rows,hints)).length := by rw [total]; scalar_tac
  split
  · scalar_tac
  rw [lift,bind_ok]
  apply spec_bind (domain_key _)
  intro key hk
  have correct : words key = Hash.key "flat/input" := by
    rw [hk, Hash.key]
    apply congrArg (Blake3Chunk.load 8)
    simp [bytes]
    decide +kernel
  apply spec_bind (keyed_tree key (st, rows, hints) 0#usize len 0#u32 true cap
    (by simp [size]) (by simpa [size] using cap))
  intro cv eq
  apply spec_bind (write cv)
  intro out hb
  rw [spec_ok]
  refine ⟨out, rfl, ?_⟩
  rw [hb, eq, correct, size, Hash.hash]
  simp [span, -total]

theorem statement_hash_overflow (st rows hints : Slice U8)
    (big : 1048576 < (contents (st,rows,hints)).length) :
    RustRoster.statement_hash st rows hints ⦃ out => out = none ⦄ := by
  rw [total] at big
  unfold RustRoster.statement_hash
  dsimp only
  split
  · rw [spec_ok]
  split
  · rw [spec_ok]
  split
  · rw [spec_ok]
  step as ⟨pairSize,hp⟩
  step as ⟨len,hl⟩
  rw [ite_eq_left (by scalar_tac), spec_ok]

end Compact.Portable.Standard
