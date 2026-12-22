import Lean
import RecGuard

open Lean

-- Reject local axioms and inspect the transitive dependencies of every
-- definition and proof of the module, including generated helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let some idx := env.getModuleIdx? `RecGuard | throwError "Missing module RecGuard"
  let mut count : Nat := 0
  for info in env.header.moduleData[idx.toNat]!.constants do
    match info with
    | .axiomInfo _ => throwError "Axiom {info.name} in RecGuard"
    | .thmInfo _ | .defnInfo _ | .opaqueInfo _ =>
      for a in ← collectAxioms info.name do
        unless allowed.contains a do throwError "Unexpected axiom {a} in {info.name}"
      count := count + 1
    | _ => continue
  if count == 0 then throwError "No declarations checked in RecGuard"
  logInfo m!"RecGuard checked {count} declarations"

#eval "REC-13  The shape premises as a public guard"
#print RecursiveV3.Packed.Reads
#print RecursiveV3.Follows
#print RecursiveV3.Guard.Fits
#print RecursiveV3.Guard.shaped
#check RecursiveV3.Guard.survives
#check RecursiveV3.Guard.kept
#check RecursiveV3.Guard.scheduled_iff
#print RecursiveV3.Guard.replay
#print RecursiveV3.Guard.model
#check RecursiveV3.Guard.no_new
#check RecursiveV3.Guard.reads
#check RecursiveV3.Guard.follows
#check RecursiveV3.Guard.premises_iff
#check RecursiveV3.Guard.reduce_of_guarded
#check RecursiveV3.Guard.reduce_guarded
#check RecursiveV3.Guard.accepted_of_guarded
#check RecursiveV3.Guard.accepted_iff
#check RecursiveV3.Guard.from_openings
#check RecursiveV3.Guard.assemble

#eval "REC-14  Kernel dependencies"
#print axioms RecursiveV3.Guard.premises_iff
#print axioms RecursiveV3.Guard.accepted_iff
#print axioms RecursiveV3.Guard.from_openings
#print axioms RecursiveV3.Guard.assemble
