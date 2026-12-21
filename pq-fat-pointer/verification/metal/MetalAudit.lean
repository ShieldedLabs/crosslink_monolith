import Lean
import MetalHost
import MetalSource

open Lean

-- Include generated helpers and the bodies of the translated Rust functions.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`Blake3Chunk, `MetalProgram, `MetalSource, `MetalCompression,
              `MetalChain, `MetalGrid, `Launch, `MetalHost] do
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
    if count == 0 then throwError "No declarations checked in {mod}"
    logInfo m!"{mod} checked {count} declarations"

open MetalChain

#check source_exact
#check text_exact
#check mix_eq
#check round_eq
#check rounds_eq
#check compress_eq
#check run_eq
#check resume_eq
#check keyed_eq
#check parent_eq
#print Grid
#check Grid.base_eq
#check Grid.read_eq
#check Grid.write_eq
#check Grid.no_conflict
#check Grid.covered
#check Grid.inactive
#check Grid.active
#check Grid.thread_keyed
#print Host.binds
#print Host.launched
#print Host.correct
#print Host.placed
#check Host.dispatch
#check Host.leaves
#check Host.parents
#check Host.execution
#check Host.justified
#check Host.write_position
#check Host.leaves_agree
#check Host.parents_agree

#print axioms MetalChain.source_exact
#print axioms MetalChain.keyed_eq
#print axioms MetalChain.Grid.thread_keyed
#print axioms MetalChain.Host.leaves_agree
#print axioms MetalChain.Host.parents_agree
