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

#print Compact.Parent.profile
#print Compact.Parent.Accepts
#print Compact.Parent.Law
#check Compact.Parent.marker_exact
#check Compact.Parent.marker_bound
#check Compact.Parent.payload_iff
#check Compact.Parent.check_iff
#check Compact.Parent.translated_payload
#check Compact.Parent.translated
#check Compact.Parent.translated_for
#check Compact.Parent.withBody_law
#check Compact.Parent.mixed
#check Compact.Parent.pinned_children
#check Compact.Parent.lengths
#print axioms Compact.Parent.translated_for
#print axioms Compact.Parent.pinned_children

#print Compact.Portable.Tree.HashLaws
#check Compact.Portable.Tree.width
#check Compact.Portable.Tree.individual
#check Compact.Portable.Tree.admitted_rows
#check Compact.Portable.Tree.subtree
#check Compact.Portable.Tree.digest
#print axioms Compact.Portable.Tree.digest

#check Compact.Portable.Standard.mix
#check Compact.Portable.Standard.round
#check Compact.Portable.Standard.permute
#check Compact.Portable.Standard.rounds
#check Compact.Portable.Standard.compress
#check Compact.Portable.Standard.padded
#check Compact.Portable.Standard.load
#check Compact.Portable.Standard.write
#check Compact.Portable.Standard.single
#check Compact.Portable.Standard.derive
#check Compact.Portable.Standard.join
#check Compact.Portable.Standard.hash_laws
#check Compact.Portable.Standard.digest
#print axioms Compact.Portable.Standard.compress
#print axioms Compact.Portable.Standard.derive
#print axioms Compact.Portable.Standard.digest

-- Ordered statement, roster and hint bytes.
#check Compact.Portable.Standard.output
#check Compact.Portable.Standard.block_bytes
#check Compact.Portable.Standard.left_chunks
#check Compact.Portable.Standard.output_hash
#check Compact.Portable.Standard.compress_hash
#check Compact.Portable.Standard.keyed_chunk
#check Compact.Portable.Standard.keyed_tree
#check Compact.Portable.Standard.domain_key
#check Compact.Portable.Standard.statement_hash
#check Compact.Portable.Standard.statement_hash_overflow
#check Compact.Portable.input_cap
#print axioms Compact.Portable.Standard.keyed_tree
#print axioms Compact.Portable.Standard.statement_hash
#print axioms Compact.Portable.Standard.statement_hash_overflow

#check TapeCursor.front
#check TapeCursor.back
#check TapeCursor.adjacent_front
#check TapeCursor.completed_iff
#check TapeCursor.replayed_iff
#check TapeCursor.framing
#check TapeCursor.next_front
#check TapeCursor.next_back
#print axioms TapeCursor.front
#print axioms TapeCursor.back
#print axioms TapeCursor.framing
#print axioms TapeCursor.next_front
#print axioms TapeCursor.next_back

#eval "Native 192-bit scalar and nonce reads"
#print TapeScalar.wordModel
#print TapeScalar.model
#print TapeScalar.decode
#print TapeScalar.pack
#print TapeScalar.shortUsed
#check TapeScalar.word
#check TapeScalar.scalar
#check TapeScalar.packed
#check TapeScalar.exact_read
#check TapeScalar.nonce_width
#check TapeScalar.read_scalar
#print axioms TapeScalar.exact_read
#print axioms TapeScalar.nonce_width
#print axioms TapeScalar.read_scalar

#eval "Native digest transport, observation order and Merkle siblings"
#print TapeDigest.rootModel
#print TapeDigest.rootBytes
#print TapeDigest.siblingBytes
#print TapeDigest.halves
#print TapeDigest.slot
#print TapeDigest.padded
#check TapeDigest.copy_digest
#check TapeDigest.root
#check TapeDigest.sibling
#check TapeDigest.short
#check TapeDigest.ordered_slots
#check TapeDigest.read_root
#check TapeDigest.read_sibling
#print axioms TapeDigest.root
#print axioms TapeDigest.sibling
#print axioms TapeDigest.short
#print axioms TapeDigest.ordered_slots
#print axioms TapeDigest.read_root
#print axioms TapeDigest.read_sibling

