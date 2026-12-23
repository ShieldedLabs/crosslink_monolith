import WordDigits.Native
import Lean

open Lean

-- Audit the transitive axioms of the complete extraction and all local
-- proofs, including private and compiler-generated definitions.
run_cmd do
  let env ← getEnv
  let modules := [`WordDigits.Funs,
    `WordDigits.Pascal,
    `WordDigits.Binomial,
    `WordDigits.Slot,
    `WordDigits.Scan,
    `WordDigits.Stages,
    `WordDigits.Digits,
    `WordDigits.Pair,
    `WordDigits.Plan,
    `WordDigits.Native]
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

#print axioms WordDigits.table_correct
#print axioms WordDigits.scan
#print axioms WordDigits.digits_correct
#print axioms WordDigits.native_unrank
#print axioms WordDigits.message_pair
#print axioms WordDigits.script_ok
#print axioms WordDigits.checked
