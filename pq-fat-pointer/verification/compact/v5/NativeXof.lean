module
public import SmallXof
public import StandardRoster

@[expose] public section
namespace Compact.Portable.TapeSponge
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol
set_option maxHeartbeats 1000000

theorem whir_parent_exact (a b : Root) :
    RustRoster.whir_parent a b ⦃ out => rootBytes out = Hash.hash "WHIR/node" (rootBytes a ++ rootBytes b) ⦄ := by
  unfold RustRoster.whir_parent
  apply spec_bind (Standard.join a b)
  intro input view
  simp only [lift,bind_ok]
  let tag := (Array.make 22#usize [
        67#u8, 114#u8, 111#u8, 115#u8, 115#u8, 108#u8, 105#u8, 110#u8, 107#u8,
        47#u8, 118#u8, 51#u8, 47#u8, 87#u8, 72#u8, 73#u8, 82#u8, 47#u8, 110#u8,
        111#u8, 100#u8, 101#u8
        ]).to_slice
  have domain : bytes tag = label "WHIR/node" := by simp [tag,bytes,Array.val_to_slice,Aeneas.Std.Array.make,Array.from_val,label] <;> decide +kernel
  have short : tag.val.length ≤ 32 := by decide +kernel
  apply spec_bind (domain_exact "WHIR/node" tag (input.to_slice) domain short (by simp [input.property]))
  rintro _ ⟨l,h,rfl,hl,_⟩
  simp [spec_ok,hl,view]

theorem whir_leaf_exact (input : Slice U8) (small : input.val.length ≤ 1024) :
    RustRoster.whir_leaf input ⦃ out => ∃ z, out = some z ∧ rootBytes z = Hash.hash "WHIR/leaf" (bytes input) ⦄ := by
  unfold RustRoster.whir_leaf
  simp only [lift,bind_ok]
  let tag := (Array.make 22#usize [
        67#u8, 114#u8, 111#u8, 115#u8, 115#u8, 108#u8, 105#u8, 110#u8, 107#u8,
        47#u8, 118#u8, 51#u8, 47#u8, 87#u8, 72#u8, 73#u8, 82#u8, 47#u8, 108#u8,
        101#u8, 97#u8, 102#u8
        ]).to_slice
  have domain : bytes tag = label "WHIR/leaf" := by simp [tag,bytes,Array.val_to_slice,Aeneas.Std.Array.make,Array.from_val,label] <;> decide +kernel
  have short : tag.val.length ≤ 32 := by decide +kernel
  apply spec_bind (domain_exact "WHIR/leaf" tag (input) domain short small)
  rintro _ ⟨l,h,rfl,hl,_⟩
  change (ok (some l) : Result (Option Root)) ⦃ out =>
    ∃ z, out = some z ∧ rootBytes z = Hash.hash "WHIR/leaf" (bytes input) ⦄
  rw [spec_ok]
  exact ⟨l,rfl,hl⟩

theorem verifier_transcript_init_exact (a b : Root) :
    RustRoster.verifier_transcript_init a b ⦃ out => rootBytes out = Hash.hash "FS/init" (rootBytes a ++ rootBytes b) ⦄ := by
  unfold RustRoster.verifier_transcript_init
  apply spec_bind (Standard.join a b)
  intro input view
  simp only [lift,bind_ok]
  let tag := (Array.make 20#usize [
        67#u8, 114#u8, 111#u8, 115#u8, 115#u8, 108#u8, 105#u8, 110#u8, 107#u8,
        47#u8, 118#u8, 51#u8, 47#u8, 70#u8, 83#u8, 47#u8, 105#u8, 110#u8,
        105#u8, 116#u8
        ]).to_slice
  have domain : bytes tag = label "FS/init" := by simp [tag,bytes,Array.val_to_slice,Aeneas.Std.Array.make,Array.from_val,label] <;> decide +kernel
  have short : tag.val.length ≤ 32 := by decide +kernel
  apply spec_bind (domain_exact "FS/init" tag (input.to_slice) domain short (by simp [input.property]))
  rintro _ ⟨l,h,rfl,hl,_⟩
  simp [spec_ok,hl,view]

theorem verifier_transcript_step_exact (input : Slice U8) (small : input.val.length ≤ 1024) :
    RustRoster.verifier_transcript_step input ⦃ out => ∃ lo hi, out = some (lo,hi) ∧ rootBytes lo = Hash.hash "FS/step" (bytes input) ∧
          rootBytes hi = Blake3Chunk.write (Hash.chunk (Hash.key "FS/step") (bytes input) 0 24).2 ⦄ := by
  unfold RustRoster.verifier_transcript_step
  simp only [lift,bind_ok]
  let tag := (Array.make 20#usize [
        67#u8, 114#u8, 111#u8, 115#u8, 115#u8, 108#u8, 105#u8, 110#u8, 107#u8,
        47#u8, 118#u8, 51#u8, 47#u8, 70#u8, 83#u8, 47#u8, 115#u8, 116#u8,
        101#u8, 112#u8
        ]).to_slice
  have domain : bytes tag = label "FS/step" := by simp [tag,bytes,Array.val_to_slice,Aeneas.Std.Array.make,Array.from_val,label] <;> decide +kernel
  have short : tag.val.length ≤ 32 := by decide +kernel
  apply spec_mono (domain_exact "FS/step" tag (input) domain short small)
  rintro _ ⟨l,h,eq,hl,hh⟩
  exact ⟨l,h,eq,hl,hh⟩
end Compact.Portable.TapeSponge
