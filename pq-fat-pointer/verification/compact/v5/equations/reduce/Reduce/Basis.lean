module
public import Reduce.Funs
public import Batch.Members
@[expose] public section
namespace RustReduceStack
open Aeneas Aeneas.Std Aeneas.Std.WP Result ScalarBridge FlatProtocol
noncomputable section

def pointView (p : alloc.vec.Vec E) := p.val.map scalar
abbrev Claim := alloc.vec.Vec E × E

def claimsView (xs : List Claim) : List (Algebra.Point × Scalar) :=
  xs.map (fun x => (pointView x.1,scalar x.2))

def ringCoefficients (r : Algebra.Point) := RustRing.weights (r.take 8) (r.drop 8) 0

def singleTarget (s r : Algebra.Point) :=
  Algebra.poly (s.map (RustRing.image (ringCoefficients r))) 2

def singleBasis (p r : Algebra.Point) (q : Algebra.Point) :=
  Algebra.sum ((ringCoefficients r).zipIdx.map fun (c,i) =>
    Algebra.mul c (Algebra.eq (p.map fun v => Algebra.frob v i) q))

theorem split_exact (s : Slice E) (n : Usize) (h : n.val ≤ s.val.length) :
    spec (core.slice.Slice.split_at s n) fun (left, right) =>
      left.val = s.val.take n.val ∧ right.val = s.val.drop n.val := by
  unfold core.slice.Slice.split_at
  simp [h, spec_ok, Slice.from_val]

theorem ring_open (p : alloc.vec.Vec E) (s words : Slice E) (size : words.val.length = 16) :
    spec (RustRing.ring_switch_with p s words) fun (t,w) =>
      scalar t = singleTarget (s.val.map scalar) (words.val.map scalar) ∧
      ∀ q : Slice E, q.val.length = p.val.length →
        spec (ops.RingWeight.at w q) fun out =>
          scalar out = singleBasis (pointView p) (words.val.map scalar) (q.val.map scalar) := by
  unfold RustRing.ring_switch_with RustRing.RING_MAP_WIDTH
  apply spec_bind (split_exact words 8#usize (by simp [size]))
  rintro ⟨f,g⟩ ⟨lf,lg⟩
  change f.val = words.val.take 8 at lf
  change g.val = words.val.drop 8 at lg
  have f8 : f.val.length = 8 := by simp [lf, size]
  have g8 : g.val.length = 8 := by simp [lg, size]
  apply spec_bind (RustRing.coefficients_correct f g (by rw [f8,g8]; scalar_tac))
  intro coeff data
  apply spec_bind (RustRing.target_correct s f g f8 g8)
  intro out target
  rw [spec_ok]
  constructor
  · simpa [singleTarget, ringCoefficients, lf, lg] using target
  · intro q qlen
    unfold ops.RingWeight.at RustRing.ring_switch_with.closure.Insts.CoreOpsFunctionFnTupleShared0SliceEE.call
    apply spec_mono (RustRing.basis_correct p.deref q coeff.deref (by
      simpa [alloc.vec.Vec.deref] using qlen.symm))
    intro evaluated law
    simpa [singleBasis, pointView, ringCoefficients, alloc.vec.Vec.deref, data, lf, lg] using law

theorem at_exact [Callbacks] (basis : Basis) (q : Slice E)
    (dimensions : ∀ x ∈ basis.claims.val, x.1.val.length = q.val.length)
    (ringValue : Scalar)
    (ring : spec (ops.RingWeight.at basis.weight q) fun v => scalar v = ringValue) :
    spec (basis_at basis q) fun out =>
      scalar out = Algebra.poly (ringValue :: (basis.claims.val.map fun x =>
        Algebra.eq (pointView x.1) (q.val.map scalar))) (scalar basis.a) := by
  classical
  unfold basis_at Basis.at
  apply spec_bind ring
  intro ringWord hr
  let xs := basis.claims.deref
  have memory : xs.val = basis.claims.val := by simp [xs, alloc.vec.Vec.deref]
  let callback := Basis.at.closure.Insts.CoreOpsFunctionFnTupleShared1PairVecEEE
  have each (x : Claim) (hx : x ∈ xs.val) :
      spec (callback.call q x) (fun w => scalar w = Algebra.eq (pointView x.1) (q.val.map scalar)) := by
    change spec (RustBatch.claim_eq x.1.deref q) _
    simpa [pointView, alloc.vec.Vec.deref] using RustBatch.claim_eq_exact x.1.deref q
      (by simpa [alloc.vec.Vec.deref] using dimensions x (memory ▸ hx))
  let decoded (x : Claim) : E := if h : x ∈ xs.val then
    Classical.choose (RustYmm.of_spec (each x h)) else zero
  have ex (x : Claim) (hx : x ∈ xs.val) :
      callback.call q x = ok (decoded x) ∧
      scalar (decoded x) = Algebra.eq (pointView x.1) (q.val.map scalar) := by
    simpa [decoded,hx] using Classical.choose_spec (RustYmm.of_spec (each x hx))
  apply spec_mono (RustBatch.batch_members callback decoded q basis.a ringWord xs
    (fun x hx => (ex x hx).1))
  intro out h
  rw [h,hr,memory]
  congr 2
  apply List.map_congr_left
  intro x hx
  exact (ex x (memory.symm ▸ hx)).2

end
end RustReduceStack
