module
public import WhirFoldLoop
public import WhirFoldOrder

/-! Discharge the remaining single-row premise for the checked
    standalone query batch on every supported signer profile. -/
@[expose] public section
namespace Compact.Portable.WhirFold
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge
open FlatSpec FlatProtocol FlatProtocol.Algebra WhirBatch WhirHost WhirDispatch
set_option maxHeartbeats 1500000

def adapter (S : Type) : RustCheckedRows.checked_rows.Row S where
  folded := RustCheckedFold.checked_fold.folded

theorem row (S : Type) (g : Shape) (range : 18 ≤ g.mu ∧ g.mu ≤ 30)
    (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64) : RowLaw (adapter S) g := by
  intro v mem xs size words p cell
  obtain ⟨i,hv⟩ := List.mem_iff_getElem?.mp mem
  obtain ⟨f,_,_,w,last⟩ := WhirDispatch.profile g i v hv
  have dimensions : (v.folds = 6 ∧ v.final = false ∧ v.words ≤ 64) ∨
      (v.folds = 4 ∧ v.words = 48) := by
    by_cases first : i = 0
    · subst i
      have length := (ReaderLevel.query_bounds _ range).1
      have more : 1 ≠ (queries g.mu).length := by omega
      exact Or.inl ⟨f,by rw [last]; simp [more],by rw [w]; exact width.2⟩
    · exact Or.inr ⟨by simpa [first] using f,by simpa [first] using w⟩
  obtain ⟨length,layout⟩ := ordered v words p cell dimensions
  refine ⟨evaluateFrom xs.val 0 (packed (v.folds == 6) words.val),?_,?_⟩
  · have run := folded (v.folds == 6) words.deref xs.deref (by
      simp only [Vec.deref,Slice.from_val]
      rw [length,←size,point,List.length_map])
    simpa only [WhirPowers.Folded,adapter,Vec.deref,Slice.from_val] using run
  · rw [mle_spec,layout]
    rfl

theorem signers {S Err D : Type} (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (r : Driver S Err E VectorE D Indices Rows) (m : Image S Err VectorE D Indices Rows) :
    Batching (native (adapter S) r) (shapeImage m) (shape k) := by
  obtain ⟨range,width⟩ := ReaderLevel.signer_bounds k lo hi
  exact from_rows (adapter S) r m _ (row S _ range width)

end Compact.Portable.WhirFold
