import Lean
import GkrControl.Run

open Lean

-- Inspect all definitions including generated and private helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let modules := [`GkrControl.TypesExternal,`GkrControl.Types,`GkrControl.FunsExternal,`GkrControl.Funs,`GkrControl.Arithmetic,`GkrControl.Linear,`GkrControl.Opening,`GkrControl.Controller,`GkrControl.Run]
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



#eval "Physical gate and word controller for the flat branch"
#print RustGkrControl.ops.BlakeOpening
#print RustGkrControl.Callbacks
#print RustGkrControl.ops.Reduction.claim
#print RustGkrControl.ops.converted
#print RustGkrControl.ops.opening
#print RustGkrControl.verify_outputs
#print RustGkrControl.verify_scaled
#print RustGkrControl.Linear
#print RustGkrControl.Emitted
#print RustGkrControl.Answer
#print RustGkrControl.Exit
#check RustGkrControl.fixed3
#check RustGkrControl.fixed2
#check RustGkrControl.convert
#check RustGkrControl.iterator
#check RustGkrControl.cast_values
#check RustGkrControl.times_value
#check RustGkrControl.plus_value
#check RustGkrControl.different
#check RustGkrControl.start_value
#check RustGkrControl.Linear.apply
#check RustGkrControl.all_fields
#check RustGkrControl.checked
#check RustGkrControl.exit
#check RustGkrControl.run
#check RustGkrControl.capacity
#print axioms RustGkrControl.fixed3
#print axioms RustGkrControl.fixed2
#print axioms RustGkrControl.convert
#print axioms RustGkrControl.iterator
#print axioms RustGkrControl.cast_values
#print axioms RustGkrControl.times_value
#print axioms RustGkrControl.plus_value
#print axioms RustGkrControl.different
#print axioms RustGkrControl.start_value
#print axioms RustGkrControl.Linear.apply
#print axioms RustGkrControl.all_fields
#print axioms RustGkrControl.checked
#print axioms RustGkrControl.exit
#print axioms RustGkrControl.run
#print axioms RustGkrControl.capacity
