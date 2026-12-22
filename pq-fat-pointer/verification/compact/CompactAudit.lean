import Lean
import CompactLengths

open Lean

-- Inspect all definitions including generated and private helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let modules := [`RustRoster, `PilotDecoded, `Pilot.Read, `Pilot.Header,
    `Pilot.Rows, `Pilot.Tally, `Pilot, `Admission, `FlatProtocol, `FlatRelay,
    `FlatPayload, `CompactFrame, `CompactReference, `RustCompact,
    `CompactPortable, `CompactRoot, `CompactKernels, `CompactDriver,
    `CompactAgreement, `CompactLengths]
  for mod in modules do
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
    if count == 0 then throwError "Empty module {mod}"
    logInfo m!"{mod} checked {count} declarations"

open Compact Compact.Portable

#check Compact.unframe_iff
#check Compact.after_iff
#check Compact.verify_iff
#check Compact.reference_refines
#check word
#check supported
#check payload
#check compare_root
#print Compact.Portable.Input
#print Compact.Portable.Laws
#check lean_laws
#check complete_spec
#check driver
#check lengths_reject
#check reference_kernel
#check agreement
#check portable_refines
#check mixed_refines
#check mixed_agreement
#check Gate.instrumentation
#check Gate.reject
#check Gate.goals

#print axioms Compact.reference_refines
#print axioms Compact.Portable.mixed_refines
#print axioms Compact.Portable.Gate.goals
