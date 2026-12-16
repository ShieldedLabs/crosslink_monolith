// Inductive callback-lifetime lemma. One arbitrarily sampled exported tag is
// enough: no action depends on which other tags the environment holds.
module retention_callbacks {
  const CHECK_GEN: bool
  const CHECK_H: bool
  const FENCE: bool
  const MH: int
  const MG: int
  const MB: int
  pure val images = Set(0, 1) // working, atomically committed
  pure val vals = Set(1, 2, 3)
  var h: int -> int
  var nextGen: int -> int
  var currentGen: int -> int
  var currentBirth: int -> int // ghost immutable acquisition ID
  var headerID: int -> int // injective exact-header identity, simplified finite IDs
  var retained: int -> bool
  var status: int -> int
  var clock: int // ghost, NOT rolled back by crash
  var hasTag: bool
  var th: int
  var tg: int
  var tb: int
  var tid: int
  var acceptedOK: bool

  action init = all {
    h' = images.mapBy(_ => 0), nextGen' = images.mapBy(_ => 1), currentGen' = images.mapBy(_ => 0),
    currentBirth' = images.mapBy(_ => 0), headerID' = images.mapBy(_ => 1),
    retained' = images.mapBy(_ => false), status' = images.mapBy(_ => 0),
    clock' = 0, hasTag' = false, th' = 0, tg' = 0, tb' = 0, tid' = 1, acceptedOK' = true,
  }
  action keepTag = all { hasTag' = hasTag, th' = th, tg' = tg, tb' = tb, tid' = tid, acceptedOK' = acceptedOK }
  action allocate(id: int): bool = all {
    not(retained.get(0)), clock < MB, nextGen.get(0) <= MG,
    h' = h, nextGen' = nextGen.set(0, nextGen.get(0) + 1),
    currentGen' = currentGen.set(0, nextGen.get(0)), currentBirth' = currentBirth.set(0, clock + 1),
    headerID' = headerID.set(0, id), retained' = retained.set(0, true), status' = status.set(0, 0),
    clock' = clock + 1, keepTag,
  }
  action drop = all {
    h' = h, nextGen' = nextGen, currentGen' = currentGen, currentBirth' = currentBirth,
    headerID' = headerID, retained' = retained.set(0, false), status' = status, clock' = clock, keepTag,
  }
  action resetHeight = all {
    h.get(0) < MH,
    h' = h.set(0, h.get(0) + 1), nextGen' = nextGen.set(0, 1), currentGen' = currentGen.set(0, 0),
    currentBirth' = currentBirth.set(0, 0), headerID' = headerID.set(0, 1),
    retained' = retained.set(0, false), status' = status.set(0, 0), clock' = clock, keepTag,
  }
  action checkpoint = all {
    h' = h.set(1, h.get(0)), nextGen' = nextGen.set(1, nextGen.get(0)), currentGen' = currentGen.set(1, currentGen.get(0)),
    currentBirth' = currentBirth.set(1, currentBirth.get(0)), headerID' = headerID.set(1, headerID.get(0)),
    retained' = retained.set(1, retained.get(0)), status' = status.set(1, status.get(0)), clock' = clock, keepTag,
  }
  action crash = all {
    h' = h.set(0, h.get(1)), nextGen' = nextGen.set(0, nextGen.get(1)), currentGen' = currentGen.set(0, currentGen.get(1)),
    currentBirth' = currentBirth.set(0, currentBirth.get(1)), headerID' = headerID.set(0, headerID.get(1)),
    retained' = retained.set(0, retained.get(1)), status' = status.set(0, status.get(1)), clock' = clock, keepTag,
  }
  val fenced = all {
    h.get(0) == h.get(1), nextGen.get(0) == nextGen.get(1), currentGen.get(0) == currentGen.get(1),
    currentBirth.get(0) == currentBirth.get(1), headerID.get(0) == headerID.get(1), retained.get(0) == retained.get(1),
  }
  action emitTag = all {
    not(hasTag), retained.get(0), not(FENCE) or fenced,
    h' = h, nextGen' = nextGen, currentGen' = currentGen, currentBirth' = currentBirth,
    headerID' = headerID, retained' = retained, status' = status, clock' = clock,
    hasTag' = true, th' = h.get(0), tg' = currentGen.get(0), tb' = currentBirth.get(0),
    tid' = headerID.get(0), acceptedOK' = acceptedOK,
  }
  action callback(s: int): bool = all {
    hasTag, retained.get(0), headerID.get(0) == tid,
    not(CHECK_H) or h.get(0) == th, not(CHECK_GEN) or currentGen.get(0) == tg,
    status.get(0) == 0 or status.get(0) == s,
    s == 0 or (s == 1 and tid != 3) or (s == 2 and tid == 3),
    h' = h, nextGen' = nextGen, currentGen' = currentGen, currentBirth' = currentBirth,
    headerID' = headerID, retained' = retained, status' = status.set(0, s), clock' = clock,
    hasTag' = hasTag, th' = th, tg' = tg, tb' = tb, tid' = tid,
    acceptedOK' = (acceptedOK and h.get(0) == th and currentBirth.get(0) == tb),
  }
  action stutter = all {
    h' = h, nextGen' = nextGen, currentGen' = currentGen, currentBirth' = currentBirth,
    headerID' = headerID, retained' = retained, status' = status, clock' = clock, keepTag,
  }
  action step = any {
    { nondet id = vals.oneOf(); allocate(id) },
    { nondet s = Set(0, 1, 2).oneOf(); callback(s) },
    drop, resetHeight, checkpoint, crash, emitTag, stutter,
  }
  val typed = all {
    h.in(images.setOfMaps(0.to(MH))), nextGen.in(images.setOfMaps(1.to(MG + 1))),
    currentGen.in(images.setOfMaps(0.to(MG))), currentBirth.in(images.setOfMaps(0.to(MB))),
    headerID.in(images.setOfMaps(vals)), retained.in(images.setOfMaps(Set(false, true))),
    status.in(images.setOfMaps(Set(0, 1, 2))), clock.in(0.to(MB)), hasTag.in(Set(false, true)),
    th.in(0.to(MH)), tg.in(0.to(MG)), tb.in(0.to(MB)), tid.in(vals), acceptedOK.in(Set(false, true)),
  }
  val coherent = images.forall(i => all {
    currentGen.get(i) < nextGen.get(i), currentBirth.get(i) <= clock,
    retained.get(i) implies (currentBirth.get(i) > 0 and currentGen.get(i) > 0),
    status.get(i) == 0 or (status.get(i) == 1 and headerID.get(i) != 3) or (status.get(i) == 2 and headerID.get(i) == 3),
  })
  val watermark = not(hasTag) or all {
    tb > 0 and tb <= clock, tg > 0,
    images.forall(i => h.get(i) >= th and (h.get(i) == th implies all {
      nextGen.get(i) > tg,
      retained.get(i) and currentGen.get(i) == tg implies (currentBirth.get(i) == tb and headerID.get(i) == tid),
    })),
  }
  val safety = acceptedOK
  val inductive = typed and coherent and watermark and safety
  action check(ok: bool): bool = all { assert(ok), stutter }
}
module retention_callback_ok {
  import retention_callbacks(CHECK_GEN = true, CHECK_H = true, FENCE = true, MH = 1, MG = 4, MB = 5).*
  run sameLifetimeAfterCrashTest = init.then(allocate(1)).then(checkpoint).then(emitTag)
    .then(drop).then(crash).then(callback(1)).then(check(inductive))
}
module retention_callback_generation_control {
  import retention_callbacks(CHECK_GEN = false, CHECK_H = true, FENCE = true, MH = 1, MG = 4, MB = 5).*
  run missingGenerationDetectedTest = init.then(allocate(1)).then(checkpoint).then(emitTag)
    .then(drop).then(allocate(1)).then(callback(1)).then(check(not(safety)))
}
module retention_callback_height_control {
  import retention_callbacks(CHECK_GEN = true, CHECK_H = false, FENCE = true, MH = 1, MG = 4, MB = 5).*
  run missingHeightDetectedTest = init.then(allocate(1)).then(checkpoint).then(emitTag)
    .then(resetHeight).then(allocate(1)).then(callback(1)).then(check(not(safety)))
}
module retention_callback_fence_control {
  import retention_callbacks(CHECK_GEN = true, CHECK_H = true, FENCE = false, MH = 1, MG = 4, MB = 5).*
  run missingFenceDetectedTest = init.then(allocate(1)).then(emitTag).then(crash)
    .then(allocate(1)).then(callback(1)).then(check(not(safety)))
}
