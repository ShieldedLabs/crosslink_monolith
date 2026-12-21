import Lean
import FlatFeasibility

open Lean

-- Inspect the transitive axiom set of every definition and proof, including helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`FlatProtocol, `FlatFeasibility] do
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
    if count == 0 then throwError "No declarations checked in {mod}"
    logInfo m!"{mod} checked {count} declarations"

#check FlatFeasibility.draws
#check FlatFeasibility.current_sampling
#check FlatFeasibility.level_checks
#check FlatFeasibility.direct_draws
#check FlatFeasibility.estimated_sizes
#check FlatFeasibility.full
#check FlatFeasibility.forwarded
#check FlatFeasibility.combine