#eval "Translated commitment, challenge loop and out-of-domain value"
#print TapeOod.opening
#print TapeOod.Reader
#print TapeOod.Reader.view
#print TapeOod.root
#print TapeOod.sample
#print TapeOod.value
#print TapeOod.adapter
#print TapeOod.answer
#print TapeOod.frontier
#print TapeOod.continueWith
#check TapeOod.scalar_bytes
#check TapeOod.draw_loop
#check TapeOod.exact_read
#check TapeOod.resume
#check TapeOod.initial_budget
#check TapeOod.initial_read
#check TapeOod.schedule_prefix
#check TapeOod.shape_bounds
#check TapeOod.replay_prefix
#print axioms TapeOod.exact_read
#print axioms TapeOod.resume
#print axioms TapeOod.initial_read
#print axioms TapeOod.shape_bounds
#print axioms TapeOod.replay_prefix

#eval "All scheduled commitment and evaluation reads"
#print TapeSchedule.Ready
#print TapeSchedule.checked
#print TapeSchedule.OpeningLaw
#print TapeSchedule.route
#print TapeSchedule.kernel
#check TapeSchedule.fresh_ready
#check TapeSchedule.checked_eq
#check TapeSchedule.translated_law
#check TapeSchedule.route_reference
#check TapeSchedule.route_eq
#check TapeSchedule.replay
#check TapeSchedule.kernel_eq
#check TapeSchedule.kernel_laws
#check TapeSchedule.kernel_agreement
#check TapeSchedule.kernel_refines
#print axioms TapeSchedule.checked_eq
#print axioms TapeSchedule.route_eq
#print axioms TapeSchedule.replay
#print axioms TapeSchedule.kernel_agreement
#print axioms TapeSchedule.kernel_refines

#eval "Transcript layout and translated portable BLAKE3 output"
#print TapeSponge.Valid
#print TapeSponge.storage
#print TapeSponge.frame
#print TapeSponge.overwrite
#print TapeSponge.xof
#print TapeSponge.challenge
#print TapeSponge.put
#check TapeSponge.storage_length
#check TapeSponge.frame_exact
#check TapeSponge.frame_size
#check TapeSponge.absorb_valid
#check TapeSponge.limb_update
#check TapeSponge.xof_spec
#check TapeSponge.init_hash
#check TapeSponge.squeeze_exact
#check TapeSponge.rollover_exact
#check TapeSponge.put_exact
#check TapeSponge.after_opening
#print axioms TapeSponge.frame_exact
#print axioms TapeSponge.init_hash
#print axioms TapeSponge.squeeze_exact
#print axioms TapeSponge.put_exact
#print axioms TapeSponge.after_opening

#eval "Translated 192-byte buffer, portable XOF and opening callbacks"
#print TapeBuffer.Represents
#print TapeBuffer.image
#print TapeBuffer.Law
#print TapeBuffer.portable
#check TapeBuffer.write
#check TapeBuffer.reset
#check TapeBuffer.extract
#check TapeBuffer.observe
#check TapeBuffer.portable_law
#check TapeBuffer.squeeze_portable
#check TapeBuffer.observe_portable
#print TapeBufferReader.Reader
#print TapeBufferReader.encode
#print TapeBufferReader.adapter
#print TapeBufferReader.beginRead
#check TapeBufferReader.encode_exact
#check TapeBufferReader.read_aligned
#check TapeBufferReader.exact_read
#check TapeBufferReader.scheduled
#check TapeBufferReader.begin_exact
#check TapeBuffer.clone_exact
#check TapeBuffer.snapshot
#check TapeBuffer.last_slot
#print TapeBufferReader.nonceProbe
#check TapeBufferReader.nonce_slot
#print axioms TapeBufferReader.nonce_slot
#print axioms TapeBuffer.portable_law
#print axioms TapeBuffer.squeeze_portable
#print axioms TapeBuffer.observe_portable
#print axioms TapeBufferReader.exact_read
#print axioms TapeBufferReader.scheduled
#print axioms TapeBufferReader.begin_exact

#eval "Complete physical transcript with translated portable XOF and a Lean schedule"
#print PhysicalTape.State
#print PhysicalTape.view
#print PhysicalTape.Related
#print PhysicalTape.Sim
#print PhysicalTape.Clean
#print PhysicalTape.sample
#print PhysicalTape.block
#check PhysicalTape.sample_exact
#check PhysicalTape.value_exact
#check PhysicalTape.block_exact
#print PhysicalChecks.nonce
#check PhysicalChecks.nonce_exact
#check PhysicalChecks.positions_exact
#check PhysicalChecks.row_law
#check PhysicalChecks.sibling_law
#check PhysicalChecks.rows_exact
#check PhysicalRoute.query_clears
#check PhysicalRoute.positive_queries
#print PhysicalRoute.route
#check PhysicalRoute.route_exact
#check PhysicalKernel.divide_exact
#check PhysicalKernel.initialize_exact
#print PhysicalKernel.replay
#check PhysicalKernel.replay_exact
#print PhysicalKernel.kernel
#check PhysicalKernel.kernel_eq
#check PhysicalKernel.kernel_laws
#check PhysicalKernel.kernel_agreement
#check PhysicalKernel.kernel_refines
#print axioms PhysicalChecks.nonce_exact
#print axioms PhysicalRoute.route_exact
#print axioms PhysicalKernel.replay_exact
#print axioms PhysicalKernel.kernel_agreement
#print axioms PhysicalKernel.kernel_refines

