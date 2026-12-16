// Sound conjunct decomposition, all checked from the COMPLETE arbitraryInit.
// Every preservation query uses the unchanged original step, without any new guard.
// Only a completed check of ALL six components establishes candidate closure.
module retention_combined_direct_conjunct_full {
  import retention_combined_direct_full(MAX_H = 1, MAX_R = 1, MAX_GEN = 4, MAX_BIRTH = 6,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).* from "./retention_combined_direct_full"
  val shapePart = all {
    typedImage(vol), typedImage(dur), birth.in(0.to(6)),
    tags.forall(t => typedTag(t)), outputs.forall(o => typedOutput(o)),
  }
  val referencePart = wf(vol, birth) and wf(dur, birth)
  val tagPart = tags.forall(t => t.birth <= birth and tagImage(vol, t) and tagImage(dur, t))
  val callbackPart = callbackOK
  val outputPart = all {
    validOutputs, localNonEquivocation,
    imageStrength(vol, birth, outputs), imageStrength(dur, birth, outputs),
  }
  val orderPart = vol.h >= dur.h and (vol.h == dur.h implies vol.r >= dur.r)
  val shapeAtom = shapePart == true
  val referenceAtom = referencePart == true
  val tagAtom = tagPart == true
  val callbackAtom = callbackPart == true
  val outputAtom = outputPart == true
  val orderAtom = orderPart == true
  val decomposedProof = shapePart and referencePart and tagPart and callbackPart and outputPart and orderPart
  val decompositionAtom = (proof == decomposedProof) == true
  val callbackAndOutputAtom = (noCallbackABA and validOutputs and localNonEquivocation) == true
  val safetyAtom = safety == true

  // The same sound phase construction avoids a redundant State0 part query.
  var didStep: bool
  action monitorInit = all { arbitraryInit, didStep' = false }
  action monitorRealInit = all { init, didStep' = false }
  action monitorStep = all { step, didStep' = true }
  action monitorStutter = all { stutter, didStep' = didStep }
  val monitoredCallbackAtom = (not(didStep) or callbackAtom) == true
  val monitoredOutputAtom = (not(didStep) or outputAtom) == true
  action check(ok: bool): bool = all { assert(ok), monitorStutter }
  run decompositionAtRealInitTest = monitorRealInit.then(check(proof and decomposedProof and decompositionAtom))
  run unchangedStepKeepsDecompositionIdentityTest = monitorRealInit.then(monitorStep)
    .then(check(didStep and proof and decompositionAtom and monitoredCallbackAtom and monitoredOutputAtom))
  action brokenMonitorInit = all {
    vol' = fresh(0), dur' = fresh(0), birth' = 0,
    tags' = Set(), outputs' = Set(), callbackOK' = false, didStep' = false,
  }
  run phaseRejectsBadSuccessorTest = brokenMonitorInit.then(check(not(didStep) and not(proof) and monitoredCallbackAtom))
    .then(monitorStep).then(check(didStep and not(monitoredCallbackAtom)))
}
