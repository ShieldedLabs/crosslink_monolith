module boundary_tests {
  import engine(WEIGHTS = Map(0 -> 2, 1 -> 3, 2 -> 2, 3 -> 2), FAULTY = Set(0),
    MAX_ROUND = 3, VALUES = Set(1, 2, 3), VALID = Set(1, 2)).* from "./engine"
  action check(ok: bool): bool = all { assert(ok), stutter }

  run byzantineProposerViewsReachableTest = init
    .then(deliverHeader(1, header(0, 1, -1), false, 1))
    .then(deliverHeader(2, header(0, 2, -1), false, 1))
    .then(deliverHeader(3, header(0, 3, -1), false, 2))
    .then(castPV(1, false)).then(castPV(2, false)).then(castPV(3, false))
    .then(check(nodes.get(1).ownPV == 1 and nodes.get(2).ownPV == 2 and nodes.get(3).ownPV == nil and safety))

  run exactThresholdsTest = init.then(check(
    not(witness(Set(1))) and not(quorum(Set(0, 2, 3))) and quorum(Set(0, 1, 2))))

  run byzantineProposalCanStillDecideTest = init
    .then(deliverHeader(1, header(0, 1, -1), false, 1))
    .then(deliverHeader(2, header(0, 1, -1), false, 1))
    .then(castPV(1, false)).then(castPV(2, false))
    .then(deliverCertificate(1, 0, prevote, 1)).then(polka(1))
    .then(deliverCertificate(2, 0, prevote, 1)).then(polka(2))
    .then(receiveDecision(3, header(0, 1, -1), 1)).then(decide(3))
    .then(check(someDecision and safety))

  run signatureByteIdentityIsNotSemanticIdentityTest = init
    .then(deliverHeader(1, header(0, 1, -1), false, 0))
    .then(deliverHeader(1, { ...header(0, 1, -1), salt: 1 }, false, 0))
    .then(check(nodes.get(1).slot.salt == 0 and safety))

  run invalidBodyNeverGetsHonestNonnilVoteTest = init
    .then(deliverHeader(1, header(0, 3, -1), false, 0))
    .then(validate(1, 2)).then(castPV(1, false))
    .then(check(nodes.get(1).ownPV == nil and not(certificate(0, prevote, 3)) and safety))
}
