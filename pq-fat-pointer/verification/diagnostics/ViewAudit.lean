import Replay
import LookupView

/-!
The existing joint replay covers the original libraries. Audit the extra
module independently and print the five propositions used by this test.
-/
open Lean

run_cmd do
  let env ← getEnv
  let some idx := env.getModuleIdx? `LookupView | throwError "Missing LookupView"
  let mut checked : Nat := 0
  for info in env.header.moduleData[idx.toNat]!.constants do
    match info with
    | .axiomInfo _ => throwError "Unexpected axiom {info.name}"
    | .thmInfo _ | .defnInfo _ | .opaqueInfo _ =>
      for ax in ← collectAxioms info.name do
        unless [``propext, ``Classical.choice, ``Quot.sound].contains ax do
          throwError "Unexpected axiom {ax} in {info.name}"
      checked := checked + 1
    | _ => continue
  if checked == 0 then throwError "Missing reader declarations"
  logInfo m!"Checked axiom dependencies of {checked} declarations in LookupView"

set_option pp.fullNames true
set_option pp.funBinderTypes true
set_option Aeneas.customDoElab false

#check @LookupView.cached_eq
#print axioms LookupView.cached_eq
#check @LookupView.prefix_eq
#print axioms LookupView.prefix_eq
#check @LookupView.admission_eq
#print axioms LookupView.admission_eq
#check @LookupView.offset_eq
#print axioms LookupView.offset_eq
#check @LookupView.regions_eq
#print axioms LookupView.regions_eq
