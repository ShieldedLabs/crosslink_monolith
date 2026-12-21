import Lean
import RecPlaced
import RecCredit

open Lean

-- Reject accidental local axioms and inspect all transitive dependencies
-- of definitions and proofs, including automatically generated helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`MergeAuth, `Wiring, `LinkSumcheck, `LinkSecurity,
              `RecFrame, `RecReference, `RecSchedule, `RecSparse, `RecCircuit,
              `RecWalk, `RecContract, `RecCapacity, `RecBundle, `RecLayout,
              `RecWires, `RecTokens, `RecOpenings, `RecSuffix, `RecPacked,
              `RecSegments, `RecBatching, `RecLinks, `RecSoundness, `RecDestinations,
              `RecRelay, `RecCredit, `RecPhysical, `RecPlaced] do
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
#check RecursiveV3.quorum_at

#eval "REC-02  Which inputs"
#print RecursiveV3.Supported
#print RecursiveV3.Schedule.stack
#print RecursiveV3.Schedule.plan
#check RecursiveV3.Schedule.plan_iff
#check RecursiveV3.Schedule.public_checks

#eval "REC-03  Mathematical witnesses and the missing byte bridge"
#print RecursiveV3.Model
#print RecursiveV3.Own
#print RecursiveV3.CanSerialize
#print RecursiveV3.Packed.NativeBridge
#check RecursiveV3.Packed.serialize
#check RecursiveV3.ordered_children
#print RecursiveV3.Relay.width
#print RecursiveV3.Relay.rebuild
#check RecursiveV3.Relay.consumes
#print RecursiveV3.Relay.Rebuilt
#check RecursiveV3.Relay.ordered
#check RecursiveV3.Relay.accepted
#print RecursiveV3.Relay.Matched
#check RecursiveV3.Relay.from_openings

#eval "REC-04  Candidate prior issuance rule and pre-hash binding"
#print RecursiveV3.Credit.Receipt
#print RecursiveV3.Credit.Event
#print RecursiveV3.Credit.earlier
#print RecursiveV3.Credit.Honest
#print RecursiveV3.Credit.Result
#print RecursiveV3.Credit.Answer
#print RecursiveV3.Credit.Children
#print RecursiveV3.Credit.Covered
#check RecursiveV3.Credit.no_credit
#check RecursiveV3.Credit.parent_match
#check RecursiveV3.Credit.child_match
#check RecursiveV3.Credit.children_only
#check RecursiveV3.Credit.without_result
#check RecursiveV3.Credit.new_parent
#check RecursiveV3.Credit.new_child
#check RecursiveV3.Credit.quorum
#print RecursiveV3.seedBytes
#check RecursiveV3.Schedule.binds
#check RecursiveV3.unique_input

#eval "REC-05  Honest assembly with an explicit generation obligation"
#print RecursiveV3.Generated
#check RecursiveV3.assemble

#eval "REC-06  Roster compression"
#print RecursiveV3.Represents
#print RecursiveV3.Restores
#print RecursiveV3.chooseRecord
#check RecursiveV3.framed_write
#check RecursiveV3.Reader.roundtrip

#eval "REC-07  Local failure alternatives, no probability bound"
#print RecursiveV3.Accepted
#check RecursiveV3.failure

#eval "REC-08  The parser and the complete envelope"
#print RecursiveV3.Framed
#print RecursiveV3.Reader.read
#check RecursiveV3.Reader.read_iff
#check RecursiveV3.Reader.unique
#check RecursiveV3.Reader.rejected
#check RecursiveV3.Reader.raw_prefix
#check RecursiveV3.seed_injective
#check RecursiveV3.cells_unique
#check RecursiveV3.cell_count

#eval "REC-09  Native handoff"
#print RecursiveV3.Walk
#print RecursiveV3.Message.advance
#print RecursiveV3.standalone
#print RecursiveV3.defer
#print RecursiveV3.Discharged
#check RecursiveV3.job_count
#check RecursiveV3.discharge_iff

#eval "REC-10  Shared Merkle paths, domain keys and left padding"
#print RecursiveV3.Sparse.source
#print RecursiveV3.Sparse.Wired
#check RecursiveV3.Sparse.keys_differ
#check RecursiveV3.Sparse.wired_iff
#check RecursiveV3.Sparse.each_path
#print RecursiveV3.Circuit.WiredLeaf
#check RecursiveV3.Circuit.padding_iff
#check RecursiveV3.Circuit.leaf_iff
#check RecursiveV3.Circuit.gates_iff
#check RecursiveV3.Circuit.opening_at
#check RecursiveV3.Addresses.dimensions
#check RecursiveV3.Addresses.block_tag
#check RecursiveV3.Addresses.tag
#check RecursiveV3.Addresses.halves
#print RecursiveV3.Physical.cell
#print RecursiveV3.Physical.Faithful
#print RecursiveV3.Physical.Enabled
#print RecursiveV3.Physical.Valid
#print RecursiveV3.Physical.Located
#check RecursiveV3.Physical.compression
#print RecursiveV3.Physical.Run
#print RecursiveV3.Physical.Leaf
#check RecursiveV3.Physical.zeros
#check RecursiveV3.Physical.leaf
#print RecursiveV3.Physical.Reads
#check RecursiveV3.Physical.branch
#print RecursiveV3.Physical.route
#print RecursiveV3.Physical.Uncovered
#print RecursiveV3.Physical.Tree
#print RecursiveV3.Physical.Placed
#check RecursiveV3.Physical.wired
#check RecursiveV3.Physical.auth

