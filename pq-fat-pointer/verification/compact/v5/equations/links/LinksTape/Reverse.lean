module
import all TapeBufferReader
public import LinksTape.Read
/-! Only the evaluation point is reversed. Preserve repeated challenges
    and the exact same row vector for the chronological fold. -/
@[expose] public section
namespace RustLinksTape
open Aeneas Aeneas.Std Result WP alloc.vec FlatProtocol
open Compact.Portable
open FlatProtocol.Algebra (Round)
open RustPackDot (value)
noncomputable section
set_option maxHeartbeats 1450000

def challenge (r : LinkRound) := r.2.2

theorem reverse_more (v : Slice LinkRound) (n : Nat) (left : Usize) (p : Vec ops.F192)
    (count : left.val = n) (fits : n ≤ v.val.length) (room : p.val.length + n ≤ Usize.max) :
    reversed_point_loop v p left ⦃ out =>
      out.val = p.val ++ ((v.val.take n).map challenge).reverse ⦄ := by
  induction n generalizing left p with
  | zero =>
    have zero : left = 0#usize := UScalar.eq_of_val_eq count
    subst left
    rw [reversed_point_loop.eq_def]
    simp [spec_ok]
  | succ n ih =>
    have nz : left ≠ 0#usize := by scalar_tac
    have go : (left != 0#usize) = true := by simp [nz]
    obtain ⟨prev,sub,hp,_⟩ := TapeBufferReader.found
      (Usize.sub_spec (x := left) (y := 1#usize) (by change 1 ≤ left.val; omega))
    change prev.val = left.val - 1 at hp
    have k : prev.val = n := by omega
    have index : n < v.val.length := by omega
    obtain ⟨row,read,hrow⟩ := TapeBufferReader.found
      (Slice.index_usize_spec v prev (by change prev.val < v.val.length; omega))
    have selected : row = v.val[n] := by rw [hrow]; simp only [k]
    obtain ⟨next,push,hnext⟩ := TapeBufferReader.found
      (Vec.push_spec p row.2.2 (by omega))
    have cap : next.val.length + n ≤ Usize.max := by
      rw [hnext,List.length_append,List.length_singleton]
      omega
    rw [reversed_point_loop.eq_def,ite_eq_left go,sub,bind_ok,read,bind_ok]
    obtain ⟨a,c,z⟩ := row
    change p.push z = ok next at push
    change WP.spec (do let next ← p.push z; reversed_point_loop v next prev) _
    rw [push,bind_ok]
    apply spec_mono (ih prev next k (by omega) cap)
    intro out eq
    rw [eq,hnext,List.take_succ_eq_append_getElem index,← selected,List.map_append,
      List.map_singleton,List.reverse_append,List.reverse_singleton,List.append_assoc]
    rfl

theorem reverse_raw (v : Slice LinkRound) :
    reversed_point v ⦃ p => p.val = (v.val.map challenge).reverse ⦄ := by
  apply spec_mono (reverse_more v v.val.length v.len (Vec.with_capacity ops.F192 v.len)
    (by rw [Slice.len_val]) le_rfl
    (by simpa only [Vec.with_capacity,Vec.new,Vec.from_val,List.length_nil,Nat.zero_add] using v.property))
  intro out h
  simpa only [Vec.with_capacity,Vec.new,Vec.from_val,List.nil_append,List.take_length] using h

theorem reverse_checked (v : Slice LinkRound) :
    reversed_point v ⦃ p => p.val.map value = ((v.val.map decoded).map Round.t).reverse ⦄ := by
  apply spec_mono (reverse_raw v)
  intro p h
  rw [h,List.map_reverse,List.map_map,List.map_map]
  rfl
end
end RustLinksTape
