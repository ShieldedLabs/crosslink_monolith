import DigestWindow.Native
import Lean

open Lean

-- Audit the transitive axioms of the complete extraction and all local
-- proofs, including private and compiler-generated definitions.
run_cmd do
  let env ← getEnv
  let modules := [`DigestWindow.Types,
    `DigestWindow.Funs,
    `DigestWindow.Words,
    `DigestWindow.Tree,
    `DigestWindow.Window,
    `DigestWindow.Leaf,
    `DigestWindow.Forest,
    `DigestWindow.Fixed,
    `DigestWindow.Signature,
    `DigestWindow.Native]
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

#print axioms DigestWindow.packed_eq
#print axioms DigestWindow.tree_ok
#print axioms DigestWindow.leaf_ok
#print axioms DigestWindow.key_eq
#print axioms DigestWindow.signature_eq
#print axioms DigestWindow.evaluate_eq
#print axioms DigestWindow.checked