#eval "REC-11  Same message words in both equations"
#print RecursiveV3.Circuit.Basis
#print RecursiveV3.Circuit.directValue
#print RecursiveV3.Circuit.projection
#print RecursiveV3.Circuit.accumulated
#check RecursiveV3.Circuit.no_truncation
#check RecursiveV3.Circuit.projected
#check RecursiveV3.Circuit.batched_iff
#check RecursiveV3.Circuit.individual_iff
#check RecursiveV3.Addresses.projection_cell
#check RecursiveV3.Physical.row_at
#check RecursiveV3.Physical.read_word
#print RecursiveV3.Physical.load
#check RecursiveV3.Physical.projection
#print RecursiveV3.Links.differences
#check RecursiveV3.Links.length
#check RecursiveV3.Links.all

#eval "REC-12  Ordered forest and conditional interactive check"
#print RecursiveV3.Reduce
#print RecursiveV3.Realized
#check RecursiveV3.reduce_unique
#check RecursiveV3.recover
#check RecursiveV3.forest_iff
#check RecursiveV3.segments
#print RecursiveV3.Segments.emit
#check RecursiveV3.Segments.disjoint
#check RecursiveV3.Segments.coverage
#check RecursiveV3.Segments.alloc
#print RecursiveV3.Links.Represents
#check RecursiveV3.Links.direct
#print RecursiveV3.Batching.residual
#check RecursiveV3.Batching.affine
#check RecursiveV3.Batching.count
#print RecursiveV3.Interactive.accepted
#print RecursiveV3.Interactive.transcripts
#check RecursiveV3.Interactive.honest
#check RecursiveV3.Interactive.count
#check RecursiveV3.Interactive.forest
#print RecursiveV3.Destinations.Kind
#print RecursiveV3.Destinations.atColumn
#print RecursiveV3.Destinations.Holds
#check RecursiveV3.Destinations.distinct
#check RecursiveV3.Destinations.satisfies_iff
#check RecursiveV3.Destinations.card
#check RecursiveV3.Destinations.local_bound
#check RecursiveV3.Physical.represents
#check RecursiveV3.Physical.complete
#check RecursiveV3.Physical.local_bound

#eval "REC-13  Rebuilding standalone openings and size limits"
#print RecursiveV3.Capacity.Scheduled
#print RecursiveV3.Follows
#check RecursiveV3.Schedule.ladder
#check RecursiveV3.frame_limit
#check RecursiveV3.Capacity.child_bound
#check RecursiveV3.Capacity.child_fits
#check RecursiveV3.Capacity.forest_bound
#check RecursiveV3.fits
#print RecursiveV3.Tokens.pack
#check RecursiveV3.Tokens.read_iff
#check RecursiveV3.Tokens.unique
#check RecursiveV3.Openings.ordered
#check RecursiveV3.Openings.holes_mem
#check RecursiveV3.Openings.holes_ordered
#check RecursiveV3.Openings.row_roundtrip
#check RecursiveV3.Openings.row_unique
#check RecursiveV3.Openings.digest_roundtrip
#print RecursiveV3.Suffix.sides
#print RecursiveV3.Suffix.data
#print RecursiveV3.Suffix.encode
#check RecursiveV3.Suffix.rebuild
#print RecursiveV3.Packed.front
#print RecursiveV3.Packed.childBytes
#print RecursiveV3.Packed.Reads
#check RecursiveV3.Packed.front_bound
#check RecursiveV3.Packed.child_bound
#check RecursiveV3.Packed.full_example
#check RecursiveV3.Packed.complete
#check RecursiveV3.Packed.body_bound

#eval "REC-14  Kernel dependencies"
#print axioms RecursiveV3.Schedule.binds
#print axioms RecursiveV3.Circuit.opening_at
#print axioms RecursiveV3.discharge_iff
#print axioms RecursiveV3.forest_iff
#print axioms RecursiveV3.Capacity.forest_bound
#print axioms RecursiveV3.ordered_children
#print axioms RecursiveV3.Relay.ordered
#print axioms RecursiveV3.Relay.from_openings
#print axioms RecursiveV3.Credit.without_result
#print axioms RecursiveV3.Credit.quorum
#print axioms RecursiveV3.quorum_at
#print axioms RecursiveV3.Addresses.projection_cell
#print axioms RecursiveV3.Suffix.rebuild
#print axioms RecursiveV3.Packed.complete
#print axioms RecursiveV3.Packed.serialize
#print axioms RecursiveV3.Segments.alloc
#print axioms RecursiveV3.Interactive.forest
#print axioms RecursiveV3.Destinations.local_bound
#print axioms RecursiveV3.Physical.compression
#print axioms RecursiveV3.Physical.projection
#print axioms RecursiveV3.Physical.auth
#print axioms RecursiveV3.Physical.complete
#print axioms RecursiveV3.Physical.local_bound
#print axioms RecursiveV3.assemble
#print axioms RecursiveV3.failure
