module
import all TapeBufferReader
public import LinksTape.Fold

/-! The same concrete round vector supplies the reversed query to the
    evaluation callback and the chronological fold of its returned claim.
    A failed callback need not evaluate any later operation. -/
@[expose] public section
namespace RustLinksTape
open Aeneas Aeneas.Std Result WP alloc.vec FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial
open FlatProtocol.Algebra (Round fold)
open RustPackDot (value)
noncomputable section

theorem collected {raw : Bytes} {last : Cursor} {t : ops.Transcript} {tail : List Event}
    (rs : List Round) (n : Usize) (count : n.val = rs.length)
    (pending : Pending raw last t (rs.flatMap WhirTape.encode ++ tail)) :
    ∃ v u p, read_rounds t n = ok (.Ok v,u) ∧ reversed_point v.deref = ok p ∧
      p.val.map value = (rs.map Round.t).reverse ∧ p.val.length = n.val ∧
      Pending raw last u tail ∧
      ∀ s, ∃ out, fold_rounds v.deref s = ok out ∧ value out = fold rs (value s) := by
  obtain ⟨⟨answer,u⟩,run,v,eq,agree,next⟩ :=
    TapeBufferReader.found (read_checked rs n count pending)
  change answer = _ at eq
  rw [eq] at run
  obtain ⟨p,rev,hp⟩ := TapeBufferReader.found (reverse_checked v.deref)
  have rows : v.deref.val.map decoded = rs := by rw [Vec.deref,Slice.from_val,agree]
  rw [rows] at hp
  have size : p.val.length = n.val := by
    simpa only [count,List.length_reverse,List.length_map] using congrArg List.length hp
  refine ⟨v,u,p,run,rev,hp,size,next,?_⟩
  intro s
  obtain ⟨out,step,same⟩ := TapeBufferReader.found (fold_checked v.deref s)
  rw [rows] at same
  exact ⟨out,step,same⟩

end
end RustLinksTape