#eval "Translated v5 signer geometry and the physical backend"
#print FlatProtocol.shape
#print RustGeometry.shape
#print ReaderGeometry.unpack
#print ReaderGeometry.expected
#check ReaderGeometry.ceil_log
#check ReaderGeometry.shift
#check ReaderGeometry.bounds
#check ReaderGeometry.shape_exact
#print GeometryKernel.replayMachine
#check GeometryKernel.replayMachine_eq
#check GeometryKernel.replayMachine_exact
#print axioms ReaderGeometry.shape_exact
#print axioms GeometryKernel.replayMachine_exact
#print GeometryKernel.kernel
#check GeometryKernel.kernel_eq
#check GeometryKernel.kernel_laws
#check GeometryKernel.kernel_agreement
#check GeometryKernel.kernel_refines
#print axioms GeometryKernel.kernel_agreement
#print axioms GeometryKernel.kernel_refines

#eval "Little-endian sampled indices and the physical query route"
#print RustGeometry.window
#print RustGeometry.position
#print PositionBits.field
#check PositionBits.bit
#check PositionBits.fits
#check PositionBits.truncate
#check PositionBits.split_low
#check PositionBits.first
#check PositionBits.second
#check PositionBits.third
#check PositionBits.append_prefix
#check PositionBits.draw_count
#print PositionBits.bounded
#print PositionBits.full
#check PositionBits.bounded_eq
#print ReaderPositions.expected
#check ReaderPositions.window
#check ReaderPositions.position
#print ReaderPositions.limbs
#check ReaderPositions.challenge
#check ReaderPositions.bytes_exact
#check PositionRoute.level_bounds
#check PositionRoute.draw_limit
#print PositionRoute.one
#print PositionRoute.positions
#check PositionRoute.one_eq
#check PositionRoute.read_eq
#check PositionRoute.positions_eq
#check PositionRoute.positions_exact
#check PositionRoute.query_eq
#check PositionRoute.query_exact
#check PositionRoute.post_eq
#check PositionRoute.phases_eq
#check PositionRoute.route_eq
#check PositionRoute.route_exact
#print axioms PositionBits.bounded_eq
#print axioms ReaderPositions.position
#print axioms ReaderPositions.bytes_exact
#print axioms PositionRoute.level_bounds
#print axioms PositionRoute.draw_limit
#print axioms PositionRoute.positions_eq
#print axioms PositionRoute.positions_exact
#print axioms PositionRoute.route_exact

#eval "Translated v5 WHIR level arithmetic and exact padded widths"
#print FlatProtocol.queries
#print FlatProtocol.levels
#print RustLevel.schedule
#print ReaderLevel.unpack
#print ReaderLevel.admissible
#print ReaderLevel.expected
#check ReaderLevel.schedule_exact
#check ReaderLevel.query_bounds
#check ReaderLevel.schedule_indexed
#check ReaderLevel.signer_bounds
#check ReaderLevel.schedule_signer
#print axioms ReaderLevel.schedule_exact
#print axioms ReaderLevel.query_bounds
#print axioms ReaderLevel.schedule_indexed
#print axioms ReaderLevel.schedule_signer
#check ReaderLevel.level_bounds
#print axioms ReaderLevel.level_bounds

#eval "Ordered schedules and padding for the entire query table"
#print LevelPlan.Entry
#print LevelPlan.Entry.view
#print LevelPlan.one
#print LevelPlan.build
#print LevelPlan.expected
#check LevelPlan.one_exact
#check LevelPlan.build_exact
#check LevelPlan.ordered
#check LevelPlan.indexed
#check LevelPlan.signer
#print axioms LevelPlan.one_exact
#print axioms LevelPlan.signer

