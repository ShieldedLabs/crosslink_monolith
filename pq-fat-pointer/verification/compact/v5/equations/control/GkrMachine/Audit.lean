import Lean
import GkrMachine.Run

open Lean

-- Inspect all definitions including generated and private helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let modules := [`GkrMachine.Word,`GkrMachine.Weighted,`GkrMachine.Packed,`GkrMachine.Adapter,`GkrMachine.Run]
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



#eval "x86 and Apple gate products and weighted terminal evaluation"
#print RustGkrControl.Machine.Backend
#print RustGkrControl.Machine.wide
#print RustGkrControl.Machine.join
#print RustGkrControl.Machine.reduce
#print RustGkrControl.Machine.block
#print RustGkrControl.Machine.multiply
#print RustGkrControl.Machine.accumulate
#print RustGkrControl.Machine.visitBlocks
#print RustGkrControl.Machine.evaluate
#print RustGkrControl.Machine.pair
#print RustGkrControl.Machine.triples
#print RustGkrControl.Machine.table
#print RustGkrControl.Machine.check
#print RustGkrControl.Machine.callbacks
#print RustGkrControl.Machine.verify
#check RustGkrControl.Machine.join_ok
#check RustGkrControl.Machine.block_ok
#check RustGkrControl.Machine.multiply_ok
#check RustGkrControl.Machine.accumulate_ok
#check RustGkrControl.Machine.visit_ok
#check RustGkrControl.Machine.indices
#check RustGkrControl.Machine.weighted
#check RustGkrControl.Machine.x86
#check RustGkrControl.Machine.apple
#check RustGkrControl.Machine.pair_ok
#check RustGkrControl.Machine.triples_ok
#check RustGkrControl.Machine.tables
#check RustGkrControl.Machine.check_eq
#check RustGkrControl.Machine.linear
#check RustGkrControl.Machine.callbacks_eq
#check RustGkrControl.Machine.same
#check RustGkrControl.Machine.run
#print axioms RustGkrControl.Machine.join_ok
#print axioms RustGkrControl.Machine.block_ok
#print axioms RustGkrControl.Machine.multiply_ok
#print axioms RustGkrControl.Machine.accumulate_ok
#print axioms RustGkrControl.Machine.visit_ok
#print axioms RustGkrControl.Machine.indices
#print axioms RustGkrControl.Machine.weighted
#print axioms RustGkrControl.Machine.x86
#print axioms RustGkrControl.Machine.apple
#print axioms RustGkrControl.Machine.pair_ok
#print axioms RustGkrControl.Machine.triples_ok
#print axioms RustGkrControl.Machine.tables
#print axioms RustGkrControl.Machine.check_eq
#print axioms RustGkrControl.Machine.linear
#print axioms RustGkrControl.Machine.callbacks_eq
#print axioms RustGkrControl.Machine.same
#print axioms RustGkrControl.Machine.run
