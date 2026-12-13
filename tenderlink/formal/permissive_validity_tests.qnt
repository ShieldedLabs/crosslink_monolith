// Reachable abstract traces; no Rust/node/network execution or invented authority.
module permissiveValidityCases {
  const TestWeights: int -> int
  import permissiveValidity(Weights = TestWeights,
    Faulty = Set(0), MaxRound = 4).* from "./permissive_validity"

  // Faulty leader 0 already has semantic headers at rounds 0 and 4. The two
  // correct supporters plus key 0 make real certificates; node 3 can abstain.
  run supportReady = init
    .then(header(1, makeHeader(0, 1, -1), false, 1)).then(check(checked))
    .then(header(2, makeHeader(0, 1, -1), false, 1)).then(check(checked))
    .then(pv(1, false)).then(check(checked))
    .then(pv(2, false)).then(check(checked))
  run decisionReady = supportReady
    .then(cert(1, 0, prevote, 1)).then(polka(1)).then(check(checked))
    .then(cert(2, 0, prevote, 1)).then(polka(2)).then(check(checked))

  run falseInvalidInitialReceiptVotesNilTest = init
    .then(header(3, makeHeader(0, 1, -1), false, 2)).then(check(checked))
    .then(pv(3, false)).then(check(checked))
    .then(check(nodes.get(3).status == 2 and nodes.get(3).ownPV == nil))

  run falseInvalidSlotCallbackVotesNilTest = init
    .then(header(3, makeHeader(0, 1, -1), false, 0)).then(check(checked))
    .then(callback(3, 2)).then(check(checked))
    .then(pv(3, false)).then(check(checked))
    .then(check(nodes.get(3).status == 2 and nodes.get(3).ownPV == nil))

  // #521: a no is not final. Asking again may answer Valid.
  run reaskedSlotCallbackUpgradesNoTest = init
    .then(header(3, makeHeader(0, 1, -1), false, 2)).then(check(checked))
    .then(callback(3, 2)).then(check(checked))
    .then(callback(3, 1)).then(check(checked))
    .then(check(nodes.get(3).status == 1))

  // #521: nil prevote on an early no; the re-asked Valid still locks (line 36).
  run nilOnNoThenReaskedValidLocksTest = supportReady
    .then(header(3, makeHeader(0, 1, -1), false, 2)).then(check(checked))
    .then(pv(3, false)).then(check(checked))
    .then(check(nodes.get(3).ownPV == nil))
    .then(cert(3, 0, prevote, 1)).then(check(checked))
    .then(polka(3)).fail()

  run nilOnNoThenReaskedValidLocksAfterCallbackTest = supportReady
    .then(header(3, makeHeader(0, 1, -1), false, 2)).then(check(checked))
    .then(pv(3, false)).then(check(checked))
    .then(cert(3, 0, prevote, 1)).then(check(checked))
    .then(callback(3, 1)).then(check(checked))
    .then(polka(3)).then(check(checked))
    .then(check(nodes.get(3).lockRound == 0 and nodes.get(3).lockValue == 1 and
      nodes.get(3).ownPC == 1))

  run callbackCannotAnswerUnansweredTest = init
    .then(header(3, makeHeader(0, 1, -1), false, 2))
    .then(callback(3, 0)).fail()

  run determinateValidSlotCallbackCannotInvalidateTest = init
    .then(header(3, makeHeader(0, 1, -1), false, 1))
    .then(callback(3, 2)).fail()

  run exactDifferentHeaderUpgradesWithoutAdoptionTest = init
    .then(header(3, makeHeader(0, 1, -1), false, 2)).then(check(checked))
    .then(header(3, saltedHeader(0, 1, -1, 1), false, 1)).then(check(checked))
    .then(check(nodes.get(3).status == 1 and nodes.get(3).slot.salt == 0 and
      nodes.get(3).slot.round == 0 and not(nodes.get(3).justified)))
    .then(pv(3, false)).then(check(checked))
    .then(check(nodes.get(3).ownPV == 1))

  run futureHeaderUpgradesWithoutAdoptionTest = init
    .then(header(3, makeHeader(0, 1, -1), false, 2)).then(check(checked))
    .then(header(3, makeHeader(4, 1, -1), false, 1)).then(check(checked))
    .then(check(nodes.get(3).status == 1 and nodes.get(3).round == 0 and
      nodes.get(3).slot == makeHeader(0, 1, -1) and not(nodes.get(3).justified)))

