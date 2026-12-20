import Audit
import RustAudit
import Admission

/-!
Replay the complete joint import closure in one official kernel environment.
Also check every local declaration in the composition module, including
generated proof helpers. Audit and RustAudit cover the input libraries.
-/

open Lean

run_cmd do
  let env ← getEnv
  let some idx := env.getModuleIdx? `Admission | throwError "Missing composition module"
  let mut checked : Nat := 0
  for info in env.header.moduleData[idx.toNat]!.constants do
    match info with
    | .axiomInfo _ => throwError "Unexpected axiom {info.name}"
    | .thmInfo _ | .defnInfo _ | .opaqueInfo _ =>
      for ax in ← collectAxioms info.name do
        unless [``propext, ``Classical.choice, ``Quot.sound].contains ax do
          throwError "Unexpected axiom {ax} in {info.name}"
      checked := checked + 1
    | _ => continue
  if checked == 0 then throwError "Missing admission theorems"
  logInfo m!"Checked axiom dependencies of {checked} declarations in Admission"

#print axioms Admission.rust_bytes
#print axioms Admission.rust_rejects
#print axioms Admission.agree
#print axioms Admission.execute_agrees
#print axioms Admission.typed
#print axioms Admission.on_witness
#print axioms Admission.admit_agrees
#print axioms Admission.admit_typed
#print axioms Admission.executeParts_agrees
#print axioms Admission.bad_lengths
#print axioms Admission.compare_rosters
