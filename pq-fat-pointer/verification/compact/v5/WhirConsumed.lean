module
import all Init.Control.State
import all Init.Control.Option
public import WhirFlow

/-! Invert successful arithmetic reads into their exact event sequences.
    In particular a challenge cannot be supplied by a value event. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1150000

theorem unbind {α β : Type} {f : Read α} {g : α → Read β} {es rest : List Event} {y : β}
    (h : (f >>= g).run es = some (y,rest)) :
    ∃ x mid, f.run es = some (x,mid) ∧ (g x).run mid = some (y,rest) := by
  cases h₁ : f.run es with
  | none => simp [h₁] at h
  | some p => obtain ⟨x,mid⟩ := p; exact ⟨x,mid,rfl,by simpa [h₁] using h⟩

private theorem fail (es : List Event) : (failure : Read Scalar).run es = none := rfl

theorem challenge_read {es rest : List Event} {x : Scalar}
    (h : sample.run es = some (x,rest)) : es = .challenge x :: rest := by
  cases es with
  | nil => contradiction
  | cons e es =>
    cases e <;> simp [sample,pop,fail] at h
    rw [h.1,h.2]

theorem value_read {es rest : List Event} {x : Scalar}
    (h : value.run es = some (x,rest)) : es = .value x :: rest := by
  cases es with
  | nil => contradiction
  | cons e es =>
    cases e <;> simp [value,pop,fail] at h
    rw [h.1,h.2]

theorem sequence (a : Read Scalar) (token : Scalar → Event)
    (one : ∀ {x es rest}, a.run es = some (x,rest) → es = token x :: rest)
    {n : Nat} {xs : Point} {es rest : List Event}
    (h : (many n a).run es = some (xs,rest)) : xs.length = n ∧ es = xs.map token ++ rest := by
  induction n generalizing es xs with
  | zero => simp [many] at h; simp [h.1,h.2]
  | succ n ih =>
    have head : many (n+1) a = (do
        let x ← a
        let tail ← many n a
        return x::tail) := by
      simp only [many,List.range_succ_eq_map,List.mapM_cons,List.mapM_map,Function.comp_def]
    rw [head] at h
    obtain ⟨x,mid,step,later⟩ := unbind h
    obtain ⟨ys,last,body,done⟩ := unbind later
    simp at done
    obtain ⟨rfl,rfl⟩ := done
    obtain ⟨len,tail⟩ := ih body
    simp [len,one step,tail]

theorem layers {n : Nat} {rs : List Round} {es rest : List Event}
    (h : (layer n).run es = some (rs,rest)) :
    rs.length = n ∧ es = rs.flatMap WhirTape.encode ++ rest := by
  induction n generalizing es rs with
  | zero => simp [layer] at h; simp [h.1,h.2]
  | succ n ih =>
    have head : layer (n+1) = (do
        let a ← value
        let b ← value
        let x ← sample
        let tail ← layer n
        return ⟨a,b,x⟩::tail) := by
      simp only [layer,List.range_succ_eq_map,List.mapM_cons,List.mapM_map,
        Function.comp_def,bind_assoc,pure_bind]
    rw [head] at h
    obtain ⟨a,_,ha,h⟩ := unbind h
    obtain ⟨b,_,hb,h⟩ := unbind h
    obtain ⟨x,_,hx,h⟩ := unbind h
    obtain ⟨ys,_,body,done⟩ := unbind h
    simp at done
    obtain ⟨rfl,rfl⟩ := done
    obtain ⟨len,tail⟩ := ih body
    simp [len,value_read ha,value_read hb,challenge_read hx,tail,WhirTape.encode]

end Compact.Portable.WhirFlow
