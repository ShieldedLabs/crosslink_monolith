import RustField.Equations
import Lean

open Lean

-- Audit the transitive axioms of the complete extraction and all local
-- proofs, including private and compiler-generated definitions.
run_cmd do
  let env ← getEnv
  let modules := [`RustField.Types,
    `RustField.FunsExternal,
    `RustField.Funs,
    `RustField.Base,
    `RustField.ScalarBridge,
    `RustField.Kmul,
    `RustField.Extension,
    `RustField.Masked,
    `RustField.Class,
    `RustField.Low,
    `RustField.Carryless,
    `RustField.Reduce,
    `RustField.BaseCorrect,
    `RustField.Equations]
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

#print axioms ScalarBridge.ofScalar_scalar
#print axioms ScalarBridge.scalar_ofScalar
#print axioms ScalarBridge.add_correct
#print axioms ScalarBridge.base_correct
#print axioms ScalarBridge.extension_correct
#print axioms ScalarBridge.sum_extracted
#print axioms ScalarBridge.prod_extracted
#print axioms ScalarBridge.dot_correct
#print axioms ScalarBridge.eq_correct
#print axioms ScalarBridge.horner_correct
#print axioms ScalarBridge.fold_correct
