module
public import NativeXof
public import TapeBuffer

@[expose] public section
namespace Compact.Portable.TapeBuffer
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol TapeSponge

abbrev nativeStep := RustRoster.VerifierStep.Insts.Rust_rosterTapeXof

theorem native_step_law : Law nativeStep := by
  intro p size
  have fits : p.val.length ≤ 1024 := by simpa [bytes] using size.trans (by decide)
  change RustRoster.VerifierStep.Insts.Rust_rosterTapeXof.output p ⦃ out => written out = image (bytes p) ⦄
  simp only [RustRoster.VerifierStep.Insts.Rust_rosterTapeXof.output]
  apply spec_bind (verifier_transcript_step_exact p fits)
  rintro o ⟨lo,hi,rfl,hl,hh⟩
  rw [spec_ok]
  have small : (bytes p).length ≤ 1024 := by omega
  have low := hl
  rw [Hash.hash,Hash.tree,dite_eq_left small] at low
  exact Prod.ext low hh

theorem native_init (iv seed : Root) :
    RustRoster.verifier_tape_init iv seed ⦃ out =>
      Represents out ⟨Hash.hash "FS/init" (rootBytes iv ++ rootBytes seed),[]⟩ ⦄ := by
  unfold RustRoster.verifier_tape_init
  apply spec_bind (verifier_transcript_init_exact iv seed)
  intro raw h
  rw [← h]
  exact reset raw

theorem native_squeeze (t : Buffer) (s : Sponge) (rep : Represents t s) :
    RustRoster.verifier_tape_squeeze t ⦃ out =>
      rootBytes out.1 = (image (frame s)).1 ∧ Represents out.2 (squeeze s).2.2 ⦄ :=
  extract nativeStep native_step_law t s rep

theorem native_absorb (t : Buffer) (s : Sponge) (rep : Represents t s)
    (slot : Root) (msg : Bytes) (size : msg.length = 24) (tag : Nat)
    (contents : rootBytes slot = msg ++ littleEndian 8 tag) :
    RustRoster.verifier_tape_absorb t slot ⦃ out => Represents out (absorb s msg tag) ⦄ :=
  observe nativeStep native_step_law t s rep slot msg size tag contents

end Compact.Portable.TapeBuffer
