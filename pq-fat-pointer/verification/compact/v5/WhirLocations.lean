module
public import WhirIndex
public import RustCheckedReads.Funs

/-! Low-first groups in the actual second-pass WHIR sampler. Its u128
    window is definitionally the same as the first-pass window. -/
@[expose] public section
namespace Compact.Portable.WhirLocations
open Aeneas Aeneas.Std Result WP RustCheckedReads checked_reads
open PositionLoop (Buffer indices)
set_option maxHeartbeats 1300000
set_option maxRecDepth 2200

theorem window_same : checked_reads.window = RustGeometry.window := rfl

theorem exact (x : ReaderNonce.E) (d j : Usize)
    (pos : 0 < d.val) (width : d.val ≤ 64) (full : j.val < 192/d.val) :
    position (field.nativeWord x) d j ⦃ q =>
      q.val = PositionBits.field (ReaderNonce.scalar x) d.val j.val ⦄ := by
  have endAt := PositionBits.fits pos full
  rw [position,window_same,PositionBits.field]
  apply spec_bind (Usize.mul_spec (x := j) (y := d) (by scalar_tac))
  intro offset hoff
  obtain ⟨a,b,c⟩ := x
  change offset.val = j.val*d.val at hoff
  rw [← hoff]
  have ha : a.val < 2^64 := a.hBounds
  have hb : b.val < 2^64 := b.hBounds
  split
  · have start : offset.val < 64 := by scalar_tac
    exact spec_mono (ReaderPositions.window a b offset d start width)
      (fun _ h => h.trans (PositionBits.first _ _ c.val _ _ ha hb width start))
  have later : 64 ≤ offset.val := by scalar_tac
  split
  · have mid : offset.val < 128 := by scalar_tac
    step as ⟨s,hs⟩
    apply spec_mono (ReaderPositions.window b c s d (by omega) width)
    intro q hq
    rw [hq,hs,PositionBits.second a.val _ _ _ _ ha later]
    rfl
  have last : 128 ≤ offset.val := by scalar_tac
  step as ⟨s,hs⟩
  apply spec_mono (ReaderPositions.window c 0#u64 s d (by omega) width)
  intro q hq
  rw [hq,hs]
  change ((c.val + 2^64*0) >>> (offset.val-128) % 2^d.val) = _
  rw [Nat.mul_zero,Nat.add_zero,PositionBits.third a.val b.val _ _ _ ha hb last]
  rfl

theorem append (x : ReaderNonce.E) (out : Buffer) (d m j : Usize)
    (pos : 0 < d.val) (width : d.val ≤ 64) (take : m.val ≤ 192/d.val)
    (le : j.val ≤ m.val) (room : out.val.length + (m.val-j.val) ≤ Usize.max) :
    queries_loop0_loop0 d out (field.nativeWord x) m j ⦃ v =>
      indices v = indices out ++ (List.range' j.val (m.val-j.val)).map
        (PositionBits.field (ReaderNonce.scalar x) d.val) ⦄ := by
  rw [queries_loop0_loop0]
  split
  · have more : j.val < m.val := by scalar_tac
    apply spec_bind (WhirLocations.exact x d j pos width (Nat.lt_of_lt_of_le more take))
    intro q h
    apply spec_bind (alloc.vec.Vec.push_spec out q (by omega))
    intro v hv
    apply spec_bind (Usize.add_spec (x := j) (y := 1#usize) (by scalar_tac))
    intro k hk
    change k.val = j.val + 1 at hk
    have next : v.val.length = out.val.length + 1 := by simp [hv]
    apply spec_mono (append x v d m k pos width take (by omega) (by omega))
    intro p hp
    rw [hp,show m.val-j.val = (m.val-k.val)+1 by omega,List.range'_succ]
    simp only [indices,hv,List.map_append,List.map_nil,h,List.map_cons,hk,
      List.append_assoc,List.cons_append,List.nil_append]
  · have eq : m.val = j.val := by scalar_tac
    simp [eq]
termination_by m.val - j.val
decreasing_by omega

end Compact.Portable.WhirLocations
