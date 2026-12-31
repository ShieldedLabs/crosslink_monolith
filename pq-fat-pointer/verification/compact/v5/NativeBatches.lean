module
public import NativePending

/-! Lift a front trace to the extracted vector readers, preserving order
    and the exact remaining events. Empty vectors consume no event. -/
@[expose] public section
namespace Compact.Portable.NativeInitial
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol
open ReaderNonce ReaderTranscript RustNonce
set_option maxHeartbeats 1200000

variable {raw : Bytes} {last : Cursor} {t : T} {es rest : List Event}
    {xs : Algebra.Point} {n : Usize}

private theorem draw_many (xs : Algebra.Point) (acc : List E)
    (pending : Pending raw last t (xs.map Event.challenge ++ rest)) :
    ∃ ys u, sampleCalls xs.length t acc = ok (acc ++ ys,u) ∧
      ys.map scalar = xs ∧ Pending raw last u rest := by
  induction xs generalizing t acc with
  | nil => exact ⟨[],t,by simp [sampleCalls],rfl,pending⟩
  | cons x xs ih =>
    obtain ⟨y,u,call,same,next⟩ := Pending.sample pending
    obtain ⟨ys,b,run,eq,post⟩ := ih (acc ++ [y]) next
    exact ⟨y::ys,b,by simp [sampleCalls,call,run],by simp [same,eq],post⟩

private theorem value_many (xs : Algebra.Point) (acc : List E)
    (pending : Pending raw last t (xs.map Event.value ++ rest)) :
    ∃ ys u, repeatRead xs.length t acc = ok (.Ok (acc ++ ys),u) ∧
      ys.map scalar = xs ∧ Pending raw last u rest := by
  induction xs generalizing t acc with
  | nil => exact ⟨[],t,by simp [repeatRead],rfl,pending⟩
  | cons x xs ih =>
    obtain ⟨y,u,call,same,next⟩ := Pending.value pending
    obtain ⟨ys,b,run,eq,post⟩ := ih (acc ++ [y]) next
    exact ⟨y::ys,b,by simp [repeatRead,call,run],by simp [same,eq],post⟩

theorem Pending.samples (h : Pending raw last t (xs.map Event.challenge ++ rest))
    (size : xs.length = n.val) :
    ∃ ys u, transcript.Transcript.samples t n = ok (ys,u) ∧
      ys.val.map scalar = xs ∧ ys.val.length = n.val ∧ Pending raw last u rest := by
  obtain ⟨out,u,done,same,next⟩ := draw_many xs [] h
  rw [size,←samples_repeat,List.nil_append] at done
  cases run : transcript.Transcript.samples t n using Result.cases with
  | ret z =>
    obtain ⟨ys,b⟩ := z
    simp [sampleList,run] at done
    obtain ⟨rfl,rfl⟩ := done
    exact ⟨ys,b,rfl,same,by rw [←size,←same,List.length_map],next⟩
  | div => simp [sampleList,run] at done
  | vis => simp [sampleList,run] at done

theorem Pending.scalars (h : Pending raw last t (xs.map Event.value ++ rest))
    (size : xs.length = n.val) :
    ∃ ys u, transcript.Transcript.next_scalars t n = ok (.Ok ys,u) ∧
      ys.val.map scalar = xs ∧ ys.val.length = n.val ∧ Pending raw last u rest := by
  obtain ⟨out,u,done,same,next⟩ := value_many xs [] h
  rw [size,←scalars_repeat,List.nil_append] at done
  cases run : transcript.Transcript.next_scalars t n using Result.cases with
  | ret z =>
    obtain ⟨(_|err),b⟩ := z
    · rename_i ys
      simp [eraseVec,listResult,run] at done
      obtain ⟨rfl,rfl⟩ := done
      exact ⟨ys,b,rfl,same,by rw [←size,←same,List.length_map],next⟩
    · simp [eraseVec,listResult,run] at done
  | div => simp [eraseVec,run] at done
  | vis => simp [eraseVec,run] at done

theorem Pending.drawn (pending : Pending raw last t es)
    (read : (Algebra.many n.val Algebra.sample).run es = some (xs,rest)) :
    ∃ ys u, transcript.Transcript.samples t n = ok (ys,u) ∧
      WhirBatch.point (WhirFlow.vector ys) = xs ∧ ys.val.length = n.val ∧
      Pending raw last u rest := by
  obtain ⟨size,rfl⟩ := WhirFlow.sequence _ _ WhirFlow.challenge_read read
  obtain ⟨ys,u,run,same,size',next⟩ := pending.samples size
  exact ⟨ys,u,run,by rw [WhirFlow.vector_agreement,same],size',next⟩

theorem Pending.values (pending : Pending raw last t es)
    (read : (Algebra.many n.val Algebra.value).run es = some (xs,rest)) :
    ∃ ys u, transcript.Transcript.next_scalars t n = ok (.Ok ys,u) ∧
      WhirBatch.point (WhirFlow.vector ys) = xs ∧ ys.val.length = n.val ∧
      Pending raw last u rest := by
  obtain ⟨size,rfl⟩ := WhirFlow.sequence _ _ WhirFlow.value_read read
  obtain ⟨ys,u,run,same,size',next⟩ := pending.scalars size
  exact ⟨ys,u,run,by rw [WhirFlow.vector_agreement,same],size',next⟩

end Compact.Portable.NativeInitial
