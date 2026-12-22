import Lean
import FlatSelectedGame

open Lean

-- Look through imported definitions and proofs, including generated helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`FlatProtocol, `FlatRelay, `FlatAdvice, `FlatIssuance, `FlatObservation,
              `FlatPayload, `FlatPublicView, `FlatService, `FlatSchedule, `FlatArchive,
              `FlatRouting, `FlatOnline, `FlatPaired, `FlatExternal, `FlatSelection,
              `FlatSelectedGame] do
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

#check FlatOrigin.opening_iff
#check FlatOrigin.valid_iff
#check FlatOrigin.rejected
#check FlatOrigin.issued_iff
#check FlatOrigin.produced
#check FlatOrigin.service_iff
#check FlatOrigin.candidate_run
#check FlatOrigin.capture_iff
#check FlatOrigin.hidden
#check FlatOrigin.receipt
#check FlatOrigin.erase_step
#check FlatOrigin.paths_map
#check FlatOrigin.paths_take
#check FlatOrigin.erase_history
#check FlatOrigin.history_take
#check FlatOrigin.history_real
#check FlatOrigin.issued_on_call
#check FlatOrigin.entry_iff
#check FlatOrigin.miss_iff
#check FlatOrigin.hit_valid
#check FlatOrigin.reuse
#check FlatOrigin.earlier_input
#check FlatOrigin.outside_only
#check FlatOrigin.stable
#check FlatOrigin.input_cost
#check FlatOrigin.archive_cap
#check FlatOrigin.retained_input
#check FlatOrigin.answer_prefix
#check FlatOrigin.no_future
#check FlatOrigin.no_receipts
#check FlatOrigin.cold_start
#check FlatOrigin.bad_iff
#check FlatOrigin.failure_iff
#check FlatOrigin.storage_paid
#check FlatOrigin.no_change
#check FlatOrigin.exact_error
#check FlatOrigin.strict_iff
#check FlatOrigin.lifetime_bound
#check FlatOrigin.of_lifetime
#check FlatOrigin.Paired.same_history
#check FlatOrigin.Paired.bill_exact
#check FlatOrigin.Paired.public_law
#check FlatOrigin.Paired.failure_law
#check FlatOrigin.Paired.managed_zero
#check FlatOrigin.Paired.outside_error
#check FlatOrigin.Paired.managed_strict
#check FlatOrigin.Paired.contrast
#check FlatOrigin.Paired.strict_separation
#check FlatOrigin.Mixed.service_run
#check FlatOrigin.Mixed.import_run
#check FlatOrigin.Mixed.prior_run
#check FlatOrigin.Mixed.prior_joint
#check FlatOrigin.Mixed.prior_bill
#check FlatOrigin.Mixed.fresh_zero
#check FlatOrigin.Mixed.prior_iff
#check FlatOrigin.Mixed.mixed_iff
#check FlatOrigin.Mixed.prior_necessary
#check FlatOrigin.Mixed.history_alone
#check FlatOrigin.Selection.pool_iff
#check FlatOrigin.Selection.genuine
#check FlatOrigin.Selection.picked
#check FlatOrigin.Selection.build_iff
#check FlatOrigin.Selection.safe
#check FlatOrigin.Selection.finish_iff
#check FlatOrigin.Selection.recover_iff
#check FlatOrigin.Selection.ready_iff
#check FlatOrigin.Selection.succeeds_iff
#check FlatOrigin.Selection.uncovered_iff
#check FlatOrigin.Selection.from_call
#check FlatOrigin.Selection.coverage_error
#check FlatOrigin.Selection.strict_coverage_iff
#check FlatOrigin.Selection.no_input_bound
#check FlatOrigin.Selection.strict_from_coverage
#check FlatOrigin.Selection.cold
#check FlatOrigin.Selection.prior_gap
