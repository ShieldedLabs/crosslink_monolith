import Lean
import Projected
open Lean

-- Reject accidental local axioms and inspect all transitive dependencies
-- of definitions and proofs, including automatically generated helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`Projected] do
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
#eval "Flat hash rounds 4–7, retained transposed witness"
#print FatPointer.HashRounds.Projected.width
#print FatPointer.HashRounds.Projected.span
#print FatPointer.HashRounds.Projected.outputs
#print FatPointer.HashRounds.Projected.decode
#print FatPointer.HashRounds.Projected.source
#print FatPointer.HashRounds.Projected.scalar
#print FatPointer.HashRounds.Projected.pack16
#print FatPointer.HashRounds.Projected.pack32
#print FatPointer.HashRounds.Projected.packed
#print FatPointer.HashRounds.Projected.checked
#check FatPointer.HashRounds.Projected.geometry
#check FatPointer.HashRounds.Projected.bits16
#check FatPointer.HashRounds.Projected.bits32
#check FatPointer.HashRounds.Projected.packed_eq
#check FatPointer.HashRounds.Projected.checked_eq
#check FatPointer.HashRounds.Projected.bounds
#check FatPointer.HashRounds.Projected.keys16
#check FatPointer.HashRounds.Projected.keys32
#check FatPointer.HashRounds.Projected.wide_keys
#print FatPointer.HashRounds.Projected.active
#print FatPointer.HashRounds.Projected.projected
#check FatPointer.HashRounds.Projected.inputs
#check FatPointer.HashRounds.Projected.cancel
#check FatPointer.HashRounds.Projected.operands_eq
#print FatPointer.HashRounds.Projected.side
#print FatPointer.HashRounds.Projected.weighted
#check FatPointer.HashRounds.Projected.curvature_eq
#check FatPointer.HashRounds.Projected.group_address
#check FatPointer.HashRounds.Projected.flat_shape
#print FatPointer.HashRounds.Projected.window
#check FatPointer.HashRounds.Projected.side_window
#print FatPointer.HashRounds.Projected.late
#print FatPointer.HashRounds.Projected.paddedSide
#check FatPointer.HashRounds.Projected.complete_groups
#check FatPointer.HashRounds.Projected.late_eq
#print FatPointer.HashRounds.Projected.word64
#print FatPointer.HashRounds.Projected.register
#print FatPointer.HashRounds.Projected.address
#check FatPointer.HashRounds.Projected.addressed
#check FatPointer.HashRounds.Projected.coverage
#print FatPointer.HashRounds.Projected.wireColumn
#check FatPointer.HashRounds.Projected.wire_source
#print FatPointer.HashRounds.Projected.postWire
#check FatPointer.HashRounds.Projected.postWire_eq
#check FatPointer.HashRounds.Projected.registers
#check FatPointer.HashRounds.Projected.carry_gate
#check FatPointer.HashRounds.Projected.post16
#check FatPointer.HashRounds.Projected.post32
#check FatPointer.HashRounds.Projected.postWide
#print FatPointer.HashRounds.Projected.bucket
#print FatPointer.HashRounds.Projected.accumulate
#check FatPointer.HashRounds.Projected.bucket_step
#check FatPointer.HashRounds.Projected.bucket_read
