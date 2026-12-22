import FlatTranspose.Scalar
import Lean

open Lean

run_cmd do
  let env ← getEnv
  let modules := [`FlatTranspose.Scatter, `FlatTranspose.Step, `FlatTranspose.Tape,
    `FlatTranspose.Projection, `FlatTranspose.Trace, `FlatTranspose.Concrete,
    `FlatTranspose.Wiring, `FlatTranspose.Scalar]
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

#print axioms FlatTranspose.dot_reverse
#print axioms FlatTranspose.native_transpose
#print axioms FlatTranspose.wiring_correct
#print axioms FlatTranspose.check_correct
#print axioms FlatTranspose.gate_scalar
#print axioms FlatTranspose.memory_scalar
