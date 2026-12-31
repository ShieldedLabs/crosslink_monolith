module
public import Ring.Correspondence
@[expose] public section
namespace RustRing
open Aeneas Aeneas.Std Aeneas.Std.WP Result ScalarBridge FlatProtocol
noncomputable section

private theorem split_exact (s : Slice E) (n : Usize) (h : n.val ≤ s.val.length) :
    spec (core.slice.Slice.split_at s n) fun (left, right) =>
      left.val = s.val.take n.val ∧ right.val = s.val.drop n.val := by
  unfold core.slice.Slice.split_at
  simp [h, spec_ok, Slice.from_val]

theorem switch (point : alloc.vec.Vec E) (s r q : Slice E)
    (challenges : r.val.length = 16) (dimensions : point.val.length = q.val.length) :
    spec (ring_query point s r q) fun (target, basis) =>
      let challenges := r.val.map scalar
      let cs := weights (challenges.take 8) (challenges.drop 8) 0
      scalar target = Algebra.poly ((s.val.map scalar).map (image cs)) 2 ∧
        scalar basis = Algebra.sum (cs.zipIdx.map fun (c,i) =>
          Algebra.mul c (Algebra.eq ((point.val.map scalar).map
            (fun v => Algebra.frob v i)) (q.val.map scalar))) := by
  unfold ring_query ring_switch_with RING_MAP_WIDTH
  simp only [Aeneas.Std.bind_assoc]
  apply spec_bind (split_exact r 8#usize (by simp [challenges]))
  rintro ⟨f,g⟩ ⟨lf,lg⟩
  simp [Aeneas.Std.bind_assoc, bind_ok]
  change f.val = r.val.take 8 at lf
  change g.val = r.val.drop 8 at lg
  have fits_f : f.val.length = 8 := by simp [lf, challenges]
  have fits_g : g.val.length = 8 := by simp [lg, challenges]
  apply spec_bind (coefficients_correct f g (by rw [fits_f, fits_g]; scalar_tac))
  intro coefficients hs
  apply spec_bind (target_correct s f g fits_f fits_g)
  intro t ht
  simp only [
    ring_switch_with.closure.Insts.CoreOpsFunctionFnTupleShared0SliceEE.call]
  apply spec_bind (basis_correct point.deref q coefficients.deref (by
    simpa only [alloc.vec.Vec.deref, Slice.from_val] using dimensions))
  intro b hb
  simp only [spec_ok, alloc.vec.Vec.deref, Slice.from_val] at hb ⊢
  refine ⟨?_, ?_⟩
  · simpa [lf, lg] using ht
  · simpa [hs, lf, lg] using hb

end
end RustRing