#eval "Translated v5 transcript prelude and physical adapter"
#print RustIntro.Reader
#print RustIntro.run
#print IntroPlan.plan
#print IntroPlan.follow
#check IntroPlan.draw_eq
#check IntroPlan.rounds_eq
#check IntroPlan.run_eq
#check IntroPlan.follow_append
#check IntroPlan.run_error
#check IntroPlan.complete_counts
#print IntroRoute.one
#print IntroRoute.batch
#print IntroRoute.adapter
#check IntroRoute.one_eq
#check IntroRoute.batch_eq
#check IntroRoute.sample_eq
#check IntroRoute.values_eq
#check IntroRoute.draws_eq
#check IntroRoute.rounds_eq
#check IntroRoute.follow_eq
#check IntroRoute.invoke_eq
#print IntroRoute.Fits
#check IntroRoute.shape_fits
#check IntroRoute.body_eq
#print IntroRoute.guarded
#check IntroRoute.guarded_of_fits
#check IntroRoute.guarded_eq
#check IntroRoute.route_eq
#check IntroRoute.route_exact
#print axioms IntroPlan.run_eq
#print axioms IntroPlan.run_error
#print axioms IntroPlan.complete_counts
#print axioms IntroRoute.invoke_eq
#print axioms IntroRoute.guarded_eq
#print axioms IntroRoute.route_exact

#eval "One translated WHIR phase and the exact next root"
#print RustPhase.Reader
#print RustPhase.opening
#print RustPhase.run
#print PhasePlan.chain
#check PhasePlan.first_error
#print PhasePlan.opening
#check PhasePlan.opening_eq
#print PhasePlan.phase
#check PhasePlan.run_eq
#print PhasePlan.Matches
#check PhasePlan.of_unpack
#check PhasePlan.of_index
#check PhasePlan.indexed
#print PhaseRoute.checked
#print PhaseRoute.Laws
#check PhaseRoute.opening_exact
#print PhaseRoute.invoke
#print PhaseRoute.step
#check PhaseRoute.invoke_eq
#check PhaseRoute.continue_eq
#check PhaseRoute.physical_eq
#print PhaseAdapter.reply
#check PhaseAdapter.reply_eq
#check PhaseAdapter.padded
#print PhaseAdapter.adapter
#check PhaseAdapter.laws
#check PhaseAdapter.invoke_eq
#check PhaseAdapter.continue_eq
#check PhaseAdapter.continue_exact
#print axioms PhasePlan.run_eq
#print axioms PhasePlan.indexed
#print axioms PhaseRoute.invoke_eq
#print axioms PhaseRoute.continue_eq
#print axioms PhaseRoute.physical_eq
#print axioms PhaseAdapter.laws
#print axioms PhaseAdapter.continue_exact

#eval "Driver composition with translated geometry, prefix, levels and query positions"
#print Controller.phases
#check Controller.phases_eq
#check Controller.row
#print Controller.route
#check Controller.route_eq
#print Controller.replay
#check Controller.replay_eq
#check Controller.replay_exact
#print Controller.kernel
#check Controller.kernel_eq
#print CompositeKernel.kernel
#check CompositeKernel.kernel_eq
#check CompositeKernel.replay_eq
#check CompositeKernel.replay_exact
#check CompositeKernel.kernel_laws
#check CompositeKernel.kernel_agreement
#check CompositeKernel.kernel_refines
#print axioms Controller.phases_eq
#print axioms Controller.route_eq
#print axioms Controller.replay_exact
#print axioms CompositeKernel.replay_exact
#print axioms CompositeKernel.kernel_agreement
#print axioms CompositeKernel.kernel_refines

#eval "A parent claim from two admitted inputs with no external transcript"
#print Pair.Relay.replay
#print Pair.Relay.accepts
#print Pair.Relay.opening
#print Pair.Relay.bound
#check Pair.Relay.replay_exact
#check Pair.Relay.events
#check Pair.Relay.opened_iff
#check Pair.Relay.accepts_iff
#check Pair.Relay.unique
#check Pair.Relay.exact_events
#check Pair.Relay.materialize
#check Pair.Relay.bound_iff
#check Pair.Relay.child
#check Pair.Relay.normalized
#check Pair.Relay.claim
#check Pair.Relay.pinned
#check Pair.Relay.translated
#print axioms Pair.Relay.replay_exact
#print axioms Pair.Relay.exact_events
#print axioms Pair.Relay.child
#print axioms Pair.Relay.claim
#print axioms Pair.Relay.pinned
#print axioms Pair.Relay.translated