  run futureHeaderDoesNotInventFormATest = init
    .then(header(3, makeHeader(0, 1, -1), false, 2))
    .then(header(3, makeHeader(4, 1, 0), true, 1)).fail()

  run noCertificateDECIsDisabledTest = init
    .then(receiveDEC(3, makeHeader(0, 1, -1), 2)).fail()

  run falseInvalidPendingReceiptBlocksDecisionTest = decisionReady
    .then(receiveDEC(3, saltedHeader(0, 1, -1, 1), 2)).then(check(checked))
    .then(check(nodes.get(3).hasPending and nodes.get(3).pendingStatus == 2))
    .then(decide(3)).fail()

  run falseInvalidPendingCallbackBlocksDecisionTest = decisionReady
    .then(receiveDEC(3, makeHeader(0, 1, -1), 0)).then(check(checked))
    .then(pendingCallback(3, 2)).then(check(checked))
    .then(check(nodes.get(3).pendingStatus == 2))
    .then(decide(3)).fail()

  run noPendingBlocksDecisionUntilReaskedTest = decisionReady
    .then(receiveDEC(3, makeHeader(0, 1, -1), 2)).then(check(checked))
    .then(decide(3)).fail()

  run reaskedPendingCallbackThenDecidesTest = decisionReady
    .then(receiveDEC(3, makeHeader(0, 1, -1), 2)).then(check(checked))
    .then(pendingCallback(3, 1)).then(check(checked))
    .then(decide(3)).then(check(checked))
    .then(check(nodes.get(3).decision == 1))

  run falseInvalidPendingThenSeparateValidCopyDecidesTest = decisionReady
    .then(receiveDEC(3, makeHeader(0, 1, -1), 0)).then(check(checked))
    .then(pendingCallback(3, 2)).then(check(checked))
    .then(header(3, makeHeader(4, 1, -1), false, 1)).then(check(checked))
    .then(check(nodes.get(3).pendingStatus == 1 and not(nodes.get(3).hasSlot)))
    .then(decide(3)).then(check(checked))
    .then(check(nodes.get(3).decision == 1))

  run invalidPendingReceiptThenSeparateValidCopyDecidesTest = decisionReady
    .then(receiveDEC(3, makeHeader(0, 1, -1), 2)).then(check(checked))
    .then(header(3, saltedHeader(0, 1, -1, 1), false, 1)).then(check(checked))
    .then(decide(3)).then(check(checked))
    .then(check(nodes.get(3).decision == 1))

  run existingPendingDECResolvesSlotWithoutAdoptingHeaderTest = decisionReady
    .then(header(3, makeHeader(0, 1, -1), false, 2)).then(check(checked))
    .then(receiveDEC(3, makeHeader(0, 1, -1), 2)).then(check(checked))
    .then(receiveDEC(3, saltedHeader(0, 1, -1, 1), 1)).then(check(checked))
    .then(check(nodes.get(3).status == 1 and nodes.get(3).pendingStatus == 1 and
      nodes.get(3).slot.salt == 0 and nodes.get(3).pending.salt == 0))
    .then(decide(3)).then(check(checked))

  run exactRetainedSlotInstallDoesNotDowngradeTest = decisionReady
    .then(header(3, makeHeader(0, 1, -1), false, 1)).then(check(checked))
    .then(receiveDEC(3, makeHeader(0, 1, -1), 2)).then(check(checked))
    .then(check(nodes.get(3).status == 1 and nodes.get(3).pendingStatus == 1))
    .then(decide(3)).then(check(checked))

  run pendingValidCallbackResolvesInvalidSlotTest = decisionReady
    .then(header(3, makeHeader(0, 1, -1), false, 2)).then(check(checked))
    .then(receiveDEC(3, saltedHeader(0, 1, -1, 1), 0)).then(check(checked))
    .then(pendingCallback(3, 1)).then(check(checked))
    .then(check(nodes.get(3).status == 1 and nodes.get(3).pendingStatus == 1))
    .then(decide(3)).then(check(checked))

  run slotValidCallbackResolvesInvalidPendingTest = decisionReady
    .then(header(3, makeHeader(0, 1, -1), false, 0)).then(check(checked))
    .then(receiveDEC(3, saltedHeader(0, 1, -1, 1), 2)).then(check(checked))
    .then(callback(3, 1)).then(check(checked))
    .then(check(nodes.get(3).status == 1 and nodes.get(3).pendingStatus == 1))
    .then(decide(3)).then(check(checked))

