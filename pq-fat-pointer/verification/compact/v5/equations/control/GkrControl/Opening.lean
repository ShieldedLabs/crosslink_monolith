module
public import GkrControl.Linear
/-! Preserve the two different concatenation orders and all limbs of
    the caller-facing opening. Neither vector is silently truncated. -/
@[expose] public section
namespace RustGkrControl
open Aeneas Aeneas.Std Result alloc.vec FlatProtocol
open RustReduction (value)
open RustGkrTape (Data)
open ScalarBridge (scalar)
noncomputable section

structure Emitted (r : ops.Reduction) (q : Data) (o : ops.BlakeOpening) : Prop where
  point : o.point.val.map scalar = q.point ++ r.point.val.map value
  slices : o.slices.val.map scalar = q.slices
  memory : o.memory_point.val.map scalar = r.point.val.map value ++ q.memory
  limbs : o.memory_values.val.map scalar = [q.low,q.high,0]

theorem to_vector (xs : List ops.F192) (h : xs.length ≤ Usize.max) :
    ∃ v, collect xs = ok v ∧ v.val.map scalar = xs.map value := by
  unfold collect
  rw [dite_eq_left h]
  refine ⟨_,rfl,?_⟩
  rw [Vec.from_val,List.map_map]
  rfl

theorem all_fields (r : ops.Reduction) (q : Data) (p s m : Vec ops.F192) (a b : ops.F192)
    (room : r.point.val.length + 8 ≤ Usize.max)
    (hp : p.val.map value = q.point)
    (hs : s.val.map value = q.slices)
    (hm : m.val.map value = q.memory) (ha : value a = q.low) (hb : value b = q.high) :
    ∃ o, ops.opening r p s m (Array.make 2#usize [a,b]) = ok o ∧ Emitted r q o := by
  have wp : p.val.length = 8 := by
    simpa only [Data.point,List.length_map,q.word_count] using congrArg List.length hp
  have lanes : m.val.length = 4 := by
    simpa only [List.length_map,q.memory_count] using congrArg List.length hm
  obtain ⟨v,run,vals⟩ := to_vector (p.val ++ r.point.val) (by rw [List.length_append]; omega)
  obtain ⟨u,step,words⟩ := to_vector (r.point.val ++ m.val) (by rw [List.length_append]; omega)
  rw [List.map_append,hp] at vals
  rw [List.map_append,hm] at words
  simp only [ops.opening,run,step,bind_ok,lo,hi,ops.F192.ZERO,RustReduction.ops.F192.ZERO]
  refine ⟨_,rfl,vals,?_,words,?_⟩
  · simp only [vectorMap,Vec.from_val,List.map_map]
    exact hs
  · change [value a,value b,0] = _
    rw [ha,hb]
end
end RustGkrControl
