module
public import NamedWorkerName
public import NamedWorkerRel

@[expose] public section
namespace RustSignature
open FlatSpec FlatProtocol FlatProtocol.Algebra
open Aeneas Aeneas.Std RustEval RustEval.Lookup Compact.Portable PlanCost RustCall
open PlanFrame
set_option maxHeartbeats 1000000

def reference (id : Bytes) (p : RustPaths.Path) (finalizer : Std.Array U64 4#usize) : Plan :=
  let (pk,hints) := WordDigits.recovered p
  let prior := ((Algebra.signature id pk hints).run {}).2
  ⟨prior.count, prior.rules.filter nonFirst ++
    firstNamed id (nameBytes (PathWords.limbs finalizer))⟩

/-- From an empty assignment tape the extracted worker produces the
    release's row-zero substitution and all legacy assignments thereafter. -/
theorem reference_schedule (b : State) (p : RustPaths.Path) (finalizer : Std.Array U64 4#usize)
    (id : Bytes) (key : b.key = NativePlan.keyOf id) (start : b.next = 0#usize)
    {r e : RustEval.Row → ScalarBridge.E} (record : Recorded r e [] b.sink) :
    ∃ out : State, ∃ commands : List Command,
      namedRoot eval b (namedProject p (some finalizer)) = .ok out ∧
      out.next.val = 561 ∧ out.key = NativePlan.keyOf (WordDigits.recovered p).1 ∧
      run b.sink commands = .ok out.sink ∧
      Recorded r e (commands.foldl emit []) out.sink ∧
      planned out.next (commands.foldl emit []) = reference id p finalizer := by
  obtain ⟨out,cmd,ok,c,target,rounds,recorded,plan⟩ :=
    named_schedule b p finalizer id key start record
  rw [start] at plan
  have empty : planned 0#usize [] = ({} : Plan) := rfl
  rw [empty] at plan
  refine ⟨out,cmd,ok,c,target,rounds,recorded,?_⟩
  have same := congrArg Prod.snd plan
  change ((specNamed id (WordDigits.recovered p).1 (WordDigits.recovered p).2
    (nameBytes (PathWords.limbs finalizer)) 4).run {}).2 = planned out.next (cmd.foldl emit []) at same
  unfold reference
  dsimp only
  rw [← same,replace_named]

end RustSignature
