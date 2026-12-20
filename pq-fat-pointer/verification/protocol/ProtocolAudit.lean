import Lean
import FlatProtocol

open Lean

-- Inspect the transitive axiom set of every definition and proof, including helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`FlatProtocol] do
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

#check FlatProtocol.roundtrip
#check FlatProtocol.exact_parse
#check FlatProtocol.frame_size
#check FlatProtocol.no_suffix
#check FlatProtocol.call_count
#check FlatProtocol.accepts
#check FlatProtocol.independent
#check FlatProtocol.candidate_format
#check FlatProtocol.candidate_perfect_iff
