module retention_tests {
  import retention(MAX_H = 1, MAX_R = 2, MAX_GEN = 6, MAX_BIRTH = 8,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).* from "./retention"
  action check(ok: bool): bool = all { assert(ok), stutter }
  pure val a = header(0, 0, 1, 0)
  pure val b = header(0, 0, 2, 0)
  pure val bad = header(0, 0, 3, 0)
  pure def oldTag(hd: Header, g: int, born: int): Tag = { h: hd.h, hdr: hd, gen: g, birth: born }

  run reusedBodySameHeaderNewLifetimeTest = init
    .then(installSlot(a, unknown, 0)).then(checkpoint).then(exportTag(0))
    .then(dropSlot).then(installSlot(a, unknown, 0))
    .then(check(vol.refs.get(0).gen == 2 and vol.refs.get(0).birth == 2 and inductive))
  run staleGenerationRejectedTest = reusedBodySameHeaderNewLifetimeTest
    .then(callback(oldTag(a, 1, 1), yes, 0)).fail()
  run validCallbackResolvesExactLifetimeTest = init
    .then(installSlot(a, unknown, 0)).then(checkpoint).then(exportTag(0))
    .then(callback(oldTag(a, 1, 1), yes, 0))
    .then(check(vol.bodies.get(0).status == yes and inductive))
  run exactHeaderSaltCannotAliasTest = init
    .then(installSlot(a, unknown, 0)).then(checkpoint).then(exportTag(0))
    .then(dropSlot).then(installSlot(header(0, 0, 1, 1), unknown, 0))
    .then(callback(oldTag(a, 1, 1), yes, 0)).fail()
  run freshCopyCannotMakeInvalidBodyValidTest = init.then(installSlot(bad, unknown, 0))
    .then(freshCopy(3, yes)).fail()
  run invalidPendingDoesNotDecideTest = init.then(pinOld(bad, no, 0, 0, 0))
    .then(decide).fail()
  run pendingUnknownDoesNotDecideTest = init.then(pinOld(a, unknown, 0, 0, 0))
    .then(decide).fail()
  run pendingOldRoundSurvivesAdvanceCrashTest = init.then(pinOld(a, unknown, 0, 0, 0))
    .then(checkpoint).then(exportTag(2)).then(nextRound(1, 0)).then(checkpoint).then(crash)
    .then(callback(oldTag(a, 1, 1), yes, 2)).then(decide).then(checkpoint).then(publishDecision)
    .then(check(vol.r == 1 and vol.refs.get(2).hdr.r == 0 and vol.decided == 1 and inductive))
  run sameIDFreshCopyResolvesPendingWithoutReplacingHeaderTest = init
    .then(pinOld(a, unknown, 0, 0, 0)).then(nextRound(1, 0))
    .then(installSlot(header(0, 1, 1, 1), unknown, 1)).then(freshCopy(1, yes))
    .then(check(vol.refs.get(2).hdr == a and vol.bodies.get(0).status == yes and
      vol.bodies.get(1).status == yes and inductive))
  run exactAliasSharesOneBodyTest = init.then(installSlot(a, yes, 0)).then(pinExisting(1, 0, 0))
    .then(pinExisting(2, 1, 0)).then(dropSlot).then(aliasSlot(a, unknown, 0))
    .then(check(vol.refs.get(0) == vol.refs.get(1) and vol.refs.get(1) == vol.refs.get(2) and
      freeBodies(vol).size() == 2 and inductive))
  run vcRetainedWithoutSlotTest = init.then(installSlot(a, yes, 0)).then(pinExisting(1, 0, 0))
    .then(dropSlot).then(installSlot(b, unknown, 1)).then(checkpoint).then(crash)
    .then(check(vol.refs.get(1).hdr == a and vol.bodies.get(0).status == yes and inductive))
  run onlyVCNotCallbackTargetTest = init.then(installSlot(a, unknown, 0)).then(checkpoint).then(exportTag(0))
    .then(callback(oldTag(a, 1, 1), yes, 0)).then(pinExisting(1, 0, 0)).then(dropSlot)
    .then(callback(oldTag(a, 1, 1), yes, 1)).fail()
  run threeDistinctBodiesFillPoolTest = init.then(installSlot(a, yes, 0)).then(pinExisting(1, 0, 0))
    .then(dropSlot).then(installSlot(b, unknown, 1)).then(pinOld(bad, unknown, 2, 1, 0))
    .then(check(freeBodies(vol).size() == 0 and freeRegions(vol).size() == 2 and inductive))
  run bodyExhaustionFailsClosedTest = threeDistinctBodiesFillPoolTest.then(stageProposal(1, 0)).fail()
  run fourthRegionAlwaysScratchTest = init.then(installSlot(a, yes, 0)).then(pinExisting(1, 0, 0))
    .then(pinExisting(2, 1, 0)).then(nextRound(2, 0))
    .then(check(freeRegions(vol) == Set(3) and inductive)).then(nextRound(3, 1))
    .then(check(freeRegions(vol) == Set(2) and vol.crefs.get(1).i == 0 and vol.crefs.get(2).i == 1 and inductive))
  run callbackCannotChangeDeterminateLatchTest = init.then(installSlot(a, unknown, 0))
    .then(checkpoint).then(exportTag(0)).then(callback(oldTag(a, 1, 1), yes, 0))
    .then(callback(oldTag(a, 1, 1), unknown, 0)).fail()
  run publishedGenerationNotRolledBackByCrashTest = init.then(installSlot(a, unknown, 0))
    .then(checkpoint).then(exportTag(0)).then(dropSlot).then(installSlot(a, unknown, 0))
    .then(crash).then(check(vol.nextGen == 2 and vol.refs.get(0).birth == 1 and inductive))
  run publicationFenceDisallowsUncommittedTagTest = init.then(installSlot(a, unknown, 0))
    .then(exportTag(0)).fail()
  run heightResetCannotAcceptOldTagTest = init.then(installSlot(a, unknown, 0))
    .then(checkpoint).then(exportTag(0)).then(nextHeight).then(checkpoint)
    .then(installSlot(header(1, 0, 1, 0), unknown, 0))
    .then(callback(oldTag(a, 1, 1), yes, 0)).fail()
  run proposalIntentReservesBodyTest = init.then(stageProposal(1, 0)).then(checkpoint).then(crash)
    .then(check(not(freeBodies(vol).contains(0)) and inductive)).then(completeProposal)
    .then(check(vol.refs.get(0).i == 0 and vol.bodies.get(0).status == yes and inductive))
  run lateVCDoesNotRelockTest = init.then(installSlot(a, yes, 0)).then(pinExisting(1, 0, 0))
    .then(lockPC).then(nextRound(1, 0)).then(installSlot(header(0, 1, 2, 0), yes, 1))
    .then(pinExisting(1, 2, 0))
    .then(check(vol.lr == 0 and vol.lv == 1 and vol.vr == 1 and vol.refs.get(1).hdr.v == 2 and inductive))
  run publishedPCSurvivesSlotReuseTest = init.then(installSlot(a, yes, 0)).then(pinExisting(1, 0, 0))
    .then(lockPC).then(checkpoint).then(publishPC).then(dropSlot).then(installSlot(b, unknown, 1))
    .then(checkpoint).then(crash)
    .then(check(outputs.contains({ h: 0, r: 0, v: 1, kind: 0 }) and vol.lv == 1 and
      vol.refs.get(0).hdr.v == 2 and localNonEquivocation and inductive))
  run cannotReissuePCFromReusedSlotTest = publishedPCSurvivesSlotReuseTest.then(lockPC).fail()
  run decisionStaysPinnedAcrossSlotReplacementTest = init.then(pinOld(a, unknown, 0, 0, 0))
    .then(freshCopy(1, yes)).then(decide).then(checkpoint).then(publishDecision)
    .then(installSlot(b, yes, 1)).then(checkpoint).then(publishDecision)
    .then(check(vol.decided == 1 and vol.refs.get(0).hdr.v == 2 and localNonEquivocation and inductive))
}

