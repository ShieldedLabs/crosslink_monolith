import ChainStep.Layer
import Lean

open Lean

-- Audit the transitive axioms of the complete extraction and all local
-- proofs, including private and compiler-generated definitions.
run_cmd do
  let env ← getEnv
  let modules := [`PlanCalls.Signature, `PlanCalls.Counts, `PlanCalls.Selected,
    `ChainStep.Types, `ChainStep.FunsExternal, `ChainStep.Funs, `ChainStep.Base,
    `ChainStep.Step, `ChainStep.Inner, `ChainStep.Chain, `ChainStep.Outer, `ChainStep.Correct,
    `ChainStep.Combine, `ChainStep.Layer]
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

#print axioms PlanCost.signature_count
#print axioms PlanCost.exact_plans
#print axioms ChainStep.chains_correct
#print axioms ChainStep.upper_correct
#print axioms ChainStep.layer_tail
