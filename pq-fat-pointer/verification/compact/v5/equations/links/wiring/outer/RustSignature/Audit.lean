import RustSignature.Parallel
import Lean

open Lean

-- Audit the transitive axioms of the complete extraction and all local
-- proofs, including private and compiler-generated definitions.
run_cmd do
  let env ← getEnv
  let modules := [`RustSignature.Types,
    `RustSignature.FunsExternal,
    `RustSignature.Funs,
    `RustSignature.Path,
    `RustSignature.Flow,
    `RustSignature.Fill,
    `RustSignature.Slice,
    `RustSignature.Front,
    `RustSignature.Address,
    `RustSignature.Roots,
    `RustSignature.Forest,
    `RustSignature.Upper,
    `RustSignature.Messages,
    `RustSignature.Levels,
    `RustSignature.Finish,
    `RustSignature.Signature,
    `RustSignature.Native,
    `RustSignature.Parallel]
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let mut count : Nat := 0
  for mod in modules do
    let some idx := env.getModuleIdx? mod | throwError "Missing proof module {mod}"
    let before := count
    for info in env.header.moduleData[idx.toNat]!.constants do
      match info with
      | .axiomInfo _ => throwError "Axiom {info.name} in {mod}"
      | .thmInfo _ | .defnInfo _ | .opaqueInfo _ =>
        for a in ← collectAxioms info.name do
          unless allowed.contains a do throwError "Unexpected axiom {a} in {info.name}"
        count := count + 1
      | _ => continue
    if before == count then throwError "No declarations checked in {mod}"
  logInfo m!"Audited modules {String.intercalate " " (modules.map toString)}"
  logInfo m!"Checked axiom dependencies of {count} declarations across {modules.length} modules"

#print axioms RustSignature.path_loop
#print axioms RustSignature.sliceKey_eq
#print axioms RustSignature.front_eq
#print axioms RustSignature.loop2
#print axioms RustSignature.loop3
#print axioms RustSignature.signature
#print axioms RustSignature.build_eq
#print axioms RustSignature.evaluate_eq
#print axioms RustSignature.checked
#print axioms RustSignature.reduced_iff
#print axioms RustSignature.parallel_checked
