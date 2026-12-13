// Deterministic witnesses and abstract invariant-candidate controls only.
module retention_combined_direct_small_tests {
  import retention_combined_direct_small(MAX_H = 0, MAX_R = 1, MAX_GEN = 3, MAX_BIRTH = 3,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).* from "./retention_combined_direct_small"
  pure val a = header(0, 0, 1, 0)
  pure val b = header(0, 0, 2, 0)
  action check(ok: bool): bool = all { assert(ok), stutter }
  run allThreeBodyRolesTest = init.then(installSlot(a, yes, 0)).then(pinExisting(1, 0, 0))
    .then(dropSlot).then(installSlot(b, unknown, 1))
    .then(pinOld(header(0, 0, 3, 1), unknown, 2, 1, 0))
    .then(check(proof and freeBodies(vol).size() == 0 and freeRegions(vol).size() == 2))
  run oldPendingCallbackAfterRoundAndCrashTest = init.then(pinOld(a, unknown, 0, 0, 0))
    .then(checkpoint).then(exportTag(2)).then(nextRound(1, 1)).then(checkpoint).then(crash)
    .then(callback({ h: 0, hdr: a, gen: 1, birth: 1 }, yes, 2))
    .then(decide).then(checkpoint).then(publishDecision)
    .then(check(proof and vol.r == 1 and vol.decided == 1 and outputs.size() == 1))
  run reusedExactHeaderGetsNewLifetimeTest = init.then(installSlot(a, unknown, 0))
    .then(checkpoint).then(exportTag(0)).then(dropSlot).then(installSlot(a, unknown, 0))
    .then(check(proof and vol.refs.get(0).gen == 2 and vol.refs.get(0).birth == 2))
  run delayedOldCallbackRejectedTest = reusedExactHeaderGetsNewLifetimeTest
    .then(callback({ h: 0, hdr: a, gen: 1, birth: 1 }, yes, 0)).fail()
  run pcPublicationThenCompetingCurrentSlotTest = init.then(installSlot(a, yes, 0))
    .then(pinExisting(1, 0, 0)).then(lockPC).then(checkpoint).then(publishPC)
    .then(nextRound(1, 0)).then(installSlot(header(0, 1, 2, 1), yes, 1))
    .then(check(proof and vol.refs.get(1).hdr.v == 1 and vol.refs.get(0).hdr.v == 2))
  run stagedIntentCheckpointCrashCompletionTest = init.then(stageProposal(2, 0))
    .then(check(proof and vol.intent.birth == 1 and vol.bodies.get(0).gen == 0))
    .then(checkpoint).then(crash).then(completeProposal)
    .then(check(proof and vol.refs.get(0).hdr.v == 2 and vol.refs.get(0).gen == 1))
}

module retention_combined_direct_small_candidate_controls {
  import retention_combined_direct_small(MAX_H = 0, MAX_R = 1, MAX_GEN = 3, MAX_BIRTH = 3,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).* from "./retention_combined_direct_small"
  action check(ok: bool): bool = all { assert(ok), stutter }
  // A well-typed arbitrary-start output/image mismatch exposes missing
  // candidate strengthening; its unreachability is not established here.
  action weakPCState = {
    val hd = header(0, 0, 2, 0)
    val c = cert(0, 0, 2, 0, 0)
    val p = attach(attach(allocate(fresh(0), 0, hd, yes, 1), 0, 0), 1, 0)
    val x = { ...p, certs: p.certs.set(0, c), crefs: p.crefs.set(1, { i: 0, digest: c }),
      vr: 0, lr: 0, lv: 2, pc: 2 }
    all { vol' = x, dur' = x, birth' = 1, tags' = Set(), callbackOK' = true,
      outputs' = Set({ h: 0, r: 0, v: 1, kind: 0 }) }
  }
  run missingOutputImageLinkTest = weakPCState.then(check(weakProof and not(proof))).then(publishPC)
    .then(check(not(weakProof) and not(localNonEquivocation)))
  action zeroBirthIntentState = {
    val x = fresh(0)
    val y = { ...x, bodies: x.bodies.set(0,
      { hdr: header(0, 0, 1, 0), gen: 0, birth: 0, status: yes }) }
    val z = { ...y, intent: refAt(y, 0) }
    all { vol' = z, dur' = z, birth' = 0, tags' = Set(), outputs' = Set(), callbackOK' = true }
  }
  run missingIntentBirthBoundTest = zeroBirthIntentState.then(check(weakProof and not(proof))).then(completeProposal)
    .then(check(not(weakProof)))
}
