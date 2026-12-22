module
import all TapeBufferReader
public import WhirPush

/-! Assemble the complete fold point and apply the caller-supplied
    basis to its exact rotated slice. The caller must supply agreement of
    the basis body on all typed points of the configured dimension. -/
@[expose] public section
namespace Compact.Portable.WhirGlue
open Aeneas Aeneas.Std Result WP RustPilot alloc.vec ScalarBridge
open FlatProtocol FlatProtocol.Algebra WhirBatch WhirHost WhirArithmetic WhirReads
set_option maxHeartbeats 1200000
noncomputable section

abbrev Basis := Slice E → Result E

def Applies (b : Basis) (mu : Nat) (basis : Weight) : Prop :=
  ∀ p : Slice E, p.val.length = mu →
    b p ⦃ x => scalar x = basis (p.val.map scalar) ⦄

def rotate (xs : VectorE) (n : Nat) : Slice E :=
  Slice.from (xs.val.drop n ++ xs.val.take n) (by
    have cap := xs.property
    rw [List.length_append,List.length_drop,List.length_take]
    omega)

theorem rotation (xs : VectorE) (n : Nat) :
    (rotate xs n).val.map scalar = (point xs).drop n ++ (point xs).take n := by
  simp only [rotate,Slice.from_val,point,List.map_append,List.map_drop,List.map_take]

def initial (b : Basis) (xs : VectorE) (lane : Usize) : Result E :=
  if lane.val ≤ xs.val.length then b (rotate xs lane.val) else fail .panic

def full (s : State) (xs : VectorE) : Result VectorE := WhirFlow.collect (s.folds.val ++ xs.val)

theorem full_ok {n : Nat} {s : State} {p : WhirFlow.Input} {pt : Point}
    {ds : List Pending} (h : Ready p n s pt ds []) (xs : VectorE)
    (length : pt.length + (point xs).length = n) (small : n ≤ 30) :
    ∃ out, full s xs = ok out ∧ point out = pt ++ point xs ∧ ValidPoint n (point out) := by
  have size : (s.folds.val ++ xs.val).length = n := by
    rw [←h.ready.1] at length
    simpa only [point,List.length_map,List.length_append] using length
  obtain ⟨out,run,vals⟩ := WhirFlow.collect_ok _ (size.le.trans (small.trans (by scalar_tac)))
  refine ⟨out,run,?_,?_,?_⟩
  · rw [←h.ready.1,point,vals,List.map_append]
    rfl
  · rw [point,List.length_map,vals,size]
  · intro x hx
    obtain ⟨_,_,rfl⟩ := List.mem_map.mp hx
    exact scalar_lt _

theorem initial_ok {b : Basis} {n : Nat} {basis : Weight} (applies : Applies b n basis)
    (big : 6 ≤ n) (xs : VectorE) (valid : ValidPoint n (point xs)) :
    ∃ y, initial b xs 6#usize = ok y ∧ scalar y = basis ((point xs).drop 6 ++ (point xs).take 6) := by
  have len : xs.val.length = n := by simpa [point] using valid.1
  have fits : (6#usize).val ≤ xs.val.length := by change 6 ≤ _; omega
  have size : (rotate xs 6).val.length = n := by
    rw [rotate,Slice.from_val,List.length_append,List.length_drop,List.length_take,len]
    omega
  obtain ⟨y,run,answer⟩ := TapeBufferReader.found (applies _ size)
  rw [rotation] at answer
  exact ⟨y,by rw [initial,ite_eq_left fits]; exact run,answer⟩

end
end Compact.Portable.WhirGlue
