import Lean
import WideChecks

open Lean

-- Inspect all definitions including generated and private helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let modules := ((← IO.FS.lines "modules.txt").toList.map String.toName)
  unless modules.contains `WideChecks do throwError "Incomplete audit list"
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

#check Compact.Wide.marker_bytes
#check Compact.Wide.roster_row
#check Compact.Wide.sums
#check Compact.Wide.region
#check Compact.Wide.estimate_full
#check Compact.Wide.explicit_rosters
#check RustPilot.stake_spec
#check RustPilot.tally_spec
#check Admission.admit_typed
#check FlatSpec.Disclosed.check_iff
#check FlatSpec.Disclosed.unique_iff
#check FlatSpec.Disclosed.batch_length
#check FlatSpec.Disclosed.batch_max
#check FlatSpec.Disclosed.full_nonempty
#check Blake3Agreement.gates
#check Blake3Agreement.indexed_stream
#check Blake3Application.flat
#check SignatureTrace.cost
#check FlatTrace.unique_iff
#check CallerCheck.compare
#check CallerCheck.fields_iff
#check CallerCheck.verify_for
#check CallerCheck.mixed
#check FlatProtocol.pinned_admission
#check FlatProtocol.candidate_perfect_iff
#print axioms CallerCheck.mixed
#print axioms FlatTrace.unique_iff

#print Compact.Pair.Public
#print Compact.Pair.Children
#print Compact.Pair.Child
#print Compact.Pair.Relation
#print Compact.Pair.Claim
#print Compact.Pair.Opening.Valid
#check Compact.Pair.check_iff
#check Compact.Pair.lengths
#check Compact.Pair.ordered
#check Compact.Pair.same_statement_twice
#check Compact.Pair.child_admission
#check Compact.Pair.both_admitted
#check Compact.Pair.child_opening
#check Compact.Pair.Opening.serializable
#check Compact.Pair.normalized
#check Compact.Pair.claim_iff
#check Compact.Pair.translated
#check Compact.Pair.mixed
#print axioms Compact.Pair.claim_iff
#print axioms Compact.Pair.mixed
