// Exhaustive finite factorization checks plus independent out-of-range controls.
module retention_combined_direct_full_encoding_tests {
  import retention_combined_direct_full(MAX_H = 1, MAX_R = 1, MAX_GEN = 4, MAX_BIRTH = 6,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).* from "./retention_combined_direct_full"
  action check(ok: bool): bool = all { assert(ok), stutter }
  pure def mkTag(h: int, hd: Header, g: int, b: int): Tag = { h: h, hdr: hd, gen: g, birth: b }
  pure val extendedHeaders = tuples((-1).to(2), (-1).to(2), 0.to(4), 0.to(2))
    .map(t => header(t._1, t._2, t._3, t._4))
  pure val extendedTags = tuples((-1).to(2), extendedHeaders, 0.to(5), 0.to(7))
    .map(t => mkTag(t._1, t._2, t._3, t._4))
  run tagFactorizationTest = init.then(check(extendedTags.forall(t =>
    typedTag(t) == tagDomain.contains(t))))
  pure val extendedOutputs = tuples((-1).to(2), (-1).to(2), 0.to(4), (-1).to(2))
    .map(t => { h: t._1, r: t._2, v: t._3, kind: t._4 })
  run outputFactorizationTest = init.then(check(extendedOutputs.forall(o =>
    typedOutput(o) == outputDomain.contains(o))))
  run domainCardinalityTest = init.then(check(tagDomain.size() == 576 and outputDomain.size() == 24))
  run semanticFilterAgreesAtRealInitTest = init.then(check(proof and
    semanticInvAt(vol, dur, birth, tags, outputs, callbackOK)))
  action unusedGarbageInit = {
    val a: Ref = { i: -1, hdr: header(-1, 1, 3, 1), gen: 4, birth: 6 }
    val x = { ...fresh(0),
      bodies: slots.mapBy(_ => { hdr: header(-1, 1, 3, 1), gen: 4, birth: 6, status: yes }),
      certs: regions.mapBy(_ => cert(-1, 1, 3, 2, 1)),
      refs: roles.mapBy(_ => a), intent: a,
      crefs: roles.mapBy(_ => { i: -1, digest: cert(-1, 1, 3, 2, 1) }) }
    all { vol' = x, dur' = fresh(0), birth' = 0, tags' = Set(), outputs' = Set(), callbackOK' = true }
  }
  run unusedPayloadsRemainIndependentTest = unusedGarbageInit.then(check(proof and
    semanticInvAt(vol, dur, birth, tags, outputs, callbackOK) and vol != dur))
}
module retention_combined_direct_small_encoding_tests {
  import retention_combined_direct_small(MAX_H = 0, MAX_R = 1, MAX_GEN = 3, MAX_BIRTH = 3,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).* from "./retention_combined_direct_small"
  action check(ok: bool): bool = all { assert(ok), stutter }
  pure def mkTag(h: int, hd: Header, g: int, b: int): Tag = { h: h, hdr: hd, gen: g, birth: b }
  pure val extendedHeaders = tuples((-1).to(1), (-1).to(2), 0.to(4), 0.to(2))
    .map(t => header(t._1, t._2, t._3, t._4))
  pure val extendedTags = tuples((-1).to(1), extendedHeaders, 0.to(4), 0.to(4))
    .map(t => mkTag(t._1, t._2, t._3, t._4))
  run tagFactorizationTest = init.then(check(extendedTags.forall(t =>
    typedTag(t) == tagDomain.contains(t))))
  pure val extendedOutputs = tuples((-1).to(1), (-1).to(2), 0.to(4), (-1).to(2))
    .map(t => { h: t._1, r: t._2, v: t._3, kind: t._4 })
  run outputFactorizationTest = init.then(check(extendedOutputs.forall(o =>
    typedOutput(o) == outputDomain.contains(o))))
  run domainCardinalityTest = init.then(check(tagDomain.size() == 108 and outputDomain.size() == 12))
  run semanticFilterAgreesAtRealInitTest = init.then(check(proof and
    semanticInvAt(vol, dur, birth, tags, outputs, callbackOK)))
}
