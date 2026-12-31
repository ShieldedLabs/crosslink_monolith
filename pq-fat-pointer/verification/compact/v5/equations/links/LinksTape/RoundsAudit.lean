import Lean
import LinksTape.Delayed

open Lean

-- Inspect all definitions including generated and private helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let modules := [`LinksTape.TypesExternal,`LinksTape.Types,`LinksTape.FunsExternal,`LinksTape.Funs,`LinksTape.Read,`LinksTape.Reverse,`LinksTape.Fold,`LinksTape.Delayed]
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



#eval "Physical link reads, reversal and delayed chronological claim"
#print RustLinksTape.ops.Transcript.next_scalar
#print RustLinksTape.ops.Transcript.sample
#print RustLinksTape.ops.Transcript.next_scalars
#print RustLinksTape.ops.samples
#print RustLinksTape.ops.from_scalar
#print RustLinksTape.decoded
#print RustLinksTape.read_rounds_loop
#print RustLinksTape.reversed_point_loop
#print RustLinksTape.fold_rounds_loop
#check RustLinksTape.word
#check RustLinksTape.read_more
#check RustLinksTape.read_checked
#check RustLinksTape.reverse_more
#check RustLinksTape.reverse_raw
#check RustLinksTape.reverse_checked
#check RustLinksTape.advance_eq
#check RustLinksTape.fold_more
#check RustLinksTape.fold_checked
#check RustLinksTape.collected
#print axioms RustLinksTape.word
#print axioms RustLinksTape.read_more
#print axioms RustLinksTape.read_checked
#print axioms RustLinksTape.reverse_more
#print axioms RustLinksTape.reverse_raw
#print axioms RustLinksTape.reverse_checked
#print axioms RustLinksTape.advance_eq
#print axioms RustLinksTape.fold_more
#print axioms RustLinksTape.fold_checked
#print axioms RustLinksTape.collected
