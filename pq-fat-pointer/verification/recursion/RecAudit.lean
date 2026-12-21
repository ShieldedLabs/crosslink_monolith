import Lean
import RecBundle

open Lean

-- Reject accidental local axioms and inspect all transitive dependencies
-- of definitions and proofs, including automatically generated helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`MergeAuth, `RecFrame, `RecReference, `RecSchedule, `RecSparse, `RecCircuit,
              `RecWalk, `RecContract, `RecCapacity, `RecBundle] do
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

#eval "REC-01  Meaning at each index"
#print FlatSpec.ValidFatPointer
#print FlatSpec.TrueStatement
#check quorum_at

#eval "REC-02  Which inputs"
#print Supported
#print Schedule.stack
#print Schedule.plan
#check Schedule.plan_iff
#check Schedule.public_checks

#eval "REC-03  Mathematical witnesses and the missing byte bridge"
#print Model
#print Own
#print CanSerialize
#check ordered_children

#eval "REC-04  Binding before hashing, no issuance premise"
#print seedBytes
#check Schedule.binds
#check unique_input

#eval "REC-05  Honest assembly with an explicit generation obligation"
#print Generated
#check assemble

#eval "REC-06  Roster compression"
#print Represents
#print Restores
#print chooseRecord
#check framed_write
#check Reader.roundtrip

#eval "REC-07  Local failure alternatives, no probability bound"
#print Accepted
#check failure

#eval "REC-08  The parser and the complete envelope"
#print Framed
#print Reader.read
#check Reader.read_iff
#check Reader.unique
#check Reader.rejected
#check Reader.raw_prefix
#check seed_injective
#check cells_unique
#check cell_count

#eval "REC-09  Native handoff"
#print Walk
#print Message.advance
#print standalone
#print defer
#print Discharged
#check job_count
#check discharge_iff

#eval "REC-10  Shared Merkle paths, domain keys and left padding"
#print Sparse.source
#print Sparse.Wired
#check Sparse.keys_differ
#check Sparse.wired_iff
#check Sparse.each_path
#print Circuit.WiredLeaf
#check Circuit.padding_iff
#check Circuit.leaf_iff
#check Circuit.gates_iff
#check Circuit.opening_at

#eval "REC-11  Same message words in both equations"
#print Circuit.Basis
#print Circuit.directValue
#print Circuit.projection
#print Circuit.accumulated
#check Circuit.no_truncation
#check Circuit.projected
#check Circuit.batched_iff
#check Circuit.individual_iff

#eval "REC-12  Ordered forest before randomized compression"
#print Reduce
#print Realized
#check reduce_unique
#check recover
#check forest_iff
#check segments

#eval "REC-13  Limits"
#print Capacity.Scheduled
#print Follows
#check Schedule.ladder
#check frame_limit
#check Capacity.child_bound
#check Capacity.child_fits
#check Capacity.forest_bound
#check fits

#eval "REC-14  Kernel dependencies"
#print axioms RecursiveV3.Schedule.binds
#print axioms RecursiveV3.Circuit.opening_at
#print axioms RecursiveV3.discharge_iff
#print axioms RecursiveV3.forest_iff
#print axioms RecursiveV3.Capacity.forest_bound
#print axioms RecursiveV3.ordered_children
#print axioms RecursiveV3.quorum_at
#print axioms RecursiveV3.assemble
#print axioms RecursiveV3.failure
