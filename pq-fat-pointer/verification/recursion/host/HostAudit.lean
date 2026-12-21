import Lean
import HostProof

open Lean

-- Reject accidental local axioms and inspect all transitive dependencies
-- of definitions and proofs, including automatically generated helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`RecLayout, `Geometry, `HostProof] do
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

open RecursiveV3

#eval "REC-10  Control words in the translated Rust projection"
#print Layout.flags
#print Layout.control
#check Layout.shape
#check Host.flags
#check Host.build
#check Host.shape
#check Host.control
#check Host.witness
#check Host.same_tag
#check Host.sibling

#eval "REC-11  Projection addresses"
#print Layout.cell
#check Host.projection
#check Layout.location
#check Layout.distinct

#eval "REC-14  Aeneas arithmetic scope"
#print axioms Host.flags
#print axioms Host.same_tag
#print axioms Host.build
#print axioms Host.shape
#print axioms Host.sibling
#print axioms Host.projection
