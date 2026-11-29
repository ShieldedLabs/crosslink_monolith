// Proof-only phase monitor. Neither imported arbitraryInit nor step is changed.
// Projecting away didStep gives every Inv-state and every original transition.
// At depth one monitorProof is precisely Inv => [unchanged step] Inv'.
module retention_combined_monitor_full {
  import retention_combined_leaf(MAX_H = 1, MAX_R = 1, MAX_GEN = 4, MAX_BIRTH = 6,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).* from "./retention_combined_leaf"
  var didStep: bool
  action monitorInit = all { arbitraryInit, didStep' = false }
  action monitorRealInit = all { init, didStep' = false }
  action monitorStep = all { step, didStep' = true }
  action monitorStutter = all { stutter, didStep' = didStep }
  val monitorProof = (not(didStep) or proofAtom) == true

  // Tests only: this deliberately violates Inv, not the operational initializer.
  action brokenMonitorInit = all {
    vol' = fresh(0), dur' = fresh(0), birth' = 0,
    tags' = Set(), outputs' = Set(), callbackOK' = false, didStep' = false,
  }
  action check(ok: bool): bool = all { assert(ok), monitorStutter }
  run phaseStartsFalseTest = monitorRealInit.then(check(not(didStep) and proof and monitorProof))
  run originalStepSetsPhaseTest = monitorRealInit.then(monitorStep)
    .then(check(didStep and proof and monitorProof))
  // Every original step preserves callbackOK=false: no monitor escape at State 1.
  run badSuccessorDetectedTest = brokenMonitorInit.then(check(not(didStep) and not(proof) and monitorProof))
    .then(monitorStep).then(check(didStep and not(proof) and not(monitorProof)))
}

module retention_combined_monitor_small {
  import retention_combined_small(MAX_H = 0, MAX_R = 1, MAX_GEN = 3, MAX_BIRTH = 3,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).* from "./retention_combined_small"
  var didStep: bool
  action monitorInit = all { arbitraryInit, didStep' = false }
  action monitorRealInit = all { init, didStep' = false }
  action monitorStep = all { step, didStep' = true }
  action monitorStutter = all { stutter, didStep' = didStep }
  val monitorProof = (not(didStep) or proofAtom) == true

  action brokenMonitorInit = all {
    vol' = fresh(0), dur' = fresh(0), birth' = 0,
    tags' = Set(), outputs' = Set(), callbackOK' = false, didStep' = false,
  }
  action check(ok: bool): bool = all { assert(ok), monitorStutter }
  run phaseStartsFalseTest = monitorRealInit.then(check(not(didStep) and proof and monitorProof))
  run originalStepSetsPhaseTest = monitorRealInit.then(monitorStep)
    .then(check(didStep and proof and monitorProof))
  run badSuccessorDetectedTest = brokenMonitorInit.then(check(not(didStep) and not(proof) and monitorProof))
    .then(monitorStep).then(check(didStep and not(proof) and not(monitorProof)))
}
