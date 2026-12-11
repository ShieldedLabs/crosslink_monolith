// Regression witnesses for the one-sided validation oracle; no step safety guards.
module retention_permissive_tests {
  import retention_permissive(MAX_H = 1, MAX_R = 2, MAX_GEN = 6, MAX_BIRTH = 8,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).* from "./retention_permissive"
  action check(ok: bool): bool = all { assert(ok), stutter }
  pure val a = header(0, 0, 1, 0)
  pure val b = header(0, 0, 2, 0)
  pure val bad = header(0, 0, 3, 0)
  pure def tag(hd: Header, generation: int, born: int): Tag =
    { h: hd.h, hdr: hd, gen: generation, birth: born }

  run oneSidedOracleTableTest = init.then(check(
    values.forall(v => verdict(v, unknown) and verdict(v, no) and
      (verdict(v, yes) == valid.contains(v)))))

  run falseInvalidSlotAdmittedTest = init.then(installSlot(a, no, 0))
    .then(check(vol.bodies.get(0).status == no and inductive))
  run falseInvalidSlotCannotPinVCTest = falseInvalidSlotAdmittedTest
    .then(pinExisting(1, 0, 0)).fail()
  run falseInvalidSlotRevalidatedBeforeLockTest = falseInvalidSlotAdmittedTest
    .then(freshCopy(1, yes)).then(pinExisting(1, 0, 0)).then(lockPC)
    .then(checkpoint).then(publishPC)
    .then(check(vol.pc == 1 and outputs.contains({ h: 0, r: 0, v: 1, kind: 0 }) and inductive))

  run falseInvalidPendingAdmittedTest = init.then(pinOld(a, no, 0, 0, 0))
    .then(check(vol.bodies.get(0).status == no and inductive))
  run falseInvalidPendingCannotDecideTest = falseInvalidPendingAdmittedTest.then(decide).fail()
  run falseInvalidPendingPersistsAcrossCrashTest = falseInvalidPendingAdmittedTest
    .then(checkpoint).then(crash).then(check(vol.bodies.get(0).status == no and inductive))
  run freshValidRepairsPendingAndPublishesTest = falseInvalidPendingPersistsAcrossCrashTest
    .then(freshCopy(1, yes)).then(decide).then(checkpoint).then(publishDecision)
    .then(check(vol.decided == 1 and outputs.contains({ h: 0, r: 0, v: 1, kind: 1 }) and inductive))

  run falseInvalidCallbackAdmittedTest = init.then(installSlot(a, unknown, 0))
    .then(checkpoint).then(exportTag(0)).then(callback(tag(a, 1, 1), no, 0))
    .then(check(vol.bodies.get(0).status == no and inductive))
  // #521: a no is not final; asking again may answer yes. Yes stays final.
  run reaskedCallbackUpgradesNoTest = falseInvalidCallbackAdmittedTest
    .then(callback(tag(a, 1, 1), yes, 0))
    .then(check(vol.bodies.get(0).status == yes and inductive))
  run validCallbackCannotBecomeNoTest = reaskedCallbackUpgradesNoTest
    .then(callback(tag(a, 1, 1), no, 0)).fail()
  run freshValidAfterNegativeCallbackTest = falseInvalidCallbackAdmittedTest
    .then(freshCopy(1, yes)).then(check(vol.bodies.get(0).status == yes and inductive))

  run oldRoundNegativePendingRevalidatesTest = init.then(pinOld(a, unknown, 0, 0, 0))
    .then(checkpoint).then(exportTag(2)).then(nextRound(1, 0)).then(checkpoint).then(crash)
    .then(callback(tag(a, 1, 1), no, 2)).then(checkpoint).then(crash)
    .then(installSlot(header(0, 1, 1, 1), unknown, 1)).then(freshCopy(1, yes))
    .then(decide).then(checkpoint).then(publishDecision)
    .then(check(vol.r == 1 and vol.refs.get(2).hdr == a and vol.decided == 1 and inductive))

