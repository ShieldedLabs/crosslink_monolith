module
import all Init.Control.State
import all Init.Control.Option
public import ReduceWidth

/-! Connect the physical ring tail to the exact exit obligation. The
    compression, packing and link stages have separate correctness proofs.
    Their successful semantic results determine all point widths here.
    A rejected semantic body instead discharges the ordinary error branch. -/
@[expose] public section
namespace Compact.Portable.NativeExit.Layout
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol
open RustReduceStack NativeInitial ScalarBridge alloc.vec
open FlatProtocol.Algebra (Point Weight)
set_option maxHeartbeats 1900000
set_option maxRecDepth 2800

theorem draw17 {c last : Cursor} (read : (draw 17).run c = some ((),last)) :
    ∃ xs : Point, xs.length = 17 ∧ WhirTape.Delta c last (xs.map Event.challenge) := by
  rw [TapeOod.draw_run] at read
  obtain ⟨_,rfl⟩ := Prod.mk.inj (Option.some.inj read)
  exact WhirTape.draws 17 c

theorem split17 {xs : Point} (n : xs.length = 17) :
    ∃ random : Point, ∃ alpha : Scalar, random.length = 16 ∧
      xs.map Event.challenge = random.map Event.challenge ++ [.challenge alpha] := by
  have one : (xs.drop 16).length = 1 := by simp [n]
  obtain ⟨a,h⟩ := List.length_eq_one_iff.mp one
  exact ⟨xs.take 16,a,by simp [n],by
    have eq := List.take_append_drop 16 xs
    rw [h] at eq
    exact (congrArg (List.map Event.challenge) eq.symm).trans (by simp)⟩

def tailRead (p s : Vec E) (claims : Vec Claim) (z : Vec E) (x : E) :
    Algebra.Read (Scalar × Weight) := do
  let random ← Algebra.many 16 Algebra.sample
  let alpha ← Algebra.sample
  return outcome p s claims z x random alpha

theorem tail_exact (p s : Vec E) (claims : Vec Claim) (z : Vec E) (x : E)
    {random : Point} {alpha : Scalar} (n : random.length = 16) (es : List Event) :
    (tailRead p s claims z x).run ((random.map Event.challenge ++ [.challenge alpha]) ++ es) =
      some (outcome p s claims z x random alpha,es) := by
  have many := draw_events random (.challenge alpha :: es)
  rw [n] at many
  have last : Algebra.sample.run (.challenge alpha :: es) = some (alpha,es) := rfl
  simp only [tailRead,List.append_assoc,List.cons_append,List.nil_append,
    StateT.run_bind,many,Option.bind_eq_bind,Option.bind,last]
  rfl

variable {i : Input} {ctx : RustInstance.Instance} {root : Bytes}
    {earlier es rest : List Event} {b last : Cursor} {digest : Root}
    {z : Vec ReaderNonce.E} {x : ReaderNonce.E}

def body (ctx : RustInstance.Instance) (i : Input) (z : Vec ReaderNonce.E) (x : ReaderNonce.E) :=
  remaining (PathLink.tables (PathVector.view ctx.paths)) (shape i.s.signers.card)
    i.s i.r (bytes i.hints) (WhirBatch.point (WhirFlow.vector z))
    (scalar (WhirFlow.element x))

theorem transfer (formed : NativeInstance.Matches ctx i)
    (seen : Observed i.s.signers.card (rootBytes ctx.seed) (bytes i.tail) root earlier
      digest z x b last rest) (events : List Event) :
    (NativeReduce.beforeWhir i).run (earlier ++ events) =
      (body ctx i z x).run (rest ++ events) := by
  rw [← NativeReduce.from_instance i ctx formed,seen.reduce]
  rfl

theorem reject (formed : NativeInstance.Matches ctx i)
    (seen : Observed i.s.signers.card (rootBytes ctx.seed) (bytes i.tail) root earlier
      digest z x b last rest)
    (failure : (body ctx i z x).run (rest ++ es) = none) (error : RustExit.Error) :
    NativeExit.Reduction i ctx root earlier es (.Err error) :=
  (transfer formed seen es).trans failure

