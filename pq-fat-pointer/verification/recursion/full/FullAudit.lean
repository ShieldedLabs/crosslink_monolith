import Lean
import FullStaging
import FullTensor
import FullPacked
import FullCorrelation
import FullPackOp
import FullProjection
import FullTranslation
import FullAlign
import FullTopWeights

open Lean

-- Reject accidental local axioms and inspect all transitive dependencies
-- of definitions and proofs, including automatically generated helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`Wiring, `FullStaging, `FullTensor, `FullPacked, `FullCorrelation, `FullPackOp, `FullProjection, `FullTranslation, `FullAlign, `FullTopWeights] do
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

#eval "REC-12  Full parent placement and disjoint addressing"
#print Compact.Staging.Storage
#print Compact.Staging.Placed
#print Compact.Staging.Padding
#print Compact.Staging.reconcile
#check Compact.Staging.no_alias
#check Compact.Staging.copied_perm
#check Compact.Staging.stored_iff
#check Compact.Staging.store_sorted
#check Compact.Staging.read_stored
#check Compact.Staging.restored_word
#check Compact.Staging.repack
#check Compact.Staging.reconcile_eq
#check Compact.Staging.band_position
#check Compact.Staging.read_final
#check Compact.Staging.tile_address
#check Compact.Staging.hash_position
#check Compact.Staging.arithmetic_position
#check Compact.Staging.staged_padding_zero
#check Compact.Staging.strip_padding
#check Compact.Staging.Full.predicted
#check Compact.Staging.Full.actual
#check Compact.Staging.Full.direct
#check Compact.Staging.Full.same
#check Compact.Staging.Full.all_rows
#check Compact.Staging.Full.padding
#check Compact.Staging.Geometry.predicted
#check Compact.Staging.Geometry.actual
#print axioms Compact.Staging.reconcile_eq
#print axioms Compact.Staging.Geometry.actual
#print axioms Compact.Staging.Full.all_rows
#print axioms Compact.Staging.Full.padding

#eval "REC-11  Full parent selector factors and accumulation"
#print Compact.Tensor.dense
#print Compact.Tensor.factors
#print Compact.Tensor.coefficient
#print Compact.Tensor.dispatch
#print Compact.Tensor.pointStep
#check Compact.Tensor.expand
#check Compact.Tensor.merge
#check Compact.Tensor.split_eq
#check Compact.Tensor.weights_eq
#check Compact.Tensor.coordinates
#check Compact.Tensor.live_gate
#check Compact.Tensor.dispatch_eq
#check Compact.Tensor.tape
#check Compact.Tensor.finish
#check Compact.Tensor.serial_entry
#check Compact.Tensor.loaded
#check Compact.Tensor.dense_serial
#check Compact.Tensor.checked_eq
#print axioms Compact.Tensor.checked_eq
#print axioms Compact.Tensor.weights_eq
#print axioms Compact.Tensor.live_gate
#print axioms Compact.Tensor.finish

#eval "REC-10  Packed row coverage and Merkle leaf framing"

#print Compact.Packed.Shape.Valid
#print Compact.Packed.Live
#print Compact.Packed.Exact
#print Compact.Packed.source
#print Compact.Packed.stage
#print Compact.Packed.drain
#check Compact.Packed.Exact.unique
#check Compact.Packed.source_exact
#check Compact.Packed.stage_exact
#check Compact.Packed.burst
#check Compact.Packed.fill_word
#check Compact.Packed.transpose_agreement
#check Compact.Packed.transpose_zero
#check Compact.Packed.drain_address
#check Compact.Packed.drain_exact
#check Compact.Packed.disjoint_ranges
#check Compact.Packed.worker_coverage
#check Compact.Packed.drain_word
#check Compact.Packed.Leaf.geometry
#check Compact.Packed.Leaf.initialized
#check Compact.Packed.Leaf.extend_bounds
#check Compact.Packed.Leaf.clean_after
#check Compact.Packed.Leaf.same_image
#check Compact.Packed.Leaf.hasher
#check Compact.Packed.Leaf.full_prefix
#check Compact.Packed.Full.dimensions
#check Compact.Packed.Full.full_windows
#print axioms Compact.Packed.source_exact
#print axioms Compact.Packed.stage_exact
#print axioms Compact.Packed.drain_exact
#print axioms Compact.Packed.worker_coverage
#print axioms Compact.Packed.Leaf.hasher
#print axioms Compact.Packed.Leaf.full_prefix
#print axioms Compact.Packed.Full.full_windows

#eval "REC-12  Signer transpose by polynomial correlation"
#print Compact.Correlation.lane
#print Compact.Correlation.coeff
#print Compact.Correlation.update
#check Compact.Correlation.initial
#check Compact.Correlation.lane_step
#check Compact.Correlation.coeff_step
#check Compact.Correlation.tail_zero
#print Compact.Correlation.frontier
#check Compact.Correlation.descend
#check Compact.Correlation.prefix_update
#print Compact.Correlation.corrected
#print Compact.Correlation.term
#check Compact.Correlation.remove_first
#print Compact.Correlation.Slice
#print Compact.Correlation.direct
#check Compact.Correlation.lookup
#check Compact.Correlation.predecessor
#check Compact.Correlation.next_slice
#check Compact.Correlation.scale
#print axioms Compact.Correlation.coeff_step
#print axioms Compact.Correlation.descend
#print axioms Compact.Correlation.lookup
#print axioms Compact.Correlation.predecessor
#print axioms Compact.Correlation.scale

