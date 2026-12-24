module
public import NamedReduceContext
public import NamedReduceLayout
public import NamedLinksEntry
public import Legacy.Reduce.Agreement

@[expose] public section
namespace NamedRoster.Reduction
open Aeneas Aeneas.Std Result WP FlatSpec HistoricalProtocol ScalarBridge
open HistoricalCompact.Portable HistoricalCompact.Portable.NativeInitial
open HistoricalCompact.Portable.NativeExit.Layout RustReduceStack
noncomputable section
set_option maxHeartbeats 2300000
set_option maxRecDepth 3000

def links (m : RustEval.Window.Machine) (ctx : RustInstance.Instance) (t : rc) :=
  mapResult id (NamedRustLinks.run m ctx t)

def circuit (m : RustEval.Window.Machine) : ops.Circuit RustInstance.Instance :=
  ⟨shapeOf,getters.log,getters.active,getters.block_log,getters.groups,getters.high_log,links m⟩

def toExit : Reply → core.result.Result (RustExit.Opening RustExit.typed.Basis) RustExit.Error
  | .Err _ => .Err ()
  | .Ok o => .Ok ⟨o.transcript,⟨o.shape.mu,o.shape.n_lanes⟩,o.root,o.target,basis_at o.basis⟩

def restore (x : RustExit.Instance) : RustInstance.Instance :=
  ⟨x.key,x.paths,x.seed⟩

def native (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine) :
    RustExit.Reduce := fun ctx raw iv seed => do
  let o ← @reduce_stack (callbacks cpu) _ (circuit m) (restore ctx) raw iv seed
  ok (toExit o)

def body (n : Nat) (plans : List Algebra.Plan) (z : Algebra.Point) (x : Scalar) :
    Algebra.Read (Scalar × Algebra.Weight) := do
  let (q,raw) ← Algebra.compression Algebra.tables (shape n) (561*n)
  let (p,slices) ← Algebra.pack (shape n) q raw
  let claims ← Prefix.links (shape n) plans
  let random ← Algebra.many 16 Algebra.sample
  let alpha ← Algebra.sample
  return Algebra.ring p slices random alpha (claims ++ [(z,x)])

structure Case (ctx : RustInstance.Instance) (raw seed root : Bytes) (earlier : List Event) where
  rows : Bytes
  statement : Bytes
  hints : Bytes
  plans : List Algebra.Plan
  formed : Instance.Matches ctx statement rows hints
  ordered : (Solver.input ctx).paths.mapM
    (Prefix.fromPath (Prefix.packWords (Solver.input ctx).key)) = some plans
  supported : 1 ≤ ctx.paths.val.length ∧ ctx.paths.val.length ≤ 1024
  digest : Root
  z : alloc.vec.Vec ReaderNonce.E
  x : ReaderNonce.E
  b : Cursor
  last : Cursor
  rest : List Event
  seen : Observed ctx.paths.val.length seed raw root earlier digest z x b last rest

variable {ctx : RustInstance.Instance} {raw seed root : Bytes} {earlier es : List Event}

def output (_c : Case ctx raw seed root earlier) (es : List Event)
    (out : core.result.Result (RustExit.Opening RustExit.typed.Basis) RustExit.Error) : Prop :=
  match out with
  | .Err _ => Prefix.reference (Solver.input ctx) (earlier ++ es) = none
  | .Ok o => ∃ basis,
    Prefix.reference (Solver.input ctx) (earlier ++ es) = some ((scalar o.target,basis),es) ∧
    NativeExit.Opening ctx.paths.val.length seed raw root earlier (ReleaseSuffix.oldOpening o) basis

def remaining (c : Case ctx raw seed root earlier) :=
  body ctx.paths.val.length c.plans (WhirBatch.point (WhirFlow.vector c.z))
    (scalar (WhirFlow.element c.x))

theorem path_count (ctx : RustInstance.Instance) :
    (Solver.input ctx).paths.length = ctx.paths.val.length := by
  simp [Solver.input,Compact.Portable.PathVector.view]

theorem transfer (c : Case ctx raw seed root earlier) (es : List Event) :
    Prefix.reference (Solver.input ctx) (earlier ++ es) =
      (remaining c).run (c.rest ++ es) := by
  have read := c.seen.pull es (body ctx.paths.val.length c.plans)
  rw [remaining,← read]
  unfold Prefix.reference Prefix.reduction body
  rw [path_count]
  congr 1
  have lifted : (liftM (some c.plans) : Algebra.Read (List Algebra.Plan)) = pure c.plans := rfl
  simp only [c.ordered,lifted,pure_bind]

theorem reject (c : Case ctx raw seed root earlier)
    (failure : (remaining c).run (c.rest ++ es) = none) :
    output c es (.Err ()) :=
  (transfer c es).trans failure

end
end NamedRoster.Reduction