theorem accept {p s : Vec E} {claims : Vec Claim} {t : rc} {random : Point} {alpha : Scalar}
    (formed : NativeInstance.Matches ctx i)
    (seen : Observed i.s.signers.card (rootBytes ctx.seed) (bytes i.tail) root earlier
      digest z x b last rest)
    (g : ops.StackShape) (hm : g.mu.val = (shape i.s.signers.card).mu)
    (hw : g.n_lanes.val = (shape i.s.signers.card).lanes)
    (stages : (body ctx i z x).run (rest ++ es) =
      (tailRead p s claims (WhirFlow.vector z) (WhirFlow.element x)).run
        ((random.map Event.challenge ++ [.challenge alpha]) ++ es))
    (length : random.length = 16)
    (pending : Pending (bytes i.tail) last t [])
    {target : E} {f : NativeExit.Basis}
    (targetEq : scalar target =
      (outcome p s claims (WhirFlow.vector z) (WhirFlow.element x) random alpha).1)
    (applies : NativeExit.Applies f (shape i.s.signers.card).mu
      (outcome p s claims (WhirFlow.vector z) (WhirFlow.element x) random alpha).2) :
    NativeExit.Reduction i ctx root earlier es
      (.Ok ⟨t,⟨g.mu,g.n_lanes⟩,digest,target,f⟩) := by
  refine ⟨_,?_,seen.finish pending _ target f _ hm hw applies⟩
  rw [transfer formed seen,stages,tail_exact _ _ _ _ _ length]
  exact congrArg (fun a => some ((a,_),es)) targetEq.symm

/-- Once the three semantic stage results match the retained native
    outputs, no further capacity, query length, target, or basis hypothesis
    is needed for the generated tail. The WHIR events remain untouched. -/
theorem finish [Callbacks] {α : Type} (c : ops.Circuit α) (g : ops.StackShape)
    (formed : NativeInstance.Matches ctx i)
    (seen : Observed i.s.signers.card (rootBytes ctx.seed) (bytes i.tail) root earlier
      digest z x b last rest)
    (hm : g.mu.val = (shape i.s.signers.card).mu)
    (hw : g.n_lanes.val = (shape i.s.signers.card).lanes)
    {q slices xs : Point} {es₁ es₂ : List Event} {p s : Vec E} {claims : Vec Claim} {t : rc}
    (compressed : (Algebra.compression (PathLink.tables (PathVector.view ctx.paths))
      (shape i.s.signers.card) (561 * i.s.signers.card)).run (rest ++ es) =
      some ((q,slices),es₁))
    (packed : (Algebra.pack (shape i.s.signers.card) q slices).run es₁ =
      some ((pointView p,pointView s),es₂))
    (linked : (Algebra.link (PathLink.tables (PathVector.view ctx.paths))
      (shape i.s.signers.card) i.s i.r (bytes i.hints)).run es₂ =
        some (claimsView claims.val,xs.map Event.challenge ++ es))
    (count : xs.length = 17)
    (pending : Pending (bytes i.tail) last t (xs.map Event.challenge)) :
    ∃ all first weight u a v target,
      claims.push (WhirFlow.vector z,WhirFlow.element x) = ok all ∧
      ops.verifier.ring_switch p s.deref t = ok ((first,weight),u) ∧
      ops.Transcript.sample u = ok (a,v) ∧
      ops.batch_slice
        (reduce_stack.closure.Insts.CoreOpsFunctionFnTupleShared0PairVecEEE c)
        a first all.deref () = ok target ∧
      NativeExit.Reduction i ctx root earlier es
        (.Ok ⟨v,⟨g.mu,g.n_lanes⟩,digest,target,basis_at ⟨a,weight,all⟩⟩) := by
  have h := bounds (supported i)
  have width : p.val.length = (shape i.s.signers.card).mu := by
    simpa only [pointView,List.length_map] using
      (pack_length h (compression_length compressed).1 packed).1
  have size : (WhirFlow.vector z).val.length = (shape i.s.signers.card).mu := by
    simpa [WhirFlow.vector] using seen.length
  obtain ⟨random,alpha,length,order⟩ := split17 count
  rw [order] at pending
  obtain ⟨all,first,weight,u,a,v,target,push,ring,sample,batch,_,_,targetEq,applies,done⟩ :=
    tail_calls c p s claims t (WhirFlow.vector z) (WhirFlow.element x) h width size
      (link_dimensions h linked) length pending
  refine ⟨all,first,weight,u,a,v,target,push,ring,sample,batch,
    accept formed seen g hm hw ?_ length done targetEq applies⟩
  simp only [body,remaining,StateT.run_bind,compressed,packed,linked,order,Option.bind_eq_bind,Option.bind]
  rfl

end Compact.Portable.NativeExit.Layout
