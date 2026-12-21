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
#print RecursiveV3.Layout.flags
#print RecursiveV3.Layout.control
#check RecursiveV3.Layout.shape
#check RecursiveV3.Host.flags
#check RecursiveV3.Host.build
#check RecursiveV3.Host.shape
#check RecursiveV3.Host.control
#check RecursiveV3.Host.witness
#check RecursiveV3.Host.same_tag
#check RecursiveV3.Host.sibling

#eval "REC-11  Projection addresses"
#print RecursiveV3.Layout.cell
#check RecursiveV3.Host.projection
#check RecursiveV3.Layout.location
#check RecursiveV3.Layout.distinct

#eval "REC-14  Aeneas arithmetic scope"
#print axioms RecursiveV3.Host.flags
#print axioms RecursiveV3.Host.same_tag
#print axioms RecursiveV3.Host.build
#print axioms RecursiveV3.Host.shape
#print axioms RecursiveV3.Host.sibling
#print axioms RecursiveV3.Host.projection
