// Deterministic reachable traces and local receive-rule unit checks.
module engine_tests {
  import engine(WEIGHTS = Map(0 -> 1, 1 -> 1, 2 -> 1, 3 -> 1), FAULTY = Set(3),
    MAX_ROUND = 3, VALUES = Set(1, 2, 3), VALID = Set(1, 2)).* from "./engine"
  action check(ok: bool): bool = all { assert(ok), stutter }

  run quorumReady = init.then(publish(0, 1))
    .then(deliverHeader(1, header(0, 1, -1), false, 1))
    .then(deliverHeader(2, header(0, 1, -1), false, 1))
    .then(castPV(0, false)).then(castPV(1, false)).then(castPV(2, false))
  run decisionReady = quorumReady
    .then(deliverCertificate(0, 0, prevote, 1)).then(polka(0))
    .then(deliverCertificate(1, 0, prevote, 1)).then(polka(1))
    .then(deliverCertificate(2, 0, prevote, 1)).then(polka(2))

  run allDecideTest = decisionReady
    .then(deliverCertificate(0, 0, precommit, 1)).then(pinRow(0)).then(decide(0))
    .then(receiveDecision(1, header(0, 1, -1), 1)).then(decide(1))
    .then(receiveDecision(2, header(0, 1, -1), 1)).then(decide(2))
    .then(check(allDecided and safety))

  // Guard-hoisting regression: the arbitrary-frame driver has no enabled
  // receive when all correct nodes decided, without enumerating every packet.
  run decidedFrameIsDisabledTest = allDecideTest.then(arbitraryFrame).fail()

  run oldDecisionAfterAdvanceAndCrashTest = decisionReady
    .then(deliverCertificate(2, 0, precommit, 1)).then(timeoutRound(2)).then(recover(2))
    .then(receiveDecision(2, header(0, 1, -1), 0))
    .then(check(nodes.get(2).round == 1 and nodes.get(2).decision == nil))
    .then(validatePending(2, 1)).then(decide(2))
    .then(check(nodes.get(2).decision == 1 and safety))

  run latePolkaAfterNilPrecommitTest = quorumReady.then(nilPC(0))
    .then(deliverCertificate(0, 0, prevote, 1)).then(polka(0))
    .then(check(lateVC and nodes.get(0).lockRound == -1 and nodes.get(0).ownPC == nil and safety))

  run pendingDoesNotDecideUntilValidTest = decisionReady
    .then(receiveDecision(2, header(0, 1, -1), 0))
    .then(check(nodes.get(2).hasPending and nodes.get(2).decision == nil))
    .then(receiveDecision(2, header(0, 1, -1), 1)).then(decide(2))
    .then(check(nodes.get(2).decision == 1 and safety))

  run sameFrameJumpThenMergeTest = decisionReady
    .then(deliverCertificate(1, 0, precommit, 1)).then(timeoutRound(1))
    .then(publish(1, 2)).then(castPV(1, false))
    .then(receiveVotes(2, List(vote(1, 1, prevote, 1), vote(3, 1, prevote, 1))))
    .then(check(nodes.get(2).round == 1 and nodes.get(2).pv.get(1) == 1 and nodes.get(2).pv.get(3) == 1 and safety))

  run futureFragmentsDoNotAccumulateTest = decisionReady
    .then(deliverCertificate(1, 0, precommit, 1)).then(timeoutRound(1))
    .then(receiveVotes(2, List(vote(1, 1, 0, nil))))
    .then(receiveVotes(2, List(vote(3, 1, 0, nil))))
    .then(check(nodes.get(2).round == 0 and safety))

  run equivocationReplacementRequiresSamePacketSupportTest = quorumReady
    .then(receiveVotes(0, List(vote(3, 0, prevote, 2))))
    .then(receiveVotes(0, List(vote(3, 0, prevote, 1))))
    .then(check(nodes.get(0).pv.get(3) == 2))
    .then(deliverCertificate(0, 0, prevote, 1))
    .then(check(nodes.get(0).pv.get(3) == 1 and safety))

  run duplicateSignerIsNotAQuorumTest = init
    .then(receiveVotes(0, List(vote(3, 0, prevote, 1), vote(3, 0, prevote, 1), vote(3, 0, prevote, 1))))
    .then(check(not(rowQuorum(nodes.get(0).pv, 1)) and safety))