#eval "REC-11  Witness-only packing of consecutive narrow auxiliary words"
#print Compact.PackOp.accepts
#print Compact.PackOp.Eligible
#print Compact.PackOp.packed
#print Compact.PackOp.expanded
#print Compact.PackOp.packPass
#print Compact.PackOp.reversePass
#check Compact.PackOp.accepts_iff
#check Compact.PackOp.reconstructed
#check Compact.PackOp.index_bound
#check Compact.PackOp.addresses
#check Compact.PackOp.shift_exact
#check Compact.PackOp.ordered
#check Compact.PackOp.columns
#check Compact.PackOp.assignment
#check Compact.PackOp.transpose
#check Compact.PackOp.affine
#check Compact.PackOp.polynomial
#check Compact.PackOp.weight_at
#check Compact.PackOp.elsewhere
#check Compact.PackOp.gate_order
#check Compact.PackOp.replace
#print axioms Compact.PackOp.reconstructed
#print axioms Compact.PackOp.assignment
#print axioms Compact.PackOp.weight_at
#print axioms Compact.PackOp.elsewhere
#print axioms Compact.PackOp.replace

#eval "REC-11  Projecting committed lanes with binary matrices"
#print Compact.Projection.address
#print Compact.Projection.direct
#print Compact.Projection.inner
#print Compact.Projection.recover
#print Compact.Projection.matrix
#print Compact.Projection.packed
#check Compact.Projection.coordinates
#check Compact.Projection.weight
#check Compact.Projection.regroup
#check Compact.Projection.count_le
#check Compact.Projection.correction
#check Compact.Projection.parity
#check Compact.Projection.tile_decodes
#check Compact.Projection.matrix_sum
#check Compact.Projection.full_lane
#print axioms Compact.Projection.coordinates
#print axioms Compact.Projection.parity
#print axioms Compact.Projection.full_lane

#eval "REC-11  Full signer extension sharing, translated bits and folded products"
#print Compact.Translation.key
#print Compact.Translation.Assignment
#print Compact.Translation.Exact
#print Compact.Translation.Small
#print Compact.Translation.Layout
#print Compact.Translation.Representation
#print Compact.Translation.product
#print Compact.Translation.flatten
#print Compact.Translation.admitted
#check Compact.Translation.identity
#check Compact.Translation.exact_value
#check Compact.Translation.small_value
#check Compact.Translation.offset
#check Compact.Translation.fold_offset
#check Compact.Translation.propagate
#check Compact.Translation.difference
#check Compact.Translation.limb_mask
#check Compact.Translation.byte_ops
#check Compact.Translation.low_byte
#check Compact.Translation.mask_words
#check Compact.Translation.promotion_words
#check Compact.Translation.promoted_slot
#check Compact.Translation.first_eq
#check Compact.Translation.product_eq
#check Compact.Translation.all_terms
#check Compact.Translation.route_eq
#check Compact.Translation.quadratic
#check Compact.Translation.role_guard
#check Compact.Translation.addresses
#check Compact.Translation.slot_address
#check Compact.Translation.fallback
#check Compact.Translation.partial_rows
#check Compact.Translation.adaptive
#print axioms Compact.Translation.small_value
#print axioms Compact.Translation.promotion_words
#print axioms Compact.Translation.slot_address
#print axioms Compact.Translation.quadratic
#print axioms Compact.Translation.adaptive

#eval "REC-11  Alignment weights and slice reduction"
#print Compact.Align.Row.bit
#print Compact.Align.Row.head
#print Compact.Align.byte
#print Compact.Align.foldBytes
#print Compact.Align.phi
#print Compact.Align.packed
#print Compact.Align.block
#print Compact.Align.blocks
#print Compact.Align.contribution
#print Compact.Align.workers
#print Compact.Align.serialSlices
#print Compact.Align.sliceOutput
#print Compact.Align.direct
#print Compact.Align.emit
#check Compact.Align.head_fits
#check Compact.Align.head_bit
#check Compact.Align.byte_bit
#check Compact.Align.fold_bits
#check Compact.Align.mixed_eq
#check Compact.Align.block_prefix
#check Compact.Align.coverage
#check Compact.Align.slices
#check Compact.Align.slice_output
#check Compact.Align.emitted
#check Compact.Align.forward
#print axioms Compact.Align.head_fits
#print axioms Compact.Align.mixed_eq
#print axioms Compact.Align.slice_output
#print axioms Compact.Align.forward

#eval "REC-11  Factored top-level selector weights"
#print Compact.TopWeights.lookup
#print Compact.TopWeights.Valid
#print Compact.TopWeights.raw
#print Compact.TopWeights.denseRow
#print Compact.TopWeights.projected
#print Compact.TopWeights.visits
#check Compact.TopWeights.lookup_eq
#check Compact.TopWeights.dense_eq
#check Compact.TopWeights.row_eq
#check Compact.TopWeights.rows_eq
#check Compact.TopWeights.visits_fit
#print axioms Compact.TopWeights.visits_fit
#print axioms Compact.TopWeights.dense_eq
#print axioms Compact.TopWeights.rows_eq
