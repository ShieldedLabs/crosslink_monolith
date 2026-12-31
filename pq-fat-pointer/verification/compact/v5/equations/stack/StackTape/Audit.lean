import Lean
import StackTape.Run

open Lean

-- Inspect all definitions including generated and private helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let modules := [`StackTape.TypesExternal,`StackTape.Types,`StackTape.FunsExternal,`StackTape.Funs,`StackTape.Shape,`StackTape.Message,`StackTape.Selector,`StackTape.Rounds,`StackTape.Lockstep,`StackTape.Agreement,`StackTape.Exit,`StackTape.Run]
  for mod in modules do
    let some idx := env.getModuleIdx? mod | throwError "Missing module {mod}"
    let mut count : Nat := 0
    for info in env.header.moduleData[idx.toNat]!.constants do
      match info with
      | .axiomInfo _ => throwError "Axiom {info.name} in {mod}"
      | .thmInfo _ | .defnInfo _ | .opaqueInfo _ =>
        for a in ← collectAxioms info.name do
          unless allowed.contains a do throwError "Unexpected axiom {a} in {info.name}"
        count := count + 1
      | _ => continue
    if count == 0 then throwError "Empty module {mod}"
    logInfo m!"{mod} checked {count} declarations"

open Compact Compact.Portable



#eval "Physical sumcheck transcript and independent compression prefix"
#print RustStackTape.ops.Transcript.next_scalar
#print RustStackTape.ops.Transcript.sample
#print RustStackTape.read_sumcheck
#print RustStackTape.later
#print RustStackTape.Cut
#print RustStackTape.Same
#print RustStackTape.Coupled
#print RustStackTape.Reference
#print RustStackTape.Answer
#print RustStackTape.Exit
#check RustStackTape.rounds_three
#check RustStackTape.later_segment
#check RustStackTape.split_at
#check RustStackTape.word_value
#check RustStackTape.drawn
#check RustStackTape.read
#check RustStackTape.typed
#check RustStackTape.prepared
#check RustStackTape.selector
#check RustStackTape.rounds
#check RustStackTape.lockstep
#check RustStackTape.blocks
#check RustStackTape.agreement
#check RustStackTape.checked_length
#check RustStackTape.Answer.length
#check RustStackTape.cut_prefix
#check RustStackTape.exit
#check RustStackTape.run
#check RustStackTape.reject_iff
#print axioms RustStackTape.rounds_three
#print axioms RustStackTape.later_segment
#print axioms RustStackTape.split_at
#print axioms RustStackTape.word_value
#print axioms RustStackTape.drawn
#print axioms RustStackTape.read
#print axioms RustStackTape.typed
#print axioms RustStackTape.prepared
#print axioms RustStackTape.selector
#print axioms RustStackTape.rounds
#print axioms RustStackTape.lockstep
#print axioms RustStackTape.blocks
#print axioms RustStackTape.agreement
#print axioms RustStackTape.checked_length
#print axioms RustStackTape.Answer.length
#print axioms RustStackTape.cut_prefix
#print axioms RustStackTape.exit
#print axioms RustStackTape.run
#print axioms RustStackTape.reject_iff