module retention_generation_control {
  import retention(MAX_H = 1, MAX_R = 1, MAX_GEN = 4, MAX_BIRTH = 6,
    CHECK_GENERATION = false, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).* from "./retention"
  action check(ok: bool): bool = all { assert(ok), stutter }
  pure val a = header(0, 0, 1, 0)
  pure val t: Tag = { h: 0, hdr: a, gen: 1, birth: 1 }
  run removingGenerationExposesToyABA_Test = init.then(installSlot(a, unknown, 0))
    .then(checkpoint).then(exportTag(0)).then(dropSlot).then(installSlot(a, unknown, 0))
    .then(callback(t, yes, 0)).then(check(not(noCallbackABA)))
}
module retention_fence_control {
  import retention(MAX_H = 1, MAX_R = 1, MAX_GEN = 4, MAX_BIRTH = 6,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = false, PROTECT_INTENT = true).* from "./retention"
  action check(ok: bool): bool = all { assert(ok), stutter }
  pure val a = header(0, 0, 1, 0)
  pure val t: Tag = { h: 0, hdr: a, gen: 1, birth: 1 }
  run removingPublicationFenceExposesToyABA_Test = init.then(installSlot(a, unknown, 0))
    .then(exportTag(0)).then(crash).then(installSlot(a, unknown, 0))
    .then(callback(t, yes, 0)).then(check(not(noCallbackABA)))
}
