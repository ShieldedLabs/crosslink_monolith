module
public import NativeEndian

/-! The derive-key domain and material at the exact application call. -/
@[expose] public section
namespace Compact.Portable.NativeInstance
open Aeneas Aeneas.Std Result WP RustPilot RustInstance FlatSpec
set_option maxHeartbeats 1050000

theorem string_bytes (s : String) (h : s.toByteArray.size ≤ U32.max) :
    bytes (toStr s h) = s.toUTF8.toList := by
  simp [bytes,toStr,Function.comp_def]

theorem identity (st : statement.Statement) :
    statement.Vote.identity st.context.vote = ok (asRoot (typed st).vote.identity) := by
  unfold statement.Vote.identity
  simp only [lift,bind_ok,statement.derive]
  apply congrArg Result.ok
  apply congrArg asRoot
  apply Subtype.ext
  simp only [FlatSpec.Vote.identity,voteWire_bytes,string_bytes,voteDomain]
  apply congrArg (ApplicationHash.derive _)
  change (bytes st.context.vote.«namespace».to_slice ++ (bytes st.context.vote.tfc_hash.to_slice ++
      (bytes (core.num.U64.to_le_bytes st.context.vote.height).to_slice ++
       (bytes (core.num.U32.to_le_bytes st.context.vote.round).to_slice ++ [])))) = _
  rw [TapeBuffer.native_le_bytes,le32,List.append_nil]
  rfl

end Compact.Portable.NativeInstance
