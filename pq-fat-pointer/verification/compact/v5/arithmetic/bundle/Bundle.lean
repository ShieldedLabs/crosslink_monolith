import RustField.Bound
import RustField.EqPacked
import RustMixed.Merge
import RustField.Unit
import RustHost.Bridge
import Lean

open Lean

-- Audit the transitive axioms of the complete extraction and all local
-- proofs, including private and compiler-generated definitions.
run_cmd do
  let env ← getEnv
  let modules := [`RustMixed.Merge, `RustField.Assoc, `RustField.Unit, `RustField.EqTable, `RustField.EqPacked, `RustField.Bound]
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

#print axioms Deferred.arm_dot
#print axioms Deferred.x86_dot
#print axioms ScalarBridge.times_assoc
#print axioms ScalarBridge.times_plus
#print axioms ScalarBridge.one_times
#print axioms ScalarBridge.mul_comm_bounded
#print axioms ScalarBridge.mul_assoc_bounded
#print axioms ScalarBridge.mul_xor_bounded
#print axioms ScalarBridge.weights_correct
#print axioms RustNeon.packed_weights
#print axioms RustYmm.packed_weights
#print axioms ScalarBridge.residual_plain
#print axioms ScalarBridge.eq_kernel_plain
