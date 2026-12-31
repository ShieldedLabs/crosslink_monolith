import Lean
import GkrWiring.Run

open Lean

-- Inspect all definitions including generated and private helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let modules := [`GkrWiring.Bounds,`GkrWiring.Powers,`GkrWiring.Storage,`GkrWiring.Terminal,`GkrWiring.Adapter,`GkrWiring.Run]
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



#eval "Translated equality tables and finite verifier wiring"
#print RustGkrControl.Physical.Powers
#print RustGkrControl.Physical.triple
#print RustGkrControl.Physical.gateWeights
#print RustGkrControl.Physical.entries
#print RustGkrControl.Physical.stored
#print RustGkrControl.Physical.terminal
#print RustGkrControl.Physical.emit
#print RustGkrControl.Physical.table
#print RustGkrControl.Physical.check
#print RustGkrControl.Physical.callbacks
#print RustGkrControl.Physical.verify
#check RustGkrControl.Physical.step_eq
#check RustGkrControl.Physical.reverse_eq
#check RustGkrControl.Physical.transpose_eq
#check RustGkrControl.Physical.successive_eq
#check RustGkrControl.Physical.Powers.list
#check RustGkrControl.Physical.gate_eq
#check RustGkrControl.Physical.layer_eq
#check RustGkrControl.Physical.memory_eq
#check RustGkrControl.Physical.entries_read
#check RustGkrControl.Physical.stored_length
#check RustGkrControl.Physical.terminal_eq
#check RustGkrControl.Physical.evaluation
#check RustGkrControl.Physical.tables
#check RustGkrControl.Physical.check_eq
#check RustGkrControl.Physical.linear
#check RustGkrControl.Physical.run
#print axioms RustGkrControl.Physical.step_eq
#print axioms RustGkrControl.Physical.reverse_eq
#print axioms RustGkrControl.Physical.transpose_eq
#print axioms RustGkrControl.Physical.successive_eq
#print axioms RustGkrControl.Physical.Powers.list
#print axioms RustGkrControl.Physical.gate_eq
#print axioms RustGkrControl.Physical.layer_eq
#print axioms RustGkrControl.Physical.memory_eq
#print axioms RustGkrControl.Physical.entries_read
#print axioms RustGkrControl.Physical.stored_length
#print axioms RustGkrControl.Physical.terminal_eq
#print axioms RustGkrControl.Physical.evaluation
#print axioms RustGkrControl.Physical.tables
#print axioms RustGkrControl.Physical.check_eq
#print axioms RustGkrControl.Physical.linear
#print axioms RustGkrControl.Physical.run
