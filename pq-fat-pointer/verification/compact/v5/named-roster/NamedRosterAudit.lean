import Lean
import NamedRoster

open Lean

run_cmd do
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let env ← getEnv
  let modules := [`RustRoster, `PilotDecoded, `Pilot.Read, `Pilot.Header,
    `Pilot.Rows, `Pilot.Tally, `Pilot, `Blake3Chunk, `StandardMix, `StandardBlock,
    `StandardRoster, `RosterTree, `NamedAdmission, `NamedRosterHash,
    `NamedRosterTree, `NamedRosterRead, `NamedFrame, `CompactCaller, `CompactRoot,
    `SeedReference, `StandardParts, `StandardChunk, `StandardTree, `NamedDriver,
    `RustPaths, `PathCount, `PathWords, `PathReader, `PathCheck, `PathVector,
    `RustDecode, `NamedDecode, `NamedPathInput, `RustBinding, `NamedTape, `NamedRoster]
  for mod in modules do
    let some index := env.getModuleIdx? mod | throwError "Missing module {mod}"
    let mut count : Nat := 0
    for info in env.header.moduleData[index.toNat]!.constants do
      match info with
      | .axiomInfo _ => throwError "Axiom {info.name} in {mod}"
      | .thmInfo _ | .defnInfo _ | .opaqueInfo _ =>
        for axiomName in ← collectAxioms info.name do
          unless allowed.contains axiomName do
            throwError "Unexpected axiom {axiomName} in {info.name}"
        count := count + 1
      | _ => continue
    logInfo m!"{mod} checked {count} declarations"

#print axioms NamedRoster.same_finalizer_iff
#print axioms NamedRoster.admit
#print axioms NamedRoster.Hash.leaf
#print axioms NamedRoster.Hash.node
#print axioms NamedRoster.Tree.standard_root
#print axioms NamedRoster.Read.agrees
#print axioms NamedRoster.Driver.seed_checked
#print axioms NamedRoster.Driver.verify_checked
#print axioms NamedRoster.Driver.verify_for_checked
#print axioms Compact.Portable.PathWords.finalizer
#print axioms Compact.Portable.PathVector.project_injective
#print axioms Compact.Portable.PathVector.read
#print axioms NamedRoster.Decode.statement
#print axioms NamedRoster.Decode.marked_order
#print axioms NamedRoster.PathInput.agrees
#print axioms NamedRoster.PathInput.names
#print axioms NamedRoster.PathInput.same_name_iff
#print axioms NamedRoster.PathInput.from_admission
#print axioms NamedRoster.Tape.agrees
#print axioms NamedRoster.Tape.verify_for