  run freshInvalidDoesNotPoisonValidVCTest = init.then(installSlot(a, yes, 0))
    .then(pinExisting(1, 0, 0)).then(lockPC).then(checkpoint).then(publishPC)
    .then(freshCopy(1, no)).then(check(vol.bodies.get(0).status == yes and vol.lv == 1 and inductive))
  run negativeExactAliasPreservesValidatedBodyTest = init.then(installSlot(a, yes, 0))
    .then(pinExisting(1, 0, 0)).then(dropSlot).then(aliasSlot(a, no, 0))
    .then(check(vol.refs.get(0) == vol.refs.get(1) and vol.bodies.get(0).status == yes and inductive))
  run freshValidResolvesDistinctHeadersSameIDTest = init.then(pinOld(a, no, 0, 0, 0))
    .then(installSlot(header(0, 0, 1, 1), no, 1)).then(freshCopy(1, yes))
    .then(check(vol.bodies.get(0).status == yes and vol.bodies.get(1).status == yes and
      vol.refs.get(0).hdr != vol.refs.get(2).hdr and inductive))
  run negativeVerdictOnOtherIDDoesNotResolveTest = init.then(pinOld(a, no, 0, 0, 0))
    .then(installSlot(b, yes, 1)).then(freshCopy(2, no))
    .then(check(vol.bodies.get(0).status == no and vol.bodies.get(1).status == yes and inductive))

  run actualInvalidNeverGetsValidTest = init.then(installSlot(bad, no, 0))
    .then(freshCopy(3, yes)).fail()
  run actualInvalidPendingCannotDecideTest = init.then(pinOld(bad, no, 0, 0, 0)).then(decide).fail()
  run negativeCallbackDoesNotBypassGenerationTest = init.then(installSlot(a, unknown, 0))
    .then(checkpoint).then(exportTag(0)).then(dropSlot).then(installSlot(a, unknown, 0))
    .then(callback(tag(a, 1, 1), no, 0)).fail()
  run negativeCallbackDoesNotBypassHeightTest = init.then(installSlot(a, unknown, 0))
    .then(checkpoint).then(exportTag(0)).then(nextHeight).then(checkpoint)
    .then(installSlot(header(1, 0, 1, 0), unknown, 0)).then(callback(tag(a, 1, 1), no, 0)).fail()
  run falseNegativeDoesNotBypassPublicationFenceTest = init.then(installSlot(a, no, 0))
    .then(exportTag(0)).fail()
  run falseNegativeDoesNotConsumeAnExtraBodyTest = init.then(installSlot(a, yes, 0))
    .then(pinExisting(1, 0, 0)).then(dropSlot).then(installSlot(b, no, 1))
    .then(pinOld(bad, no, 2, 1, 0))
    .then(check(freeBodies(vol).size() == 0 and inductive))

  // Exported explicitly because Quint imports are not transitively re-exported.
  action decisionPrefixCheck = check(vol.decided == 1 and
    outputs.contains({ h: 0, r: 0, v: 1, kind: 1 }) and inductive)
  action negativePrefixCheck = check(vol.bodies.get(0).status == no and inductive)
  // Assertion follows the randomly selected transition; it is not a step guard.
  action checkedContinuationStep = step.then(check(inductive))
}

module retention_original_negative_controls {
  import retention(MAX_H = 1, MAX_R = 2, MAX_GEN = 6, MAX_BIRTH = 8,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).* from "./retention"
  pure val a = header(0, 0, 1, 0)
  pure val t: Tag = { h: 0, hdr: a, gen: 1, birth: 1 }
  run originalExcludesFalseInvalidInstallTest = init.then(installSlot(a, no, 0)).fail()
  run originalExcludesFalseInvalidPendingTest = init.then(pinOld(a, no, 0, 0, 0)).fail()
  run originalExcludesFalseInvalidCallbackTest = init.then(installSlot(a, unknown, 0))
    .then(checkpoint).then(exportTag(0)).then(callback(t, no, 0)).fail()
}
