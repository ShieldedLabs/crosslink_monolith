module
public import WhirConsumed
public import WhirFinal
public import WhirFront

/-! The native loops for next_scalars and samples agree with the exact
    consumed segment, including empty batches. A pending challenge is
    consumed only by the first actual sample. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open Aeneas Aeneas.Std Result WP RustPilot alloc.vec FlatProtocol RustNonce
open ReaderNonce ReaderTranscript
set_option maxHeartbeats 1400000

def vector (xs : Vec E) : WhirBatch.VectorE :=
  Vec.from (xs.val.map element) (by rw [List.length_map]; exact xs.property)

theorem vector_agreement (xs : Vec E) :
    WhirBatch.point (vector xs) = xs.val.map scalar := by
  simp [WhirBatch.point,vector,Vec.from_val,List.map_map,Function.comp_def,agreement]

variable {p : Input} {t : T} {es rest : List Event} {n : Usize} {xs : Algebra.Point}

private theorem take_draws (xs : Algebra.Point) (acc : List E)
    (pending : Progress p t (xs.map Event.challenge ++ rest)) :
    ∃ ys u, sampleCalls xs.length t acc = ok (acc ++ ys,u) ∧
      ys.map scalar = xs ∧ Progress p u rest := by
  induction xs generalizing t acc with
  | nil => exact ⟨[],t,by simp [sampleCalls],rfl,pending⟩
  | cons x xs ih =>
    obtain ⟨y,u,call,same,next⟩ := sample pending
    obtain ⟨ys,b,run,eq,last⟩ := ih (acc ++ [y]) next
    exact ⟨y::ys,b,by simp [sampleCalls,call,run],by simp [same,eq],last⟩

private theorem take_values (xs : Algebra.Point) (acc : List E)
    (pending : Progress p t (xs.map Event.value ++ rest)) :
    ∃ ys u, repeatRead xs.length t acc = ok (.Ok (acc ++ ys),u) ∧
      ys.map scalar = xs ∧ Progress p u rest := by
  induction xs generalizing t acc with
  | nil => exact ⟨[],t,by simp [repeatRead],rfl,pending⟩
  | cons x xs ih =>
    obtain ⟨y,u,call,same,next⟩ := value pending
    obtain ⟨ys,b,run,eq,last⟩ := ih (acc ++ [y]) next
    exact ⟨y::ys,b,by simp [repeatRead,call,run],by simp [same,eq],last⟩

theorem samples (pending : Progress p t es)
    (read : (Algebra.many n.val Algebra.sample).run es = some (xs,rest)) :
    ∃ ys u, transcript.Transcript.samples t n = ok (ys,u) ∧
      WhirBatch.point (vector ys) = xs ∧ (WhirBatch.point (vector ys)).length = n.val ∧
      Progress p u rest := by
  obtain ⟨size,rfl⟩ := sequence _ _ challenge_read read
  obtain ⟨out,u,done,same,next⟩ := take_draws xs [] pending
  rw [size,←samples_repeat,List.nil_append] at done
  cases run : transcript.Transcript.samples t n using Result.cases with
  | ret z =>
    obtain ⟨ys,b⟩ := z
    simp [sampleList,run] at done
    obtain ⟨rfl,rfl⟩ := done
    exact ⟨ys,b,rfl,by rw [vector_agreement,same],by rw [vector_agreement,same,size],next⟩
  | div => simp [sampleList,run] at done
  | vis => simp [sampleList,run] at done

theorem scalars (pending : Progress p t es)
    (read : (Algebra.many n.val Algebra.value).run es = some (xs,rest)) :
    ∃ ys u, transcript.Transcript.next_scalars t n = ok (.Ok ys,u) ∧
      WhirBatch.point (vector ys) = xs ∧ (WhirBatch.point (vector ys)).length = n.val ∧
      Progress p u rest := by
  obtain ⟨size,rfl⟩ := sequence _ _ value_read read
  obtain ⟨out,u,done,same,next⟩ := take_values xs [] pending
  rw [size,←scalars_repeat,List.nil_append] at done
  cases run : transcript.Transcript.next_scalars t n using Result.cases with
  | ret z =>
    obtain ⟨(_|err),b⟩ := z
    · rename_i ys
      simp [eraseVec,listResult,run] at done
      obtain ⟨rfl,rfl⟩ := done
      exact ⟨ys,b,rfl,by rw [vector_agreement,same],by rw [vector_agreement,same,size],next⟩
    · simp [eraseVec,listResult,run] at done
  | div => simp [eraseVec,run] at done
  | vis => simp [eraseVec,run] at done

end Compact.Portable.WhirFlow
