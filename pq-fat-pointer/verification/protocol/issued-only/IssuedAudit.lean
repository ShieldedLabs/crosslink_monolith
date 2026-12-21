import Lean
import FlatIssuedInbox
import FlatRosterComparison

open Lean

-- Look through imported definitions and proofs, including generated helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`FlatProtocol, `FlatRelay, `FlatAdvice, `FlatIssuance, `FlatObservation,
              `FlatPayload, `FlatPublicView, `FlatService, `FlatSchedule, `FlatCopies,
              `FlatSimulation, `FlatMessages, `FlatAccountability, `FlatComparison,
              `FlatRosterComparison, `FlatPrior, `FlatIssuedGoals, `FlatIssuedRecord,
              `FlatIssuedAuthority, `FlatIssuedTransfer, `FlatIssuedExample,
              `FlatIssuedPolicy, `FlatIssuedLifetime, `FlatIssuedExecution, `FlatIssuedInbox] do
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

#print FlatIssued.Profile
#print FlatIssued.Setup
#print FlatIssued.Setup.Faithful
#print FlatIssued.Secure
#print FlatIssued.ProtocolGoals
#print FlatIssued.CandidateGoals
#print FlatIssued.Setup.Used
#print FlatIssued.Setup.EarlierRoster
#print FlatIssued.Setup.EarlierSignature
#print FlatIssued.Errors
#print FlatIssued.Authorisation
#print FlatIssued.Preserves
#print FlatIssued.duty

#check FlatIssued.listed_iff
#check FlatIssued.receipt_iff
#check FlatIssued.unchanged
#check FlatIssued.no_credit
#check FlatIssued.Setup.first
#check FlatIssued.Setup.original
#check FlatIssued.Setup.calls
#check FlatIssued.Setup.origin
#check FlatIssued.Setup.required
#check FlatIssued.candidate_iff
#check FlatIssued.of_strict
#check FlatIssued.failure_iff
#check FlatIssued.without_opening
#check FlatIssued.exact_bytes
#check FlatIssued.empty_history
#check FlatIssued.events
#check FlatIssued.frequent
#check FlatIssued.v4_truth
#check FlatIssued.Setup.used
#check FlatIssued.Setup.preserve
#check FlatIssued.Setup.account
#check FlatIssued.Authorisation.knowledge
#check FlatIssued.Authorisation.secure
#check FlatIssued.Authorisation.fresh
#check FlatIssued.Authorisation.unattested
#check FlatIssued.transfer
#check FlatIssued.pair
#check FlatIssued.Example.draw
#check FlatIssued.Example.faithful
#check FlatIssued.Example.public_same
#check FlatIssued.Example.rule
#check FlatIssued.redaction
#check FlatIssued.rejected
#check FlatIssued.match_iff
#check FlatIssued.decision
#check FlatIssued.prefix_iff
#print FlatIssued.Unexplained
#check FlatIssued.composed
#check FlatIssued.lifetime
#print FlatIssued.MachineGoals
#check FlatIssued.missing_iff
#check FlatIssued.machine_duty
#check FlatIssued.goals_iff
#check FlatIssued.same_goals
#print FlatIssued.CopiesInScope
#check FlatIssued.copies_iff
#print FlatIssued.Inbox.Item
#print FlatIssued.Inbox.log
#check FlatIssued.Inbox.logged
#check FlatIssued.Inbox.uncredited
#print FlatIssued.Inbox.Access
#print FlatIssued.Inbox.payload
#print FlatIssued.Inbox.meter
#print FlatIssued.Inbox.charge
#check FlatIssued.Inbox.charged
#print FlatIssued.Inbox.game
#print FlatIssued.Inbox.fromCall
#check FlatIssued.Inbox.received
#print FlatIssued.Inbox.setup
#check FlatIssued.Inbox.preload
#check FlatIssued.Inbox.invoke
#check FlatIssued.Inbox.faithful
#check FlatIssued.Inbox.failure
#check FlatIssued.Inbox.same_pair
#check FlatIssued.Inbox.copies
#check FlatIssued.Inbox.equivalent
#print FlatIssued.Inbox.forward
#check FlatIssued.Inbox.fits_all
#check FlatIssued.Inbox.public_requirement
#check FlatIssued.Inbox.all_accepted
#check FlatIssued.Inbox.service_only
