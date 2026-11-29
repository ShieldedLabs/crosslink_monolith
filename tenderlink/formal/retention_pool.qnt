// Small inductive noninterference lemma underlying retention.qnt.
// Physical contents are symbolic identity tokens, not actual byte lengths.
module retention_pool {
  const N: int
  const K: int
  const RESERVE: bool
  pure val positions = 0.to(N - 1)
  pure val roles = 0.to(K - 1)
  pure val ids = Set(0, 1, 2, 3)
  pure val refDomain = positions.union(Set(-1))
  var contents: int -> int
  var refs: int -> int
  var expected: int -> int // ghost snapshots fixed when the role attaches
  var intent: int
  var intentExpected: int
  // A checkpoint is a whole independent old-or-new image. A retained checkpoint
  // is not a second set of pointers into mutable working backing storage.
  var savedContents: int -> int
  var savedRefs: int -> int
  var savedExpected: int -> int
  var savedIntent: int
  var savedIntentExpected: int

  def used(i: int): bool = roles.exists(k => refs.get(k) == i) or (RESERVE and intent == i)
  val free = positions.filter(i => not(used(i)))
  action init = all {
    contents' = positions.mapBy(_ => 0), refs' = roles.mapBy(_ => -1), expected' = roles.mapBy(_ => 0),
    intent' = -1, intentExpected' = 0,
    savedContents' = positions.mapBy(_ => 0), savedRefs' = roles.mapBy(_ => -1), savedExpected' = roles.mapBy(_ => 0),
    savedIntent' = -1, savedIntentExpected' = 0,
  }
  action keepSaved = all { savedContents' = savedContents, savedRefs' = savedRefs,
    savedExpected' = savedExpected, savedIntent' = savedIntent, savedIntentExpected' = savedIntentExpected }
  action write(i: int, id: int): bool = all {
    free.contains(i), contents' = contents.set(i, id), refs' = refs, expected' = expected,
    intent' = intent, intentExpected' = intentExpected, keepSaved,
  }
  action attach(k: int, i: int): bool = all {
    contents' = contents, refs' = refs.set(k, i), expected' = expected.set(k, contents.get(i)),
    intent' = intent, intentExpected' = intentExpected, keepSaved,
  }
  action drop(k: int): bool = all {
    contents' = contents, refs' = refs.set(k, -1), expected' = expected.set(k, 0),
    intent' = intent, intentExpected' = intentExpected, keepSaved,
  }
  action reserve(i: int): bool = all {
    intent == -1, free.contains(i), contents' = contents, refs' = refs, expected' = expected,
    intent' = i, intentExpected' = contents.get(i), keepSaved,
  }
  action finish(k: int): bool = all {
    intent >= 0, contents' = contents, refs' = refs.set(k, intent), expected' = expected.set(k, intentExpected),
    intent' = -1, intentExpected' = 0, keepSaved,
  }
  action checkpoint = all {
    contents' = contents, refs' = refs, expected' = expected, intent' = intent, intentExpected' = intentExpected,
    savedContents' = contents, savedRefs' = refs, savedExpected' = expected,
    savedIntent' = intent, savedIntentExpected' = intentExpected,
  }
  action crash = all {
    contents' = savedContents, refs' = savedRefs, expected' = savedExpected,
    intent' = savedIntent, intentExpected' = savedIntentExpected, keepSaved,
  }
  action stutter = all {
    contents' = contents, refs' = refs, expected' = expected, intent' = intent, intentExpected' = intentExpected, keepSaved,
  }
  action step = any {
    { nondet i = positions.oneOf(); nondet k = roles.oneOf(); nondet id = ids.oneOf();
      any { write(i, id), attach(k, i), drop(k), reserve(i), finish(k) } },
    checkpoint, crash, stutter,
  }
  val typed = all {
    contents.in(positions.setOfMaps(ids)), refs.in(roles.setOfMaps(refDomain)), expected.in(roles.setOfMaps(ids)),
    intent.in(refDomain), intentExpected.in(ids),
    savedContents.in(positions.setOfMaps(ids)), savedRefs.in(roles.setOfMaps(refDomain)), savedExpected.in(roles.setOfMaps(ids)),
    savedIntent.in(refDomain), savedIntentExpected.in(ids),
  }
  val coherent = all {
    roles.forall(k => refs.get(k) == -1 or contents.get(refs.get(k)) == expected.get(k)),
    intent == -1 or contents.get(intent) == intentExpected,
    roles.forall(k => savedRefs.get(k) == -1 or savedContents.get(savedRefs.get(k)) == savedExpected.get(k)),
    savedIntent == -1 or savedContents.get(savedIntent) == savedIntentExpected,
  }
  // With K active certificate roles and N=K+1 regions, a staging region always
  // exists. The body pool makes no availability claim while intent is reserved.
  val spare = N <= K or intent >= 0 or free.size() >= N - K
  val safety = coherent and spare
  val inductive = typed and safety
  action check(ok: bool): bool = all { assert(ok), stutter }
}
module retention_body_pool {
  import retention_pool(N = 3, K = 3, RESERVE = true).*
  run arbitraryReusePreservesPinnedTest = init.then(write(0, 1)).then(attach(1, 0))
    .then(write(1, 2)).then(attach(0, 1)).then(drop(0)).then(write(1, 3))
    .then(check(contents.get(0) == 1 and expected.get(1) == 1 and inductive))
}
module retention_cert_pool {
  import retention_pool(N = 4, K = 3, RESERVE = true).*
  run threeRolesLeaveFourthRegionTest = init.then(attach(0, 0)).then(attach(1, 1)).then(attach(2, 2))
    .then(check(free == Set(3) and inductive))
}
module retention_unreserved_control {
  import retention_pool(N = 3, K = 3, RESERVE = false).*
  run losingIntentReservationBreaksSnapshotTest = init.then(write(0, 1)).then(reserve(0)).then(write(0, 2))
    .then(check(not(coherent)))
}
