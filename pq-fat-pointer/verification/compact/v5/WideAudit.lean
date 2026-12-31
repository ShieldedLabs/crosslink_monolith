import Lean
import WideChecks

open Lean

-- Inspect all definitions including generated and private helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let modules := ((← IO.FS.lines "modules.txt").toList.map String.toName)
  unless modules.contains `WideChecks do throwError "Incomplete audit list"
  -- Both names refer to import-only files in the split translation.
  let importOnly := [`RustWhirConfig.TypesExternal, `RustWhirLookup.Types, `RustCheckedVectors.Types, `Batch.Types]
  for mod in importOnly do
    unless modules.contains mod do throwError "Missing expected bridge {mod}"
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
    unless (count == 0) == importOnly.contains mod do
      throwError "Unexpected declaration count {count} in {mod}"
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

#eval "V5 native WHIR table, lookup body and configuration loop"
#print RustWhirLookup.core.intrinsics.assume
#print RustWhirLookup.whir.whir_queries
#print RustWhirConfig.whir.whir_queries
#print RustWhirConfig.whir.derive_config_loop
#print RustWhirConfig.whir.derive_config
#print ReaderWhirConfig.entry
#print ReaderWhirConfig.tracks
#print ReaderWhirConfig.agrees
#check ReaderWhirConfig.table
#check ReaderWhirConfig.lookup_value
#check ReaderWhirConfig.lookup
#check ReaderWhirConfig.ladder
#check ReaderWhirConfig.derive
#check ReaderWhirConfig.agrees.indexed
#check ReaderWhirConfig.derive_signer
#check ReaderWhirConfig.schedule_signer
#print axioms ReaderWhirConfig.table
#print axioms ReaderWhirConfig.lookup
#print axioms ReaderWhirConfig.ladder
#print axioms ReaderWhirConfig.derive_signer
#print axioms ReaderWhirConfig.schedule_signer

#eval "Translated v5 outer loop over the actual query-count slice"
#print RustOuter.Reader
#print RustOuter.run_loop
#print RustOuter.run
#print OuterPlan.indexed
#print OuterPlan.rest
#print OuterPlan.numbers
#check OuterPlan.cons
#check OuterPlan.schedule_error
#check OuterPlan.phase_error
#check OuterPlan.advance
#check OuterPlan.loop_eq
#check OuterPlan.run_eq
#print OuterRoute.adapter
#print OuterRoute.discardRoot
#print OuterRoute.invoke
#print OuterRoute.phases
#check OuterRoute.invoke_eq
#check OuterRoute.phases_eq
#check OuterRoute.phases_physical
#print axioms OuterPlan.run_eq
#print axioms OuterRoute.phases_eq
#print axioms OuterRoute.phases_physical

#eval "Translated loops over sampled positions"
#print RustGeometry.Sampler
#print RustGeometry.PositionError
#print RustGeometry.append_loop
#print RustGeometry.positions_loop
#print RustGeometry.positions
#print PositionLoop.scalar
#print PositionLoop.indices
#check PositionLoop.append_loop
#check PositionLoop.append
#print PositionLoop.observe
#print PositionLoop.play
#check PositionLoop.play_eq
#print PositionLoop.expected
#check PositionLoop.positions_eq
#check PositionLoop.play_size
#check PositionLoop.positions_size
#print PositionMachine.adapter
#print PositionMachine.boundary
#check PositionMachine.sample_eq
#check PositionMachine.limbs
#check PositionMachine.play_eq
#print PositionMachine.invoke
#check PositionMachine.invoke_eq
#check PositionMachine.invoke_exact
#check PositionMachine.storage
#print axioms PositionLoop.append_loop
#print axioms PositionLoop.positions_eq
#print axioms PositionLoop.positions_size
#print axioms PositionMachine.invoke_eq
#print axioms PositionMachine.invoke_exact

#eval "Retaining the exact proof suffix across both reader passes"
#print RustBinding.Replay
#print RustBinding.Tape
#print RustBinding.read
#print RustBinding.equations
#print Binding.Contracts
#print Binding.retained
#print Binding.decision
#check Binding.slice_eq
#check Binding.copied
#check Binding.read
#check Binding.same_input
#check Binding.laws
#check Binding.agreement
#check Binding.children
#print TwoPass.parse
#print TwoPass.solve
#print TwoPass.ops
#check TwoPass.contracts
#check TwoPass.kernel_laws
#check TwoPass.agreement
#check TwoPass.kernel_refines
#check TwoPass.children
#print axioms Binding.copied
#print axioms Binding.same_input
#print axioms Binding.laws
#print axioms Binding.children
#print axioms TwoPass.contracts
#print axioms TwoPass.children

#eval "Translated query table and outer loop with two full passes"
#print NativeSchedule.lookup
#print NativeSchedule.route
#print NativeSchedule.replay
#print NativeSchedule.reader
#print NativeSchedule.kernel
#check NativeSchedule.lookup_exact
#check NativeSchedule.route_eq
#check NativeSchedule.replay_eq
#check NativeSchedule.replay_exact
#check NativeSchedule.reader_eq
#check NativeSchedule.reader_laws
#check NativeSchedule.kernel_laws
#check NativeSchedule.kernel_agreement
#check NativeSchedule.kernel_refines
#check NativeSchedule.children
#print axioms NativeSchedule.lookup_exact
#print axioms NativeSchedule.replay_exact
#print axioms NativeSchedule.kernel_agreement
#print axioms NativeSchedule.kernel_refines
#print axioms NativeSchedule.children

#eval "Translated v5 public statement decoder"
#print RustDecode.Fields
#print RustDecode.block
#print RustDecode.bitmap_loop
#print RustDecode.statement
#print ReaderDecode.Matches
#print ReaderDecode.bitmapBytes
#print ReaderDecode.encode
#check ReaderDecode.from_le
#check ReaderDecode.block
#check ReaderDecode.bitmap
#check ReaderDecode.bitmap_selected
#check ReaderDecode.Matches.encode_eq
#check ReaderDecode.statement_encoded
#check ReaderDecode.statement_exact
#check ReaderDecode.rejected_iff
#check ReaderDecode.every_statement
#print axioms ReaderDecode.from_le
#print axioms ReaderDecode.bitmap_selected
#print axioms ReaderDecode.statement_encoded
#print axioms ReaderDecode.statement_exact
#print axioms ReaderDecode.rejected_iff
#print axioms ReaderDecode.every_statement

#eval "Projection from decoded machine fields to a typed statement"
#print TypedStatement.toStatement
#print TypedStatement.decode
#check TypedStatement.bitmap_size
#check TypedStatement.fields
#check TypedStatement.exact_fields
#check TypedStatement.decode_eq
#check TypedStatement.bitmap_agrees
#print axioms TypedStatement.exact_fields
#print axioms TypedStatement.decode_eq
#print axioms TypedStatement.bitmap_agrees

#eval "Translated v5 signer paths and independent signature-plan inputs"
#print RustPaths.Sink
#print RustPaths.read
#print RustPaths.read_loop
#print PathCount.marked
#check PathCount.selected
#check PathCount.count
#check PathCount.enumerate
#check PathCount.cardinality
#check PathWords.word
#check PathWords.key
#check PathWords.digest
#check PathWords.messages
#print PathReader.Path
#print PathReader.decode
#print PathReader.model
#print PathReader.Appends
#print PathReader.adapter
#check PathReader.appends
#check PathReader.loop
#print PathReader.reject
#check PathReader.accepts
#check PathReader.dispatch
#check PathReader.failure
#check PathReader.success
#check PathReader.read
#print PathReader.recover
#check PathReader.recover_decode
#print PathReader.inputs
#print PathReader.expected
#check PathReader.member
#check PathReader.ordered
#check PathReader.admitted
#print PathReader.readContext
#check PathReader.readContext_eq
#print PathReader.plan
#check PathReader.plans
#print axioms PathReader.failure
#print axioms PathReader.read
#print axioms PathReader.admitted
#print axioms PathReader.plans
#eval "Concrete Vec<Path> sink, exact typed order, capacity and parser composition"
#print RustPaths.Path
#print RustPaths.alloc.vec.VecPath.Insts.Rust_pathsSink.push_path
#print RustPaths.read_vec
#print PathReader.AppendsBelow
#check PathReader.loop_bounded
#print PathVector.project
#print PathVector.view
#check PathVector.project_injective
#check PathVector.view_injective
#check PathVector.push
#check PathVector.appends
#check PathVector.read
#check PathVector.agreement
#check PathVector.admitted
#print PathVector.readContext
#check PathVector.same
#check PathVector.readContext_eq
#check PathVector.plans
#print axioms PathVector.read
#print axioms PathVector.same
#print axioms PathVector.plans

#eval "Use decoded keys and hints to evaluate the signature link equations"
#print PathLink.fromPairs
#check PathLink.ranked
#check PathLink.fromPairs_eq
#print PathLink.tables
#check PathLink.links
#check PathLink.link_eq
#print PathLink.check
#check PathLink.check_eq
#print TwoPass.input
#check TwoPass.parse_eq
#print axioms PathLink.fromPairs_eq
#print axioms PathLink.link_eq
#print axioms PathLink.check_eq
#print axioms TwoPass.parse_eq

-- Native scalar, nonce, XOF and cached challenge callbacks.
#print RustNonce.proof_hash.Transcript
#print RustNonce.core.ops.function.FnOnce
#print RustNonce.ClosureResult
#print RustNonce.core.option.Option.unwrap_or_else
#print RustNonce.core.option.Option.map_or
#print RustNonce.core.num.U64.checked_shl
#print RustNonce.compact.tape_scalar
#print RustNonce.proof_hash.Transcript.absorb
#print RustNonce.proof_hash.Transcript.squeeze
#print RustNonce.transcript.Sponge.sample
#print RustNonce.transcript.Sponge.absorb_nonce
#print RustNonce.transcript.Transcript.next
#print RustNonce.transcript.Transcript.next_scalar
#print RustNonce.transcript.Transcript.grind_check
#print ReaderNonce.decision
#print ReaderNonce.GrindExit
#print ReaderNonce.Window
#print ReaderNonce.physical
#print ReaderNonce.nonceView
#check ReaderNonce.mixed_exact
#check ReaderNonce.mask_exact
#check ReaderNonce.passes17
#check ReaderNonce.checked_full
#check ReaderNonce.unchecked
#check ReaderNonce.grind_zero
#check ReaderNonce.grind_short
#check ReaderNonce.grind_high
#check ReaderNonce.grind_low
#check ReaderNonce.grind_exact
#check ReaderNonce.sample_cached
#check ReaderNonce.sample_fresh
#check ReaderNonce.checked17_reference
#check ReaderNonce.sample_reference
#check ReaderNonce.value_reference
#check ReaderNonce.checked17_window
#check ReaderNonce.sample_window
#check ReaderNonce.value_window
#check ReaderNonce.resume
#print axioms ReaderNonce.grind_exact
#print axioms ReaderNonce.checked17_window
#print axioms ReaderNonce.sample_window
#print axioms ReaderNonce.value_window
#print axioms ReaderNonce.resume

#eval "Native transcript construction, digest reads and both cursors"
-- Native transcript construction, digest handling, back reads and exhaustion.
#print RustNonce.alloc.vec.Vec.Insts.CoreDefaultDefault.default
#print RustNonce.Array.Insts.CoreIterTraitsCollectIntoIteratorTIntoIter.into_iter
#print RustNonce.core.array.iter.IntoIter.Insts.CoreIterTraitsIteratorIterator.next
#print RustNonce.proof_hash.Transcript.new
#print RustNonce.transcript.Sponge.new
#print RustNonce.transcript.Transcript.new
#print RustNonce.transcript.Transcript.next_digest_loop
#print RustNonce.transcript.Transcript.next_digest
#print RustNonce.transcript.Transcript.back
#print RustNonce.transcript.Transcript.sibling
#print RustNonce.transcript.Transcript.finish
#print ReaderTranscript.Started
#print ReaderTranscript.Bounded
#print ReaderTranscript.TwoFree
#print ReaderTranscript.DigestExit
#print ReaderTranscript.BackExit
#print ReaderTranscript.BackBudget
#print ReaderTranscript.BackWindow
#check ReaderTranscript.start
#check ReaderTranscript.initial_window
#check ReaderTranscript.counters
#check ReaderTranscript.digest_short
#check ReaderTranscript.digest_full
#check ReaderTranscript.digest_window
#check ReaderTranscript.back_exact
#check ReaderTranscript.sibling_exact
#check ReaderTranscript.back_window
#check ReaderTranscript.sibling_window
#check ReaderTranscript.finish
#check ReaderTranscript.finish_window
#print axioms ReaderTranscript.initial_window
#print axioms ReaderTranscript.digest_window
#print axioms ReaderTranscript.back_window
#print axioms ReaderTranscript.sibling_window
#print axioms ReaderTranscript.finish_window

#eval "Native bulk reads and exact truncation behavior"
-- The bounded native loop delegates every element to next_scalar.
#print RustNonce.transcript.Transcript.next_scalars
#print RustNonce.transcript.Transcript.next_scalars_loop
#print ReaderTranscript.repeatRead
#print ReaderTranscript.listResult
#print ReaderTranscript.eraseVec
#print ReaderTranscript.LogBound
#print ReaderTranscript.Logged
#print ReaderTranscript.BatchExit
#check ReaderTranscript.loop_repeat
#check ReaderTranscript.scalars_repeat
#check ReaderTranscript.Started.logBound
#check ReaderTranscript.scalars_window
#check ReaderTranscript.scalars_fit
#print axioms ReaderTranscript.scalars_repeat
#print axioms ReaderTranscript.scalars_window
#print axioms ReaderTranscript.scalars_fit

#eval "Sparse Merkle pairing and query occurrence order"
#print MerkleFrontier.scan
#print MerkleFrontier.indexed
#check MerkleFrontier.indexed_scan
#check MerkleFrontier.indexed_exact
#print MerkleFrontier.orderPair
#print MerkleFrontier.entries
#check MerkleFrontier.entries_order
#print MerkleFrontier.fill
#print MerkleFrontier.stream
#check MerkleFrontier.reference_eq
#check MerkleFrontier.layer_eq
#check MerkleFrontier.layer_exact
#print MerkleFrontier.positions
#print MerkleFrontier.Frontier
#check MerkleFrontier.positions_strict
#check MerkleFrontier.parent_mem
#check MerkleFrontier.parent_strict
#check MerkleFrontier.selected
#check MerkleFrontier.next
#check MerkleFrontier.root_guard
#check MerkleFrontier.padded_exact
#check MerkleFrontier.restore
#check MerkleFrontier.restore_pick
#check MerkleFrontier.stored
#check MerkleFrontier.climb_eq
#print axioms MerkleFrontier.layer_exact
#print axioms MerkleFrontier.restore_pick
#print axioms MerkleFrontier.climb_eq
#print MerkleFrontier.fetch
#print MerkleFrontier.opening
#check MerkleFrontier.opening_eq
#check MerkleFrontier.opening_exact

#eval "Stored Merkle path reconstruction and checked opening"
#print MerkleFrontier.Path
#print MerkleFrontier.paths
#print MerkleFrontier.siblings
#check MerkleFrontier.order
#check MerkleFrontier.path_at
#check MerkleFrontier.images
#print MerkleFrontier.Fills
#print MerkleFrontier.History
#check MerkleFrontier.covered
#check MerkleFrontier.saved
#check MerkleFrontier.recombine
#print MerkleFrontier.climb
#check MerkleFrontier.authentic
#print MerkleFrontier.visit
#check MerkleFrontier.projection_exact
#check MerkleFrontier.accepted_continue
#print MerkleFrontier.readPaths
#print MerkleFrontier.answer
#print MerkleFrontier.event
#check MerkleFrontier.recovered
#check MerkleFrontier.leafHashes
#print MerkleFrontier.logged
#check MerkleFrontier.logged_exact
#print MerkleFrontier.ValidPaths
#check MerkleFrontier.observed
#check MerkleFrontier.sampled
#check MerkleFrontier.sampled_open
#print MerkleFrontier.phases
#check MerkleFrontier.route_eq
#check MerkleFrontier.route_exact
#print axioms MerkleFrontier.observed
#print axioms MerkleFrontier.logged_exact
#print axioms MerkleFrontier.route_exact

#eval "Merkle opening vector and element sizes"
#print MerkleFrontier.SizedTrace
#check MerkleFrontier.visit_sizes
#check MerkleFrontier.leaf_bound
#check MerkleFrontier.sibling_width
#print MerkleFrontier.Material
#print MerkleFrontier.Representable
#check MerkleFrontier.representable
#check MerkleFrontier.sampled_paths
#print axioms MerkleFrontier.representable
#print axioms MerkleFrontier.sampled_paths

#eval "Exact equality and representation of the optimized Read vectors"
#print RustNonce.merkle.MerklePath
#print RustNonce.transcript.Read
#print RustNonce.transcript.Read.Insts.CoreCmpPartialEqRead.eq
#print RustNonce.merkle.MerklePath.Insts.CoreCmpPartialEqMerklePath.eq
#print ReadStore.Exact
#check ReadStore.vectors
#check ReadStore.limbs
#check ReadStore.scalars
#check ReadStore.hashes
#check ReadStore.paths
#check ReadStore.records
#print ReadStore.Contents
#print ReadStore.path
#print ReadStore.opening
#print ReadStore.view
#check ReadStore.scalar_inj
#check ReadStore.path_inj
#check ReadStore.opening_inj
#check ReadStore.view_inj
#check ReadStore.comparison
#print axioms ReadStore.comparison

#eval "Recovering stored observations from the suffix and successful walk"
#print ReadStore.wordsOf
#print ReadStore.consumed
#print ReadStore.width
#print ReadStore.extract
#print ReadStore.saved
#print ReadStore.capture
#print ReadStore.metadata
#check ReadStore.saved_order
#check ReadStore.observed
#print axioms ReadStore.observed

#eval "Combining the two passes given the remaining native callback obligations"
#print ReadStore.represents
#check ReadStore.unique
#check ReadStore.consistent
#print ReadStore.Passes
#print ReadStore.ops
#print ReadStore.Corresponds
#check ReadStore.contracts
#check ReadStore.agreement
#check ReadStore.bound
#check ReadStore.children
#print axioms ReadStore.bound
#print axioms ReadStore.children

#eval "The observed scalar log after each successful front read"
#print ReadStore.Tracks
#print ReadStore.Reserve
#check ReadStore.Reserve.log
#check ReadStore.Reserve.two
#check ReadStore.init
#check ReadStore.digest_log
#check ReadStore.batch_log
#check ReadStore.sample_log
#check ReadStore.nonce_log
#print axioms ReadStore.init
#print axioms ReadStore.digest_log
#print axioms ReadStore.batch_log
#print axioms ReadStore.sample_log
#print axioms ReadStore.nonce_log

#eval "Native Merkle level and physical sibling reads"
#print RustNonce.transcript.Transcript.merkle_level
#print RustNonce.transcript.Transcript.merkle_level_loop
#print ReaderMerkle.node
#print ReaderMerkle.replay
#check ReaderMerkle.advanced
#check ReaderMerkle.loop_scan
#check ReaderMerkle.level_scan
#print ReaderMerkle.needed
#print ReaderMerkle.Budget
#print ReaderMerkle.Progress
#print ReaderMerkle.Exit
#check ReaderMerkle.level_window
#check ReaderMerkle.level_single_slice
#print ReaderMerkle.reducePairs
#check ReaderMerkle.reduced
#check ReaderMerkle.parent_model
#print ReaderMerkle.ParentExit
#check ReaderMerkle.parents
#check ReaderMerkle.digest_accounting
#check ReaderMerkle.budget_max
#check ReaderMerkle.supported_parents
#print axioms ReaderMerkle.level_scan
#print axioms ReaderMerkle.level_single_slice
#print axioms ReaderMerkle.supported_parents
#print ReaderMerkle.Kept
#print ReaderMerkle.Pulled
#check ReaderMerkle.level_pull
#print axioms ReaderMerkle.level_pull

#check ReadStore.capture_level
#print axioms ReadStore.capture_level
-- Native bulk challenge acquisition, including a pending grind output.
#print RustNonce.transcript.Transcript.samples
#print RustNonce.transcript.Transcript.samples_loop
#print ReaderTranscript.sampleCalls
#print ReaderTranscript.sampleList
#print ReaderTranscript.SampleFrame
#print ReaderTranscript.Samples
#check ReaderTranscript.samples_repeat
#check ReaderTranscript.samples_zero
#check ReaderTranscript.samples_window
#print axioms ReaderTranscript.samples_repeat
#print axioms ReaderTranscript.samples_zero
#print axioms ReaderTranscript.samples_window

#eval "Concrete front reads with the native state"
#print FrontReader.State
#print FrontReader.Kept
#check FrontReader.start
#check FrontReader.sample
#check FrontReader.root
#check FrontReader.value
#print axioms FrontReader.start
#print axioms FrontReader.sample
#print axioms FrontReader.root
#print axioms FrontReader.value

#eval "The complete commitment opening with the native transcript methods"
#print FrontReader.openingReader
#check FrontReader.draw_loop
#print FrontReader.Exit
#check FrontReader.read
#check FrontReader.Exit.exact
#print FrontReader.first
#check FrontReader.first_exact
#print axioms FrontReader.read
#print axioms FrontReader.Exit.exact
#print axioms FrontReader.first_exact

#eval "Native Merkle leaf rows, padding and suffix budget"
#print RustNonce.transcript.Transcript.merkle_words
#print RustNonce.transcript.Transcript.merkle_words_loop
#print RustNonce.transcript.Transcript.merkle_leaves
#print RustNonce.transcript.Transcript.merkle_leaves_loop
#print LeafSchedule.consumed
#check LeafSchedule.limit
#check LeafSchedule.advance
#check LeafSchedule.complete
#check LeafSchedule.truncated
#print ReaderLeaves.values
#check ReaderLeaves.words
#check ReaderLeaves.zeros
#check ReaderLeaves.row
#print ReaderLeaves.keys
#print ReaderLeaves.table
#print ReaderLeaves.decoded
#print ReaderLeaves.pull
#print ReaderLeaves.Collected
#check ReaderLeaves.loop
#check ReaderLeaves.leaves
#print ReaderLeaves.wire
#print ReaderLeaves.imageOf
#print ReaderLeaves.padRow
#check ReaderLeaves.wire_exact
#check ReaderLeaves.responses
#print ReaderLeaves.Exit
#check ReaderLeaves.images
#check ReaderLeaves.supported
#print axioms ReaderLeaves.words
#print axioms ReaderLeaves.leaves
#print axioms ReaderLeaves.supported

#check ReadStore.capture_leaves
#print axioms ReadStore.capture_leaves

#eval "Native reconstruction and commitment comparison"
#check ReaderPaths.supported
#print axioms ReaderPaths.supported
#check RootDecision.digest_eq
#check RootDecision.compare_bytes
#check RootDecision.compare_frontier
#check RootDecision.checked_history
#print axioms RootDecision.digest_eq
#print axioms RootDecision.compare_bytes
#print axioms RootDecision.checked_history

#eval "Native traversal and exact sibling consumption"
#check ReaderMerkle.native_parents
#check ReaderMerkle.native_climb
#print axioms ReaderMerkle.native_parents
#print axioms ReaderMerkle.native_climb

#eval "Native first-pass controllers and malformed suffix handling"
-- V5 first-pass control, including the exact native one-slice reader.
#print FrontReader.Law
#check FrontReader.body_exact
#check FrontReader.prelude_exact
#check FrontReader.nonce
#print ReadStore.Paths
#print ReadStore.Move
#check ReadStore.Move.keep
#check ReadStore.Paths.done
#check ReadStore.prelude_paths
#print NativePositions.adapter
#print NativePositions.Exact
#check NativePositions.sample_words
#check NativePositions.signers
#check NativePositions.invalid_depth
#check NativePositions.zero
#check ReadStore.opening_queries
#check ReadStore.opening_call
#check ReadStore.nonce_rejection
#check ReadStore.final_draw
#print NativeHandoff.Hooks
#print NativeHandoff.reader
#print NativeHandoff.Before
#print NativeHandoff.Handoff
#check NativeHandoff.native
#check NativeHandoff.signers
#check NativeHandoff.Before.paths
-- Delayed failure on a truncated back read is permitted only with
-- a strict deficit, which must survive every subsequent native success.
#print NativePhase.At
#print NativePhase.Exit
#print NativePhase.Check
#print NativePhase.OpenRows
#check NativePhase.Check.seq
#check NativePhase.opening
#check NativePhase.run
#print NativeOuter.adapter
#print NativeOuter.Authenticates
#check NativeOuter.indexed
#check NativeOuter.run
#check NativeOuter.signers
#print NativeWalk.header
#print NativeWalk.checked
#print NativeWalk.finish
#print NativeWalk.first
#check NativeWalk.capacity
#check NativeWalk.limit
#check NativeWalk.finish_exact
#check NativeWalk.checked_exact
#check NativeWalk.first_exact
#check NativeWalk.first_corresponds
#print axioms NativePositions.signers
#print axioms NativePositions.invalid_depth
#print axioms NativePositions.zero
#print axioms NativeHandoff.native
#print axioms NativeHandoff.signers
#print axioms NativePhase.Check.seq
#print axioms NativePhase.run
#print axioms NativeOuter.signers
#print axioms NativeWalk.finish_exact
#print axioms NativeWalk.first_corresponds
-- Ordinary and crossing back reads, with no assumption of honest bytes.
#print NativeBack.Frame
#check NativeBack.Frame.state
#check NativeBack.aligned
#check NativeBack.crossed
#check NativeBack.short_rejected
#print axioms NativeBack.aligned
#print axioms NativeBack.crossed
#print axioms NativeBack.short_rejected

#eval "Native first pass with portable hash calls"
#check TapeSponge.v5_iv
#check ReaderMerkle.parent_wire
#check ReaderLeaves.native_leaf
#check ReaderOpening.first_checked
#print axioms TapeSponge.v5_iv
#print axioms ReaderMerkle.parent_wire
#print axioms ReaderLeaves.native_leaf
#print axioms ReaderOpening.first_checked
-- Checked standalone WHIR equation path. Controller dispatch is universal.
-- The arithmetic theorem lists the remaining callback and tape boundaries.
#print RustChecked.checked.Reader
#print WhirDispatch.plan
#check WhirDispatch.signers
#check WhirDimensions.dimensions
#check WhirDimensions.step
#print WhirArithmetic.Field
#check WhirArithmetic.Field.native
#check WhirArithmetic.update
#print WhirArithmetic.Tracks
#check WhirArithmetic.append_pair
#print WhirArithmetic.Lookup
#check WhirArithmetic.terminal_weight
#check WhirReads.start
#check WhirReads.Query.reads
#check WhirReads.next
#check WhirReads.last
#print WhirHost.Image
#print WhirHost.Prefix
#print WhirHost.At
#print WhirHost.Tape
#print WhirHost.Reads
#print WhirHost.Batching
#print WhirHost.Equations
#print RustCheckedRows.checked_rows.Row
#print WhirPowers.series
#check WhirPowers.powers
#check WhirPowers.batch
#print WhirBatch.Cell
#print WhirBatch.Opened
#print WhirBatch.RowLaw
#print WhirBatch.native
#print WhirBatch.shapeImage
#check WhirBatch.from_rows
#check WhirHost.begin_level
#check WhirHost.advance_one
#check WhirHost.close_exact
#print WhirHost.Agrees
#check WhirHost.equations
#check WhirHost.Agrees.stored
#check WhirHost.signers
#check WhirHost.start
#check WhirHost.checked_suffix

#eval "Extracted v5 first-pass caller and successful tape copy"
#print RustWalk.v5.iv
#print RustWalk.v5.Solver.Insts.Rust_walkV5BindingReplayRead.walk
#print RustWalk.v5.Native.Insts.Rust_walkKernelTapeRead.read
#print RustWalk.typed.outer.run
#check NativeCaller.walk_eq
#check NativeCaller.walk_checked
#check NativeCaller.read_exact
#check NativeCaller.admitted
#check NativeCaller.binding_eq
#check NativeCaller.remaining
#print axioms NativeCaller.walk_eq
#print axioms NativeCaller.walk_checked
#print axioms NativeCaller.read_exact
#print axioms NativeCaller.admitted
#print axioms NativeCaller.binding_eq
#print axioms NativeCaller.remaining
-- Full checked standalone row fold, including width and order.
#print WhirFold.packed
#print WhirFold.adjacent
#check WhirFold.mle_spec
#check WhirFold.contract
#check WhirFold.pairs
#check WhirFold.lanes
#check WhirFold.folded
#check WhirFold.ordered
#print WhirFold.adapter
#check WhirFold.row
#check WhirFold.signers
#eval "First-pass Rust adapters and the OOD restoration functions"
#print RustAdapters.OodReader
#print RustAdapters.oodReader
#print RustAdapters.read_ood
#print NativeAdapters.restored
#print NativeAdapters.restoredDraw
#check NativeAdapters.root_back
#check NativeAdapters.draw_back
#check NativeAdapters.value_back
#check NativeAdapters.opening_reader
#check NativeAdapters.ood_read
#check NativeAdapters.intro_reader
#check NativeAdapters.sampler_eq
#check NativeAdapters.positions
#check NativeAdapters.phase_reader
#check NativeAdapters.outer_reader
#print axioms NativeAdapters.root_back
#print axioms NativeAdapters.draw_back
#print axioms NativeAdapters.value_back
#print axioms NativeAdapters.ood_read
#print axioms NativeAdapters.intro_reader
#print axioms NativeAdapters.phase_reader
#print axioms NativeAdapters.outer_reader
-- Structural correspondence of the complete pass to the equation suffix.
#print WhirTape.Delta
#check WhirTape.rounds_two
#check WhirTape.parse_draws
#check WhirTape.parse_values
#check WhirTape.parse_layer
#check WhirTape.clean_body
#check WhirTape.picked
#check WhirTape.answered
#print WhirTape.Observed
#print WhirTape.Authorized
#check WhirTape.capture
#check WhirTape.Capture.events
#check WhirTape.advance
#check WhirTape.close
#check WhirTape.suffix
#print WhirTape.Starts
#check WhirTape.split
#print WhirTape.Plan
#print WhirTape.Observes
#check WhirTape.first
#check WhirTape.reject_iff
#print WhirTape.image
#check WhirTape.checked
-- Complete checked v5 final-row decision and pure host equations.
#check WhirFold.reduce
#check WhirFold.eval_size
#check WhirFold.eval_ok
#check WhirFold.inverse
#check WhirFold.root_at
#check WhirFold.norms
#check WhirFold.factor_order
#check WhirFold.table_index
#check WhirFold.doubled
#check WhirFold.monomials
#check WhirFold.expected_spec
#check WhirFold.expected
#check WhirFold.mismatch
#check WhirFold.check
#print WhirHost.Glue
#print WhirFold.driver
#check WhirFold.equations

#eval "Decoded statement, v5 context and concrete native constructor"
#print RustInstance.v5.decode_statement
#print RustInstance.statement.Context.check
#print RustInstance.statement.derive
#print RustInstance.v5.instance
#print NativeInstance.Matches
#check NativeInstance.dimensions
#check NativeInstance.decode_fields
#check NativeInstance.decode_eq
#check NativeInstance.decode_encoded
#check NativeInstance.top_clear
#check NativeInstance.context
#check NativeInstance.le16
#check NativeInstance.le32
#check NativeInstance.identity
#check NativeInstance.words_key
#check NativeInstance.bitmap_loop
#check NativeInstance.encode
#check NativeInstance.paths
#check NativeInstance.wire
#check NativeInstance.key
#check NativeInstance.admitted
#check NativeInstance.unique
#check NativeInstance.exact_ctx
#check NativeInstance.build
#print axioms NativeInstance.dimensions
#print axioms NativeInstance.decode_fields
#print axioms NativeInstance.decode_eq
#print axioms NativeInstance.decode_encoded
#print axioms NativeInstance.top_clear
#print axioms NativeInstance.context
#print axioms NativeInstance.le16
#print axioms NativeInstance.le32
#print axioms NativeInstance.identity
#print axioms NativeInstance.words_key
#print axioms NativeInstance.bitmap_loop
#print axioms NativeInstance.encode
#print axioms NativeInstance.paths
#print axioms NativeInstance.wire
#print axioms NativeInstance.key
#print axioms NativeInstance.admitted
#print axioms NativeInstance.unique
#print axioms NativeInstance.exact_ctx
#print axioms NativeInstance.build

#eval "Native solver and equation call with one open reduction callback"
#print RustEquations.SecondPass
#print RustEquations.v5.Solver.Insts.Rust_equationsV5BindingReplayReadStatementInstance.solve
#print RustEquations.v5.Native.Insts.Rust_equationsKernelTapeRead.equations
#print NativeEquations.ops
#print NativeEquations.SecondLaw
#check NativeEquations.solve_eq
#check NativeEquations.equations_eq
#check NativeEquations.read_eq
#check NativeEquations.read_exact
#check NativeEquations.contracts
#check NativeEquations.laws
#check NativeEquations.agreement
#print axioms NativeEquations.solve_eq
#print axioms NativeEquations.equations_eq
#print axioms NativeEquations.read_eq
#print axioms NativeEquations.read_exact
#print axioms NativeEquations.contracts
#print axioms NativeEquations.laws
#print axioms NativeEquations.agreement

#check Compact.Portable.NativeCaller.read_none_iff
#check Compact.Portable.NativeCaller.read_some_iff

#eval "Public v5 verification and expected-context entry points"
#print RustEntry.v5.PARAMETERS
#print RustEntry.v5.verify
#print RustEntry.v5.verify_for
#print RustEntry.toRoster
#check NativeEntry.parameters
#check NativeEntry.fixed
#check NativeEntry.methods
#check NativeEntry.verify_eq
#check NativeEntry.verify_for_eq
#check NativeEntry.reject_lengths
#check NativeEntry.gate
#check NativeEntry.pinned
#check NativeEntry.contextual_iff
#check NativeEntry.reject_for_lengths
#check NativeEntry.standalone
#check NativeEntry.accepts
#check NativeEntry.delivered
#print axioms NativeEntry.parameters
#print axioms NativeEntry.fixed
#print axioms NativeEntry.methods
#print axioms NativeEntry.verify_eq
#print axioms NativeEntry.verify_for_eq
#print axioms NativeEntry.reject_lengths
#print axioms NativeEntry.gate
#print axioms NativeEntry.pinned
#print axioms NativeEntry.contextual_iff
#print axioms NativeEntry.reject_for_lengths
#print axioms NativeEntry.standalone
#print axioms NativeEntry.accepts
#print axioms NativeEntry.delivered

#eval "Projected v5 equation pass and checked opening interface"
#print RustExit.Opening
#print RustExit.Callbacks
#print RustExit.v5.read_equations
#print NativeReduce.reduce
#print NativeReached.Law
#print NativeExit.Applies
#print NativeExit.Opening
#print NativeExit.Reduction
#print NativeExit.Reduce
#print NativeExit.Suffix
#check NativeReduce.factor
#check NativeReduce.from_instance
#check NativeReduce.events
#check NativeReduce.result
#print axioms NativeReduce.factor
#print axioms NativeReduce.from_instance
#print axioms NativeReduce.events
#print axioms NativeReduce.result
#check NativeReached.of_total
#check NativeReached.contracts
#check NativeReached.laws
#check NativeReached.standalone
#check NativeReached.accepts
#check NativeReached.delivered
#print axioms NativeReached.of_total
#print axioms NativeReached.contracts
#print axioms NativeReached.laws
#print axioms NativeReached.standalone
#print axioms NativeReached.accepts
#print axioms NativeReached.delivered
#check NativeExit.roundtrip
#check NativeExit.iv
#check NativeExit.entry
#check NativeExit.finish_exact
#check NativeExit.reject
#check NativeExit.complete
#check NativeExit.ordinary
#check NativeExit.reached
#print axioms NativeExit.roundtrip
#print axioms NativeExit.iv
#print axioms NativeExit.entry
#print axioms NativeExit.finish_exact
#print axioms NativeExit.reject
#print axioms NativeExit.complete
#print axioms NativeExit.ordinary
#print axioms NativeExit.reached


-- Exact second-pass cursor and native front callbacks on the checked stream.
#print WhirFlow.Step
#print WhirFlow.Flow
#check WhirFlow.Flow.events
#print WhirFlow.Active
#print WhirFlow.Input
#print WhirFlow.Progress
#check WhirFlow.Progress.seen
#check WhirFlow.Progress.room
#check WhirFlow.travelPositions
#check WhirFlow.travelVisit
#print WhirFlow.Bound
#check WhirFlow.distinct
#check WhirTape.anchored
#check WhirTape.trace
#check WhirTape.completed
#print WhirFlow.Prepared
#check WhirFlow.first
#check WhirFlow.initial
#check WhirFlow.Prepared.ready
#check WhirFlow.Progress.finish
#check WhirFlow.agreement
#check WhirFlow.digest
#check WhirFlow.value
#check WhirFlow.sample
#check WhirFlow.nonce
#check WhirFlow.sequence
#check WhirFlow.layers
#check WhirFlow.vector_agreement
#check WhirFlow.samples
#check WhirFlow.scalars


-- WHIR response rows and identical challenge order for the adapter.
#check WhirFlow.cells
#check WhirFlow.deliver
#check WhirFlow.merkle
#print WhirFlow.chunks
#check WhirFlow.responds
#check WhirFlow.Flow.challenges
#check WhirFlow.positions
#print WhirFlow.quadratic
#check WhirFlow.quadratic_ok
#print WhirFlow.one
#print WhirFlow.repeated
#check WhirFlow.repeated_ok
#print WhirFlow.Session
#print WhirFlow.image
#print WhirFlow.reply
#print WhirFlow.loop
#print WhirFlow.extend
#print WhirFlow.read
#print WhirFlow.driver
#check WhirFlow.sumcheck
#check WhirFlow.extend_ok
#check WhirFlow.reads
#print WhirFlow.finish
#print WhirFlow.suffix
#print WhirFlow.Decision
#check WhirFlow.agreed_finish
#check WhirFlow.checked


-- Stored claim offsets, actual query weights and final basis rotation.
#print WhirGlue.word
#check WhirGlue.word_product
#check WhirGlue.product_base
#check WhirGlue.product_eq
#check WhirGlue.advance_eq
#print WhirGlue.inverse
#check WhirGlue.inverse_eq
#print WhirGlue.triangular
#check WhirGlue.host_start
#check WhirGlue.interpreted
#print WhirGlue.coordinates
#check WhirGlue.domain
#print WhirGlue.factors
#check WhirGlue.atColumn_eq
#print WhirGlue.induced
#check WhirGlue.induced_eq
#print WhirGlue.Body
#print WhirGlue.Claim
#print WhirGlue.Claim.valid
#print WhirGlue.Claim.evaluate
#print WhirGlue.kept
#print WhirGlue.lookup
#check WhirGlue.lookup_ok
#check WhirGlue.append_ok
#check WhirGlue.pushOOD
#check WhirGlue.pushQueries
#print WhirGlue.Applies
#print WhirGlue.rotate
#check WhirGlue.rotation
#check WhirGlue.initial_ok
#check WhirGlue.full_ok
#print WhirGlue.driver
#check WhirGlue.driver_eq
#check WhirGlue.glue
#check WhirGlue.execute
#check WhirGlue.checked


#eval "Projected standalone WHIR branch, second-pass suffix and exported entry"
#print RustDispatch.whir.verify_whir
#print RustDispatch.whir.walk_whir
#print RustDispatch.whir.checked.run
#print RustDispatch.typed.derive_config
#print NativeExit.verifyWhir
#print NativeExit.callbacks
#print NativeExit.start
#check NativeExit.recorded_cost
#check NativeExit.prefix_bytes
#check NativeExit.active
#check NativeExit.prepare
#check NativeExit.config
#check NativeExit.enter
#check NativeExit.dispatch
#check NativeExit.suffix
#check NativeExit.law
#check NativeExit.standalone
#check NativeExit.accepts
#check NativeExit.delivered
#print axioms NativeExit.recorded_cost
#print axioms NativeExit.prefix_bytes
#print axioms NativeExit.active
#print axioms NativeExit.prepare
#print axioms NativeExit.config
#print axioms NativeExit.enter
#print axioms NativeExit.dispatch
#print axioms NativeExit.suffix
#print axioms NativeExit.law
#print axioms NativeExit.standalone
#print axioms NativeExit.accepts
#print axioms NativeExit.delivered


#eval "Initial native digest, OOD and checked front continuation"
#print NativeInitial.Segment
#print NativeInitial.Live
#print NativeInitial.Pending
#print NativeInitial.Observed
#print NativeInitial.remaining
#check NativeInitial.Segment.follow
#check NativeInitial.draws
#check NativeInitial.values
#check NativeInitial.rounds
#check NativeInitial.body
#check NativeInitial.Live.move
#check NativeInitial.Pending.done
#check NativeInitial.Pending.digest
#check NativeInitial.Pending.value
#check NativeInitial.Pending.sample
#check NativeInitial.Pending.samples
#check NativeInitial.Pending.scalars
#check NativeInitial.Pending.drawn
#check NativeInitial.Pending.values
#check NativeInitial.start
#check NativeInitial.segment
#check NativeInitial.Observed.pending
#check NativeInitial.read
#check NativeInitial.draw_events
#check NativeInitial.Observed.pull
#check NativeInitial.Observed.reduce
#check NativeInitial.Observed.finish
#print axioms NativeInitial.Segment.follow
#print axioms NativeInitial.draws
#print axioms NativeInitial.values
#print axioms NativeInitial.rounds
#print axioms NativeInitial.body
#print axioms NativeInitial.Live.move
#print axioms NativeInitial.Pending.done
#print axioms NativeInitial.Pending.digest
#print axioms NativeInitial.Pending.value
#print axioms NativeInitial.Pending.sample
#print axioms NativeInitial.Pending.samples
#print axioms NativeInitial.Pending.scalars
#print axioms NativeInitial.Pending.drawn
#print axioms NativeInitial.Pending.values
#print axioms NativeInitial.start
#print axioms NativeInitial.segment
#print axioms NativeInitial.Observed.pending
#print axioms NativeInitial.read
#print axioms NativeInitial.draw_events
#print axioms NativeInitial.Observed.pull
#print axioms NativeInitial.Observed.reduce
#print axioms NativeInitial.Observed.finish

-- Checked domain helper from whir/checked_domain.rs and its reachable portable field routines.
#check RustCheckedDomain.checked_domain.inverse
#check RustCheckedDomain.checked_domain.normalizers
#check RustCheckedDomain.checked_domain.induced_weight
#check WhirDomain.spread_same
#check WhirDomain.reduce_same
#check WhirDomain.clmul_same
#check WhirDomain.square_ok
#check WhirDomain.e_mul_k
#check WhirDomain.inverse
#check WhirDomain.normalizers
#check WhirDomain.column
#check WhirDomain.induced
#check WhirDomain.application
#print WhirGlue.Claim.invoke
#check WhirGlue.Claim.invoke_ok
#check WhirGlue.lookup_ok

-- Exact checked point assembly, rotation, suffix selection and OOD basis equality.
#check RustCheckedVectors.checked_vectors.claim_eq
#check RustCheckedVectors.checked_vectors.extend
#check RustCheckedVectors.checked_vectors.rotate
#check RustCheckedVectors.checked_vectors.suffix
#check WhirVectors.same_loop
#check WhirVectors.same
#check WhirVectors.claim_eq
#check WhirVectors.grow
#check WhirVectors.extend
#check WhirVectors.concat
#check WhirVectors.suffix
#check WhirVectors.rotate
#check WhirFlow.extend_ok
#check WhirGlue.Claim.invoke_ok
#check WhirGlue.lookup_ok
#check WhirGlue.initial_ok
#check WhirGlue.full_ok
#check WhirGlue.checked

-- Native typed checked storage, activation and lookup.
#print RustCheckedClaims.checked_claims.Body
#print RustCheckedClaims.checked_claims.Claim
#print RustCheckedClaims.checked_claims.push_ood
#print RustCheckedClaims.checked_claims.push_queries
#print RustCheckedClaims.checked_claims.count
#print RustCheckedClaims.checked_claims.invoke
#print RustCheckedClaims.checked_claims.weight
#print RustCheckedClaims.checked_domain.induced_weight
#check WhirGlue.store_eq
#check WhirGlue.append_ok
#check WhirGlue.count_ok
#check WhirGlue.Claim.invoke_ok
#check WhirGlue.lookup_ok
#check WhirGlue.pushOOD
#check WhirGlue.pushQueries
#check WhirGlue.execute
#check WhirGlue.checked
