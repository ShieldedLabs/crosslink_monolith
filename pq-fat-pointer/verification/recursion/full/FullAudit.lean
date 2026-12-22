import Lean
import FullStaging
import FullTensor
import FullPacked

open Lean

-- Reject accidental local axioms and inspect all transitive dependencies
-- of definitions and proofs, including automatically generated helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`Wiring, `FullStaging, `FullTensor, `FullPacked] do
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
