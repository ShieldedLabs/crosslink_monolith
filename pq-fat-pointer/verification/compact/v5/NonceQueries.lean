module
public import FrontStorage

/-! A checked nonce followed by the production query sampler. -/
@[expose] public section
namespace Compact.Portable.ReadStore
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce RustNonce

theorem opening_queries (tail : Bytes) (t : T) (c : Cursor) (left k : Nat)
    (lo : 1 ≤ k) (hi : k ≤ 1024) (v : FlatProtocol.Level)
    (member : v ∈ levels (shape k)) (s : FrontReader.State t c)
    (q : TapeSchedule.Ready (24+left) c) (enabled : t.checked = true)
    (p : Paths tail t c) :
    transcript.Transcript.grind_check t 17#u32 ⦃ out =>
      match out.1 with
      | .Err _ => grind.run c = none
      | .Ok _ => ∃ (z : Cursor) (d n : Usize) (qs : PositionLoop.Buffer) (u : T),
          grind.run c = some ((),z) ∧ d.val = v.depth ∧ n.val = v.count ∧
          RustGeometry.positions NativePositions.adapter out.2 d n = ok (.Ok qs,u) ∧
          NativePositions.Exact out.2 z v qs u ∧
          TapeSchedule.Ready left (NativePositions.after v z) ∧
          Paths tail u (NativePositions.after v z) ⦄ := by
  apply spec_mono (grind_paths tail t c left s q enabled p)
  rintro ⟨status,t'⟩ h
  cases status with
  | Err e => exact h
  | Ok a =>
    obtain ⟨z,step,state,_,budget,paths⟩ := h
    obtain ⟨d,n,qs,u,depth,count,run,exactPos,_,_,ready⟩ :=
      NativePositions.signers k lo hi v member t' z state
    exact ⟨z,d,n,qs,u,step,depth,count,run,exactPos,ready left budget,
      position_paths state exactPos paths⟩

end Compact.Portable.ReadStore
