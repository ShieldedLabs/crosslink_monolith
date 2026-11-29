// Optional sound action decomposition. Every wrapper is an original action
// with precisely the same finite nondeterministic arguments as retention.step,
// conjoined only with the proof phase update. No desired invariant is a guard.
module retention_combined_direct_split_small {
  import retention_combined_direct_small(MAX_H = 0, MAX_R = 1, MAX_GEN = 3, MAX_BIRTH = 3,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).* from "./retention_combined_direct_small"
  var didStep: bool
  action monitorInit = all { arbitraryInit, didStep' = false }
  action monitorRealInit = all { init, didStep' = false }
  val monitorProof = (not(didStep) or proofAtom) == true
  action splitInstall = {
    nondet i = slots.oneOf(); nondet v = values.oneOf()
    nondet status = Set(unknown, yes, no).oneOf(); nondet salt = Set(0, 1).oneOf()
    all { installSlot(header(vol.h, vol.r, v, salt), status, i), didStep' = true }
  }
  action splitAlias = {
    nondet i = slots.oneOf(); nondet v = values.oneOf()
    nondet status = Set(unknown, yes, no).oneOf(); nondet salt = Set(0, 1).oneOf()
    all { aliasSlot(header(vol.h, vol.r, v, salt), status, i), didStep' = true }
  }
  action splitFreshCopy = {
    nondet v = values.oneOf(); nondet status = Set(unknown, yes, no).oneOf()
    all { freshCopy(v, status), didStep' = true }
  }
  action splitPinExisting = {
    nondet role = Set(1, 2).oneOf(); nondet ci = regions.oneOf(); nondet salt = Set(0, 1).oneOf()
    all { pinExisting(role, ci, salt), didStep' = true }
  }
  action splitPinOld = {
    nondet i = slots.oneOf(); nondet ci = regions.oneOf(); nondet v = values.oneOf()
    nondet status = Set(unknown, yes, no).oneOf(); nondet salt = Set(0, 1).oneOf()
    nondet r = 0.to(MAX_R).oneOf()
    all { pinOld(header(vol.h, r, v, salt), status, i, ci, salt), didStep' = true }
  }
  action splitRound = {
    nondet ci = regions.oneOf(); nondet salt = Set(0, 1).oneOf()
    all { nextRound(ci, salt), didStep' = true }
  }
  action splitStage = {
    nondet v = values.oneOf(); nondet i = slots.oneOf()
    all { stageProposal(v, i), didStep' = true }
  }
  action splitExport = {
    nondet role = Set(0, 2).oneOf()
    all { exportTag(role), didStep' = true }
  }
  action splitCallback = {
    nondet t = tags.oneOf(); nondet status = Set(unknown, yes, no).oneOf()
    nondet role = Set(0, 2).oneOf()
    all { callback(t, status, role), didStep' = true }
  }
  action splitDrop = all { dropSlot, didStep' = true }
  action splitComplete = all { completeProposal, didStep' = true }
  action splitLock = all { lockPC, didStep' = true }
  action splitDecide = all { decide, didStep' = true }
  action splitPublishPC = all { publishPC, didStep' = true }
  action splitPublishDecision = all { publishDecision, didStep' = true }
  action splitCheckpoint = all { checkpoint, didStep' = true }
  action splitCrash = all { crash, didStep' = true }
  action splitHeight = all { nextHeight, didStep' = true }
  action splitStutter = all { stutter, didStep' = true }
  action splitStep = any { splitInstall, splitAlias, splitFreshCopy, splitPinExisting, splitPinOld,
    splitRound, splitStage, splitExport, splitCallback, splitDrop, splitComplete, splitLock,
    splitDecide, splitPublishPC, splitPublishDecision, splitCheckpoint, splitCrash, splitHeight, splitStutter }
  action check(ok: bool): bool = all { assert(ok), splitStutter }
  action brokenMonitorInit = all {
    vol' = fresh(0), dur' = fresh(0), birth' = 0,
    tags' = Set(), outputs' = Set(), callbackOK' = false, didStep' = false,
  }
  run phaseStartsFalseTest = monitorRealInit.then(check(not(didStep) and proof and monitorProof))
  run decompositionStepSetsPhaseTest = monitorRealInit.then(splitStep).then(check(didStep and proof and monitorProof))
  run brokenPhaseDetectedTest = brokenMonitorInit.then(splitStutter).then(check(didStep and not(proof) and not(monitorProof)))
}
