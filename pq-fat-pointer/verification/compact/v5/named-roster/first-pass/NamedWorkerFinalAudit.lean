import FirstPassAudit
import NamedWorkerCoverage

open Lean in
#eval show CoreM Unit from do
  for decl in [``NamedRoster.Signer.dispatch_agrees, ``SignerDispatch.ordered,``NamedRoster.Signer.reference_plan, ``NamedRoster.Signer.constructed_schedule,
      ``NamedRoster.Signer.fold_matches, ``NamedRoster.Signer.batch_corresponds,
      ``NamedRoster.Signer.constructed_batch,
      ``NamedRoster.Signer.checked_coefficients,
      ``NamedRoster.Signer.link_events, ``NamedRoster.Signer.link_checked,
      ``NamedRoster.Signer.read_links] do
    let axioms ← Lean.collectAxioms decl
    unless axioms.all (fun ax => ax == ``propext || ax == ``Quot.sound ||
        ax == ``Classical.choice) do
      throwError "Unexpected axioms in {decl}: {axioms}"

#print axioms NamedRoster.Signer.reference_plan
#print axioms NamedRoster.Signer.constructed_schedule
#print axioms NamedRoster.Signer.fold_matches
#print axioms NamedRoster.Signer.batch_corresponds
#print axioms NamedRoster.Signer.constructed_batch
#print axioms NamedRoster.Signer.checked_coefficients
#print axioms NamedRoster.Signer.link_events
#print axioms NamedRoster.Signer.link_checked
#print axioms NamedRoster.Signer.read_links
#print axioms NamedRoster.Signer.dispatch_agrees
