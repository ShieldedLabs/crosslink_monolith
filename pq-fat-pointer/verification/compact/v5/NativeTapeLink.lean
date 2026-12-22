module
public import NativeTapeWords
public import ReaderNonceMix

@[expose] public section
namespace Compact.Portable.TapeBuffer
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol TapeSponge RustNonce
set_option maxHeartbeats 1100000

private theorem found {α : Type} {x : Result α} {P : α → Prop}
    (h : spec x P) : ∃ a, x = ok a ∧ P a := by
  cases x using Result.cases with
  | ret a => exact ⟨a,rfl,(spec_ok _).mp h⟩
  | vis => simp at h
  | div => simp at h

private theorem digest_inj : Function.Injective rootBytes := by
  have recover (x : Root) : (rootBytes x).map (fun b => (⟨b.toBitVec⟩ : U8)) = x.val := by
    simp [rootBytes,Function.comp_def]
  intro p q h
  apply Aeneas.Std.Array.ext
  rw [← recover p,h,recover]

private theorem word_inj : Function.Injective (fun x : U64 => x.val) :=
  fun _ _ h => UScalar.eq_of_val_eq h

theorem native_output (p : Slice U8) : nativeStep.output p = portable.output p := by
  by_cases fits : (bytes p).length ≤ 1024
  · have size : p.val.length ≤ 1024 := by simpa [bytes] using fits
    obtain ⟨o,run,⟨a,b,eq,lo,hi⟩⟩ := found (verifier_transcript_step_exact p size)
    subst o
    rw [Hash.hash,Hash.tree,dite_eq_left fits] at lo
    obtain ⟨⟨c,d⟩,ref,h⟩ := found (xof_spec "FS/step" (by simp [label]; decide +kernel) _ fits)
    have ac := digest_inj ((congrArg Prod.fst h).trans lo.symm)
    have bd := digest_inj ((congrArg Prod.snd h).trans hi.symm)
    change RustRoster.VerifierStep.Insts.Rust_rosterTapeXof.output p = _
    change c = a at ac
    change d = b at bd
    simp [RustRoster.VerifierStep.Insts.Rust_rosterTapeXof.output,run,portable,size,ref,ac,bd]
  · have size : ¬ p.val.length ≤ 1024 := by simpa [bytes] using fits
    have failed : RustRoster.verifier_transcript_step p ⦃ out => out = none ⦄ := by
      unfold RustRoster.verifier_transcript_step
      simp only [lift,bind_ok]
      apply spec_mono (xof_raw _ p)
      intro out h
      exact (by simpa [size] using h)
    obtain ⟨r,eq,e⟩ := found failed
    subst r
    change RustRoster.VerifierStep.Insts.Rust_rosterTapeXof.output p = _
    simp [RustRoster.VerifierStep.Insts.Rust_rosterTapeXof.output,eq,portable,size]

theorem native_step_eq : nativeStep = portable :=
  congrArg (fun output => (⟨output⟩ : RustRoster.TapeXof Unit)) (funext native_output)

theorem slot_eq (a b c tag : U64) :
    RustRoster.verifier_slot a b c tag = ok (TapeBufferReader.encode (a,b,c) tag.val) := by
  obtain ⟨out,run,hw⟩ := found (native_slot a b c tag)
  rw [run]
  congr 1
  apply digest_inj
  rw [hw,TapeBufferReader.encode_exact]
  simp [TapeDigest.slot,TapeDigest.triple,List.append_assoc]

theorem words_eq (r : Root) :
    RustRoster.verifier_words r = ok (Array.make 4#usize [
      RustNonce.word (rootBytes r),RustNonce.word ((rootBytes r).drop 8),
      RustNonce.word ((rootBytes r).drop 16),RustNonce.word ((rootBytes r).drop 24)]) := by
  obtain ⟨out,run,h⟩ := found (native_words r)
  rw [run]
  congr 1
  apply Aeneas.Std.Array.ext
  have same : ∀ bs : Bytes, (RustNonce.word bs).val = low 8 bs := fun bs =>
    Nat.mod_eq_of_lt (ReaderNonce.low_bound bs)
  apply word_inj.list_map
  simp [h,Aeneas.Std.Array.make,Array.from_val,same]

theorem init_eq (a b : Root) :
    RustRoster.verifier_tape_init a b = proof_hash.Transcript.new a b := by
  unfold RustRoster.verifier_tape_init proof_hash.Transcript.new
  obtain ⟨x,rx,hx⟩ := found (verifier_transcript_init_exact a b)
  have sa : (rootBytes a).length = 32 := by simp
  have sb : (rootBytes b).length = 32 := by simp
  obtain ⟨⟨lo,hi⟩,ref,hr,_⟩ := found (init_hash (rootBytes a) (rootBytes b) sa sb)
  have eq := digest_inj (hr.trans hx.symm)
  change lo = x at eq
  simp [rx,ref,eq]

end Compact.Portable.TapeBuffer
