import Lean
import FullChecks

open Lean

run_cmd do
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let env ← getEnv
  let modules := (← IO.FS.lines "full-modules.txt").toList.map String.toName
  unless modules.contains `Reduce.Verifier do
    throwError "Missing native entry point"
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
    logInfo m!"{mod} checked {count} declarations"

#print axioms Compact.Portable.NativeFlat.standalone
#print axioms Compact.Portable.NativeFlat.accepts
#print axioms Compact.Portable.NativeFlat.delivered
#print axioms RustSignature.parallel_checked
