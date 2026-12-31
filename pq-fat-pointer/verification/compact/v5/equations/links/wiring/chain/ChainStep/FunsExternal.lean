module
public import ChainStep.Types
@[expose] public section
open Aeneas Aeneas.Std Result
-- The emitted Clone dictionary is unused by both loops.
def core.option.Option.Insts.CoreCloneClone.clone
    {T : Type _} (ops : core.clone.Clone T) : Option T → Result (Option T)
  | none => ok none
  | some x => do
    let y ← ops.clone x
    ok (some y)
