module
public import TapeSponge

@[expose] public section
namespace Compact.Portable.TapeSponge
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol
set_option maxHeartbeats 1000000

def smallExpected (tag body : Slice U8) : Bytes × Bytes :=
  let z := Hash.chunk (Blake3Chunk.load 8 (bytes tag)) (bytes body) 0 24
  (Blake3Chunk.write z.1,Blake3Chunk.write z.2)

theorem xof_raw (tag body : Slice U8) :
    RustRoster.keyed_small_xof tag body ⦃ out =>
      if tag.val.length ≤ 32 ∧ body.val.length ≤ 1024 then
        ∃ z, out = some z ∧ written z = smallExpected tag body
      else out = none ⦄ := by
  rw [RustRoster.keyed_small_xof]
  by_cases ht : tag.val.length ≤ 32
  · have goodTag : ¬ tag.len > 32#usize := by scalar_tac
    simp only [goodTag,ite_false,ht,true_and]
    by_cases hb : body.val.length ≤ 1024
    · have goodBody : ¬ body.len > 1024#usize := by scalar_tac
      simp only [goodBody,ite_false,hb,ite_true]
      let empty := (Std.Array.empty U8).to_slice
      let parts := (body,empty,empty)
      have data : Standard.contents parts = bytes body := by
        simp [parts,empty,Standard.contents,bytes,Array.val_to_slice,Std.Array.empty]
      have count : body.len.val = (bytes body).length := by simp [bytes]
      have size : (bytes body).length = body.val.length := List.length_map _
      apply spec_bind (Standard.domain_key tag)
      intro key hk
      simp only [lift,bind_ok]
      apply spec_bind (Standard.keyed_chunk key parts 0#usize body.len 0#u32 24#u32
        (by rw [data]; omega) (by simp [count,data]) (by omega) (by decide))
      rintro ⟨lo,hi⟩ h
      simp only [Standard.pair,Standard.span,data,count,
        show (0#usize).val = 0 by rfl,List.drop_zero,List.take_length] at h
      apply spec_bind (Standard.write lo)
      intro a ha
      apply spec_bind (Standard.write hi)
      intro b hb'
      have low := congrArg Prod.fst h
      have high := congrArg Prod.snd h
      dsimp only at low high
      rw [spec_ok]
      exact ⟨(a,b),rfl,by simp [written,ha,hb',low,high,hk,smallExpected]⟩
    · have bad : body.len > 1024#usize := by scalar_tac
      simp [bad,hb,spec_ok]
  · have bad : tag.len > 32#usize := by scalar_tac
    simp [bad,ht,spec_ok]


theorem domain_exact (tagName : String) (tag body : Slice U8)
    (domain : bytes tag = label tagName)
    (boundedTag : tag.val.length ≤ 32) (boundedData : body.val.length ≤ 1024) :
    RustRoster.keyed_small_xof tag body ⦃ out =>
      ∃ lo hi, out = some (lo,hi) ∧ rootBytes lo = Hash.hash tagName (bytes body) ∧
        rootBytes hi = Blake3Chunk.write (Hash.chunk (Hash.key tagName) (bytes body) 0 24).2 ⦄ := by
  apply spec_mono (xof_raw tag body)
  intro o h
  simp only [boundedTag,boundedData,and_self,ite_true] at h
  obtain ⟨⟨lo,hi⟩,eq,both⟩ := h
  simp only [smallExpected,domain,label,written,Prod.mk.injEq] at both
  refine ⟨lo,hi,eq,?_,both.2⟩
  have small : (bytes body).length ≤ 1024 := by simpa only [bytes,List.length_map] using boundedData
  rw [both.1,Hash.hash,Hash.tree,dite_eq_left small]
  rfl

end Compact.Portable.TapeSponge