  run lockedNextRound = decisionReady
    .then(cert(1, 0, precommit, 1)).then(enterNext(1)).then(check(checked))
    .then(cert(2, 0, precommit, 1)).then(enterNext(2)).then(check(checked))
    .then(publish(1, 1)).then(check(checked))
    .then(header(2, makeHeader(1, 1, 0), true, 2)).then(check(checked))

  run falseInvalidRetainsLockThroughNilAndRecoveryTest = lockedNextRound
    .then(pv(2, false)).then(check(checked))
    .then(nilPC(2)).then(check(checked))
    .then(recover(2)).then(check(checked))
    .then(check(nodes.get(2).ownPV == nil and nodes.get(2).lockRound == 0 and
      nodes.get(2).lockValue == 1 and nodes.get(2).status == 2))

  run oldHeaderUpgradesCurrentSlotWithoutAdoptionTest = lockedNextRound
    .then(header(2, makeHeader(0, 1, -1), false, 1)).then(check(checked))
    .then(check(nodes.get(2).status == 1 and nodes.get(2).slot == makeHeader(1, 1, 0) and
      nodes.get(2).justified and nodes.get(2).round == 1 and
      nodes.get(2).lockRound == 0 and nodes.get(2).lockValue == 1))
    .then(pv(2, false)).then(check(checked))
    .then(check(nodes.get(2).ownPV == 1))

  run unrelatedValidBodyDoesNotResolveTest = init
    .then(header(3, makeHeader(0, 1, -1), false, 2)).then(check(checked))
    .then(header(3, makeHeader(4, 2, -1), false, 1)).then(check(checked))
    .then(check(nodes.get(3).status == 2 and nodes.get(3).slot.value == 1))

  run objectivelyInvalidBodyCannotReceiveValidTest = init
    .then(header(3, makeHeader(0, 3, -1), false, 1)).fail()

  run objectivelyInvalidBodyCannotCallbackValidTest = init
    .then(header(3, makeHeader(0, 3, -1), false, 0)).then(check(checked))
    .then(callback(3, 1)).fail()

  run objectivelyInvalidBodyVotesNilAndCannotDecideTest = init
    .then(header(3, makeHeader(0, 3, -1), false, 2)).then(check(checked))
    .then(pv(3, false)).then(check(checked))
    .then(check(nodes.get(3).ownPV == nil and nodes.get(3).decision == nil))
    .then(decide(3)).fail()

  run futureAuthenticatedFormAResolvesButDoesNotAuthorizeSlotTest = decisionReady
    .then(header(3, makeHeader(0, 1, -1), false, 2)).then(check(checked))
    .then(header(3, makeHeader(4, 1, 0), true, 1)).then(check(checked))
    .then(check(nodes.get(3).status == 1 and nodes.get(3).slot == makeHeader(0, 1, -1) and
      not(nodes.get(3).justified) and nodes.get(3).lockRound == -1))

  run exactDECInstallValidCopyResolvesInvalidSlotTest = decisionReady
    .then(header(3, makeHeader(0, 1, -1), false, 2)).then(check(checked))
    .then(receiveDEC(3, makeHeader(0, 1, -1), 1)).then(check(checked))
    .then(check(nodes.get(3).status == 1 and nodes.get(3).pendingStatus == 1))
    .then(decide(3)).then(check(checked))

  run falseInvalidAfterValidCannotDowngradeTest = init
    .then(header(3, makeHeader(0, 1, -1), false, 1)).then(check(checked))
    .then(header(3, makeHeader(0, 1, -1), false, 2)).then(check(checked))
    .then(check(nodes.get(3).status == 1))

  // Explicit exports for continuations: imported names are not transitively
  // re-exported by Quint. These actions refer to THIS prefix's wrapper state.
  action certifiedPrefixCheck = check(checked and
    nodes.get(1).lockRound == 0 and nodes.get(1).lockValue == 1 and
    nodes.get(2).lockRound == 0 and nodes.get(2).lockValue == 1 and nodes.get(3).decision == 1)
  action checkedContinuationStep = step.then(check(checked))
}
module permissiveValidityTests {
  import permissiveValidityCases(TestWeights = Map(0 -> 1, 1 -> 1, 2 -> 1, 3 -> 1)).*
}
module permissiveValidityWeightedTests {
  import permissiveValidityCases(TestWeights = Map(0 -> 2, 1 -> 3, 2 -> 2, 3 -> 2)).*
}
