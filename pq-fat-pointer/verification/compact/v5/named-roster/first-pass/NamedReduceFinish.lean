module
import all Legacy.TapeBufferReader
public import NamedReducePack

@[expose] public section
namespace NamedRoster.Reduction
open Aeneas Aeneas.Std Result WP FlatSpec HistoricalProtocol ScalarBridge
open HistoricalCompact.Portable HistoricalCompact.Portable.NativeInitial
open HistoricalCompact.Portable.NativeExit.Layout RustReduceStack
noncomputable section
set_option maxHeartbeats 2600000
set_option maxRecDepth 3200

variable {ctx : RustInstance.Instance} {raw seed root : Bytes} {earlier es : List Event}
local notation "sizeOf" => ctx.paths.val.length
local notation "geometryOf" => shape ctx.paths.val.length

theorem finish [Callbacks] {α : Type} (circuitModel : ops.Circuit α) (g : ops.StackShape)
    (c : Case ctx raw seed root earlier)
    (hm : g.mu.val = (geometryOf).mu) (hw : g.n_lanes.val = (geometryOf).lanes)
    {q slices xs : Algebra.Point} {es₁ es₂ : List Event}
    {p s : alloc.vec.Vec E} {claims : alloc.vec.Vec Claim} {t : rc}
    (compressed : (Algebra.compression Algebra.tables geometryOf (561 * sizeOf)).run
      (c.rest ++ es) = some ((q,slices),es₁))
    (packed : (Algebra.pack geometryOf q slices).run es₁ =
      some ((pointView p,pointView s),es₂))
    (linked : (Prefix.links geometryOf c.plans).run es₂ =
      some (claimsView claims.val,xs.map Event.challenge ++ es))
    (dims : (claimsView claims.val).length = (geometryOf).groups ∧
      ∀ x ∈ claimsView claims.val, x.1.length = (geometryOf).mu)
    (count : xs.length = 17)
    (pending : Pending raw c.last t (xs.map Event.challenge)) :
    ∃ all first weight u a v target,
      claims.push (WhirFlow.vector c.z,WhirFlow.element c.x) = ok all ∧
      ops.verifier.ring_switch p s.deref t = ok ((first,weight),u) ∧
      ops.Transcript.sample u = ok (a,v) ∧
      ops.batch_slice
        (reduce_stack.closure.Insts.CoreOpsFunctionFnTupleShared0PairVecEEE circuitModel)
        a first all.deref () = ok target ∧
      output c es (toExit (.Ok ⟨v,g,c.digest,target,⟨a,weight,all⟩⟩)) := by
  have h := bounds c.supported
  have width : p.val.length = (geometryOf).mu := by
    simpa only [pointView,List.length_map] using
      (pack_length h (compression_length compressed).1 packed).1
  have size : (WhirFlow.vector c.z).val.length = (geometryOf).mu := by
    simpa [WhirFlow.vector] using c.seen.length
  obtain ⟨random,alpha,length,order⟩ := split17 count
  rw [order] at pending
  obtain ⟨all,first,weight,u,a,v,target,push,ring,sample,batch,_,_,targetEq,applies,done⟩ :=
    tail_calls circuitModel p s claims t (WhirFlow.vector c.z) (WhirFlow.element c.x) h width size
      dims length pending
  refine ⟨all,first,weight,u,a,v,target,push,ring,sample,batch,_,?_,
    c.seen.finish done _ target _ _ hm hw applies⟩
  rw [transfer c]
  have stage : (remaining c).run (c.rest ++ es) =
      (tailRead p s claims (WhirFlow.vector c.z) (WhirFlow.element c.x)).run
        ((random.map Event.challenge ++ [.challenge alpha]) ++ es) := by
    simp only [remaining,body,StateT.run_bind,compressed,packed,linked,order,
      Option.bind_eq_bind,Option.bind]
    rfl
  rw [stage,tail_exact _ _ _ _ _ length]
  exact congrArg (fun a => some ((a,_),es)) targetEq.symm

end
end NamedRoster.Reduction
