import Lean
import LinksOuter.Checked

open Lean

-- Inspect all definitions including generated and private helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let modules := [`LinksOuter.TypesExternal,`LinksOuter.Types,`LinksOuter.FunsExternal,`LinksOuter.Funs,`LinksOuter.Handoff,`LinksOuter.Checked]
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



#eval "Physical selector, exact columns and checked wiring callback"
#print RustLinksOuter.embed
#print RustLinksOuter.project
#print RustLinksOuter.ops.log
#print RustLinksOuter.ops.samples
#print RustLinksOuter.Array.Insts.CoreConvertTryFromVecVec.try_from
#print RustLinksOuter.ops.evaluate_with
#print RustLinksOuter.verify
#print RustLinksOuter.callback
#print RustLinksOuter.wired
#print RustLinksOuter.run
#check RustLinksOuter.invoke
#check RustLinksOuter.try_wrong
#check RustLinksOuter.try_exact
#check RustLinksOuter.samples
#check RustLinksOuter.handoff
#check RustLinksOuter.call
#check RustLinksOuter.checked
#print axioms RustLinksOuter.invoke
#print axioms RustLinksOuter.try_wrong
#print axioms RustLinksOuter.try_exact
#print axioms RustLinksOuter.samples
#print axioms RustLinksOuter.handoff
#print axioms RustLinksOuter.call
#print axioms RustLinksOuter.checked
