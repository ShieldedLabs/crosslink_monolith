import Lean
import BlincsReference

open Lean

-- Inspect the transitive axiom set of every definition and proof, including helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`FlatSuite, `BlincsReference] do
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

#check FlatSuite.Valid.selected_iff
#check FlatSuite.Valid.signed
#check FlatSuite.Valid.eligible
#check FlatSuite.row128_wire
#check FlatSuite.subtree128
#check FlatSuite.witness128
#check FlatSuite.valid128
#check FlatSuite.truth128
#check FlatSuite.full128
#check FlatSuite.check_iff
#check FlatSuite.rejects_mismatch
#check FlatSuite.disabled160
