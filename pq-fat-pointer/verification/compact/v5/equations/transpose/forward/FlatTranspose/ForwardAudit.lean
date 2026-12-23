import FlatTranspose.Forward
import Lean

open Lean

run_cmd do
  let env ← getEnv
  let modules := [`FlatTranspose.Primitive, `FlatTranspose.Compiler, `FlatTranspose.Scheduled,
    `FlatTranspose.Eval, `FlatTranspose.Simulation, `FlatTranspose.Rounds, `FlatTranspose.Forward]
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let mut count : Nat := 0
  for mod in modules do
    let some idx := env.getModuleIdx? mod | throwError "Missing proof module {mod}"
    let before := count
    for info in env.header.moduleData[idx.toNat]!.constants do
      match info with
      | .axiomInfo _ => throwError "Axiom {info.name} in {mod}"
      | .thmInfo _ | .defnInfo _ | .opaqueInfo _ =>
        for a in ← collectAxioms info.name do
          unless allowed.contains a do throwError "Unexpected axiom {a} in {info.name}"
        count := count + 1
      | _ => continue
    if before == count then throwError "No declarations checked in {mod}"
  logInfo m!"Audited modules {String.intercalate " " (modules.map toString)}"
  logInfo m!"Checked axiom dependencies of {count} declarations across {modules.length} modules"

#print axioms FlatTranspose.schedule_cert
#print axioms FlatTranspose.forward_exact
#print axioms FlatTranspose.exact_bias
#print axioms FlatTranspose.exact_check
