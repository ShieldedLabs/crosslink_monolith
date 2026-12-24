module
import NamedWorkerPlan

open Lean in
#eval show CoreM Unit from do
  for decl in [``RustSignature.named_signature, ``RustSignature.plan_named_ok,
      ``RustSignature.exact_schedule] do
    let axioms ← Lean.collectAxioms decl
    unless axioms.all (fun ax => ax == ``propext || ax == ``Quot.sound ||
        ax == ``Classical.choice) do
      throwError "Unexpected axioms in {decl}: {axioms}"

#print axioms RustSignature.named_signature
#print axioms RustSignature.plan_named_ok
#print axioms RustSignature.exact_schedule
