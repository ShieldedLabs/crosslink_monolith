module
public import Reduce.Basis
@[expose] public section
namespace RustReduceStack
open Aeneas Aeneas.Std Aeneas.Std.WP Result ScalarBridge FlatProtocol
noncomputable section

theorem target_batch [Callbacks] {α : Type} (c : ops.Circuit α)
    (a target : E) (claims : alloc.vec.Vec Claim) :
    spec (ops.batch_slice
      (reduce_stack.closure.Insts.CoreOpsFunctionFnTupleShared0PairVecEEE c)
      a target claims.deref ()) fun out =>
        scalar out = Algebra.poly (scalar target :: (claimsView claims.val).map Prod.snd) (scalar a) := by
  apply spec_mono (RustBatch.batch_exact
    (reduce_stack.closure.Insts.CoreOpsFunctionFnTupleShared0PairVecEEE c)
    Prod.snd () (fun x => by cases x; rfl) a target claims.deref)
  intro out eq
  have same : claims.deref.val = claims.val := by simp [alloc.vec.Vec.deref]
  rw [same] at eq
  simpa [claimsView, alloc.vec.Vec.deref, Slice.from_val, List.map_map, Function.comp_def] using eq

theorem as_ring (p s r : Algebra.Point) (a : Scalar) (claims : List Claim) :
    Algebra.ring p s r a (claimsView claims) =
      (Algebra.poly (singleTarget s r :: (claimsView claims).map Prod.snd) a,
        fun q => Algebra.poly (singleBasis p r q ::
          claims.map fun x => Algebra.eq (pointView x.1) q) a) := by
  unfold Algebra.ring singleTarget singleBasis ringCoefficients RustRing.weights RustRing.image
  simp only [List.map_map, claimsView, Function.comp_def]

theorem combine [Callbacks] {α : Type} (c : ops.Circuit α)
    (p : alloc.vec.Vec E) (s challenges : Slice E) (a : E) (claims : alloc.vec.Vec Claim)
    (mu : Nat) (size : challenges.val.length = 16) (opened : p.val.length = mu)
    (shapes : ∀ x ∈ claims.val, x.1.val.length = mu) :
    spec (do
      let host ← RustRing.ring_switch_with p s challenges
      let y ← ops.batch_slice
        (reduce_stack.closure.Insts.CoreOpsFunctionFnTupleShared0PairVecEEE c)
        a host.1 claims.deref ()
      ok (y, ({a, weight := host.2, claims} : Basis))) fun (target, basis) =>
      let expected := Algebra.ring (pointView p) (s.val.map scalar) (challenges.val.map scalar)
        (scalar a) (claimsView claims.val)
      scalar target = expected.1 ∧
      ∀ q : Slice E, q.val.length = mu →
        spec (basis_at basis q) fun out => scalar out = expected.2 (q.val.map scalar) := by
  apply spec_bind (ring_open p s challenges size)
  rintro ⟨ringTarget,w⟩ ⟨target,base⟩
  apply spec_bind (target_batch c a ringTarget claims)
  intro y hy
  rw [spec_ok, as_ring]
  refine ⟨by simpa [target] using hy, ?_⟩
  intro q hq
  exact at_exact ⟨a,w,claims⟩ q (fun x hx => (shapes x hx).trans hq.symm) _
    (base q (hq.trans opened.symm))

end
end RustReduceStack