  run crashKeepsOwnColumnsAndLockTest = decisionReady.then(recover(0))
    .then(check(nodes.get(0).pv.get(0) == 1 and nodes.get(0).pc.get(0) == 1 and
      nodes.get(0).lockValue == 1 and rowOccupied(nodes.get(0).pv) == Set(0) and safety))

  run nilDoesNotUnlockTest = decisionReady
    .then(deliverCertificate(0, 0, precommit, 1)).then(timeoutRound(0))
    .then(castPV(0, true)).then(nilPC(0))
    .then(check(nodes.get(0).lockValue == 1 and nodes.get(0).lockRound == 0 and safety))

  run formAAuthorizationSurvivesNewerVCAndCrashTest = decisionReady
    .then(deliverCertificate(1, 0, precommit, 1)).then(timeoutRound(1)).then(publish(1, 2))
    .then(castPV(1, false))
    .then(deliverCertificate(0, 0, precommit, 1)).then(timeoutRound(0))
    .then(deliverHeader(0, header(1, 1, 0), false, 1))
    .then(check(not(nodes.get(0).justified)))
    .then(deliverHeader(0, header(1, 1, 0), true, 1)).then(castPV(0, false))
    .then(deliverCertificate(0, 1, prevote, 1)).then(polka(0)).then(recover(0))
    .then(check(nodes.get(0).validRound == 1 and nodes.get(0).justified and safety))

  run formBCanLockAfterNilPrevoteWithoutOldJustificationTest = decisionReady
    .then(deliverCertificate(1, 0, precommit, 1)).then(timeoutRound(1)).then(publish(1, 2)).then(castPV(1, false))
    .then(deliverCertificate(0, 0, precommit, 1)).then(timeoutRound(0))
    .then(deliverHeader(0, header(1, 1, 0), true, 1)).then(castPV(0, false))
    .then(deliverCertificate(2, 1, prevote, 1))
    .then(deliverHeader(2, header(1, 1, 0), false, 1))
    .then(check(not(nodes.get(2).justified) and rowQuorum(nodes.get(2).pv, 1)))
    .then(castPV(2, true)).then(polka(2))
    .then(check(nodes.get(2).ownPV == nil and nodes.get(2).ownPC == 1 and safety))

  // Pure receive-rule checks deliberately use synthetic local records. They
  // check transformations, not reachability or extra authenticated signatures.
  run formBDoesNotJustifyOlderRoundTest = init.then(check({
    val n = enter(initialNode, 2, Set())
    val h = header(2, 1, 0)
    val currentPolka = List(vote(1, 2, prevote, 1), vote(2, 2, prevote, 1), vote(3, 2, prevote, 1))
    val merged = mergeHeader(mergePacket(0, n, currentPolka), h, true, false, 1)
    rowQuorum(merged.pv, 1) and not(merged.justified)
  }))
  run weightedCutAndOwnExclusionTest = init.then(check(
    jumpRound(0, initialNode, List(vote(0, 2, 0, nil), vote(3, 2, 0, nil))) == 0 and
    jumpRound(0, initialNode, List(vote(1, 1, 0, nil), vote(2, 2, 0, nil), vote(3, 2, 0, nil))) == 2))
  run mixedValuePrecommitsAreNotADecisionTest = init.then(check({
    val mixed = emptyRow.set(0, 1).set(1, 2).set(3, nil)
    quorum(rowOccupied(mixed)) and not(rowQuorum(mixed, 1)) and not(rowQuorum(mixed, 2))
  }))
  run supportedReplacementNegativeControlTest = init.then(check({
    val old = { ...initialNode, pv: emptyRow.set(3, 2) }
    val packet = List(vote(3, 0, prevote, 1))
    val repaired = mergeVote(0, old, packet.nth(0), packet)
    // A toy mutant overwrites without support; the expected-preservation check
    // distinguishes it. No production code or network traffic is involved.
    val mutant = { ...old, pv: old.pv.set(3, 1) }
    repaired.pv.get(3) == 2 and mutant.pv.get(3) != 2
  }))
}

module heavy_tests {
  import engine(WEIGHTS = Map(0 -> 7, 1 -> 1, 2 -> 1, 3 -> 1), FAULTY = Set(1, 2, 3),
    MAX_ROUND = 3, VALUES = Set(1, 2, 3), VALID = Set(1, 2)).* from "./engine"
  action check(ok: bool): bool = all { assert(ok), stutter }
  run loneCorrectHeavySignerDecidesTest = init.then(publish(0, 1)).then(castPV(0, false))
    .then(polka(0)).then(pinRow(0)).then(decide(0)).then(check(allDecided and safety))
}
