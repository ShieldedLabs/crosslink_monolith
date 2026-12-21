import Lean
import FlatComposition
import FlatObservation
import FlatAccessCosts
import FlatSingleRead

open Lean

-- Look through imported definitions and proofs, including generated helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`FlatProtocol, `FlatRelay, `FlatAdvice, `FlatComposition, `FlatIssuance,
              `FlatObservation, `FlatPayload, `FlatPublicView, `FlatAccessMachine,
              `FlatAccessProof, `FlatAccessCosts, `FlatSingleRead] do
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

#check FlatAccess.read_iff
#check FlatAccess.inspect_iff
#check FlatAccess.unique
#check FlatAccess.accepted_iff
#check FlatAccess.accepted_view
#check FlatAccess.faithful_iff
#check FlatAccess.walk_bound
#check FlatAccess.run_bound
#check FlatAccess.compile_server
#check FlatAccess.compile_exact
#check FlatAccess.external_paid
#check FlatAccess.same_joint
#check FlatAccess.recording_iff
#check FlatAccess.public_necessary
#check FlatAccess.issued_necessary
#check FlatAccess.v4_iff
#check FlatAccess.account_setup
#check FlatAccess.statement_of_reply
#check FlatAccess.before_read
#check FlatAccess.read_or_fail
#check FlatAccess.success_path
#check FlatAccess.full_frame
#check FlatAccess.full_width
#check FlatAccess.short_reply
#check FlatAccess.full_cost
#check FlatAccess.issued_pair
#check FlatAccess.full_pair
#check FlatAccess.joint_floor
#check FlatAccess.single_law
#check FlatAccess.returned_cost
#check FlatAccess.single_path
#check FlatAccess.single_answers
#check FlatAccess.once_paid
#check FlatAccess.one_read
#check FlatAccess.all_pairs
