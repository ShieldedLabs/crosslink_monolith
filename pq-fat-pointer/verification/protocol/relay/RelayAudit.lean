import Lean
import FlatComposition
import FlatObservation
import FlatPayload

open Lean

-- Look through imported definitions and proofs, including generated helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`FlatProtocol, `FlatRelay, `FlatAdvice, `FlatComposition, `FlatIssuance,
              `FlatObservation, `FlatPayload] do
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

#check FlatRelay.read_iff
#check FlatRelay.full_reply
#check FlatRelay.soundness_iff
#check FlatRelay.binding_iff
#check FlatRelay.v4_truth
#check FlatRelay.fits_max
#check FlatRelay.covers_public
#check FlatRelay.strict_iff
#check FlatRelay.v4_issued
#check FlatRelay.PublicSlice.necessary
#check FlatRelay.issued_control
#check FlatRelay.after_public
#check FlatRelay.after_bound
#check FlatRelay.from_reader
#check FlatRelay.reader_equivalence
#check FlatRelay.hit
#check FlatRelay.no_future
#check FlatRelay.unobserved
#check FlatRelay.replayed
#check FlatRelay.lifetime
#check FlatRelay.full_payload
#check FlatRelay.Account.pays
#check FlatRelay.strict_of_session
#check FlatRelay.public_only
#check FlatRelay.observed_iff
#check FlatRelay.observed_opens
#check FlatRelay.checked_lifetime
#check FlatRelay.Payload.accepted_rows
#check FlatRelay.Payload.made_rows
#check FlatRelay.Payload.issued_fragment
#check FlatRelay.Payload.opening_rows
