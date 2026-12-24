module
public import StandardRoster

@[expose] public section
namespace NamedRoster.Hash
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open Compact.Portable.Standard

def leafDomain : List UInt8 :=
  "crosslink_zkp_epoch 2026-12-18 roster leaf v1".toList.map (fun c => UInt8.ofNat c.toNat)

def nodeDomain : List UInt8 :=
  "crosslink_zkp_epoch 2026-12-18 roster node v1".toList.map (fun c => UInt8.ofNat c.toNat)

private theorem context_key (context : Slice U8) (small : context.val.length ≤ 64) :
    RustRoster.context_key context ⦃ key =>
      words key = Blake3Chunk.stream Blake3Chunk.iv 32 true (bytes context) 0 ⦄ := by
  unfold RustRoster.context_key
  exact single _ _ _ small

private theorem stream88 (key : Blake3Chunk.CV) (row : List UInt8) (sz : row.length = 88) :
    Blake3Chunk.stream key 64 true row 0 =
      Blake3Chunk.compress
        (Blake3Chunk.compress key (Blake3Chunk.load 16 (row.take 64)) 0 0 64 65)
        (Blake3Chunk.load 16 (row.drop 64)) 0 0 24 74 := by
  have head : (row.take 64).length = 64 := by simp [List.length_take, sz]
  have tail : (row.drop 64).length = 24 := by simp [sz]
  rw [Blake3Chunk.stream, ite_eq_right (by omega)]
  rw [Blake3Chunk.stream, ite_eq_left (by omega)]
  simp only [Blake3Chunk.block, head, tail]
  rfl

theorem leaf (row : Slice U8) (size : row.val.length = 88) :
    standard.leaf row ⦃ out =>
      some (rootBytes out) = Blake3Chunk.derive leafDomain (bytes row) ⦄ := by
  unfold standard RustRoster.Standard.Insts.Rust_rosterRosterHash
  simp only [RustRoster.Standard.Insts.Rust_rosterRosterHash.leaf, lift, bind_ok]
  split
  · scalar_tac
  apply spec_bind (context_key _ (by decide))
  intro key derived
  step as ⟨head, tail, _, _, headSlice, tailSlice⟩
  apply spec_bind (load head)
  intro input first
  apply spec_bind (compress key input _ _ _ _)
  intro cv compressed
  apply spec_bind (load tail)
  intro input2 second
  apply spec_bind (compress cv input2 _ _ _ _)
  intro digest result
  apply spec_mono (write digest)
  intro out eq
  have full : (bytes row).length = 88 := by rwa [bytes_length]
  have hb : bytes head = (bytes row).take 64 := by simp [bytes, headSlice]
  have tb : bytes tail = (bytes row).drop 64 := by simp [bytes, tailSlice]
  rw [eq, result, second, compressed, first, derived, hb, tb]
  rw [Blake3Chunk.derive, ite_eq_left ⟨by decide +kernel, by omega⟩]
  dsimp only
  rw [stream88 _ _ full]
  rfl

theorem node (left right : Root) :
    standard.node left right ⦃ out =>
      some (rootBytes out) = Blake3Chunk.derive nodeDomain (rootBytes left ++ rootBytes right) ⦄ := by
  unfold standard RustRoster.Standard.Insts.Rust_rosterRosterHash
  simp only [RustRoster.Standard.Insts.Rust_rosterRosterHash.node, lift, bind_ok]
  apply spec_bind (context_key _ (by decide))
  intro key derived
  apply spec_bind (join left right)
  intro packed joined
  apply spec_bind (single key _ packed.to_slice (by simp))
  intro digest evaluated
  apply spec_mono (write digest)
  intro out eq
  rw [eq, evaluated, joined, derived, Blake3Chunk.derive]
  rw [ite_eq_left ⟨by decide +kernel, by simp⟩]
  rfl

end NamedRoster.Hash
