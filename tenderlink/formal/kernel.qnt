// Fixed-height safety kernel. See KERNEL.md for abstraction and checked bounds.
module safetyKernel {
  const Weights: int -> int
  const Byzantine: Set[int]
  const Rounds: Set[int]
  // Negative controls ONLY: disable a lock guard or use a non-strict threshold.
  const BrokenLock: bool
  const WeakQuorum: bool

  val Nodes = Weights.keys()
  val Correct = Nodes.exclude(Byzantine)
  val Ids = Set(1, 2)
  val Values = Ids.union(Set(0)) // 0 is NIL, never a content id
  val Total = Nodes.fold(0, (sum, n) => sum + Weights.get(n))
  def weight(ns: Set[int]): int = ns.fold(0, (sum, n) => sum + Weights.get(n))
  def quorum(ns: Set[int]): bool = if (WeakQuorum) {
    3 * weight(ns) >= 2 * Total
  } else { 3 * weight(ns) > 2 * Total }
  val assumptions = and {
    Nodes.size() >= 4,
    Byzantine.subseteq(Nodes),
    Nodes.forall(n => Weights.get(n) > 0),
    3 * weight(Byzantine) < Total,
    Rounds.size() > 0,
    Rounds.forall(r => r >= 0),
    Rounds.contains(0),
  }

  // Only signatures actually produced are in these histories. Byzantine
  // signatures for every content/round are produced up front: a sound
  // overapproximation of their arbitrary equivocation, not forged correct votes.
  var pv: Set[(int, int, int)]
  var pc: Set[(int, int, int)]
  var round: int -> int
  var lockRound: int -> int
  var lockId: int -> int

  def signers(h: Set[(int, int, int)], r: int, v: int): Set[int] =
    Nodes.filter(n => h.contains((n, r, v)))
  def polka(r: int, v: int): bool = quorum(signers(pv, r, v))
  def decision(r: int, v: int): bool = quorum(signers(pc, r, v))
  def voted(h: Set[(int, int, int)], n: int, r: int): bool =
    Values.exists(v => h.contains((n, r, v)))
  val allVotes = tuples(Nodes, Rounds, Values)
  val byzantineVotes = tuples(Byzantine, Rounds, Values)

  action init = all {
    pv' = byzantineVotes,
    pc' = byzantineVotes,
    round' = Correct.mapBy(_ => 0),
    lockRound' = Correct.mapBy(_ => -1),
    lockId' = Correct.mapBy(_ => 0),
  }

  // Proposal availability/validity is abstracted nondeterministically. Older
  // justification must be an ACTUAL same-id polka, strictly older than current.
  def mayPrevote(n: int, v: int): bool = or {
    v == 0,
    BrokenLock,
    lockRound.get(n) == -1,
    lockId.get(n) == v,
    Rounds.exists(vr => and {
      vr < round.get(n),
      lockRound.get(n) <= vr,
      polka(vr, v),
    }),
  }
  action prevote(n: int, v: int): bool = all {
    Correct.contains(n), Values.contains(v),
    not(voted(pv, n, round.get(n))),
    mayPrevote(n, v),
    pv' = pv.union(Set((n, round.get(n), v))),
    pc' = pc, round' = round, lockRound' = lockRound, lockId' = lockId,
  }
  action precommit(n: int, v: int): bool = all {
    Correct.contains(n), Values.contains(v),
    voted(pv, n, round.get(n)),
    not(voted(pc, n, round.get(n))),
    v == 0 or polka(round.get(n), v),
    pc' = pc.union(Set((n, round.get(n), v))),
    pv' = pv, round' = round,
    lockRound' = if (v == 0) lockRound else lockRound.set(n, round.get(n)),
    lockId' = if (v == 0) lockId else lockId.set(n, v),
  }
  action enter(n: int, r: int): bool = all {
    Correct.contains(n), Rounds.contains(r), r > round.get(n),
    round' = round.set(n, r),
    pv' = pv, pc' = pc, lockRound' = lockRound, lockId' = lockId,
  }
  action stutter = all {
    pv' = pv, pc' = pc, round' = round, lockRound' = lockRound, lockId' = lockId,
  }
  action check(condition: bool): bool = all { assert(condition), stutter }
  action step = any {
    nondet n = Correct.oneOf()
    nondet v = Values.oneOf()
    prevote(n, v),
    nondet n = Correct.oneOf()
    nondet v = Values.oneOf()
    precommit(n, v),
    nondet n = Correct.oneOf()
    nondet r = Rounds.oneOf()
    enter(n, r),
    stutter,
  }

  val typed = and {
    assumptions,
    pv.in(allVotes.powerset()), pc.in(allVotes.powerset()),
    byzantineVotes.subseteq(pv), byzantineVotes.subseteq(pc),
    round.in(Correct.setOfMaps(Rounds)),
    lockRound.in(Correct.setOfMaps(Rounds.union(Set(-1)))),
    lockId.in(Correct.setOfMaps(Values)),
    Correct.forall(n => and {
      Rounds.contains(round.get(n)),
      lockRound.get(n) == -1 or Rounds.contains(lockRound.get(n)),
      lockRound.get(n) <= round.get(n),
      (lockRound.get(n) == -1) == (lockId.get(n) == 0),
      Values.contains(lockId.get(n)),
      Rounds.forall(r => and {
        Values.filter(v => pv.contains((n, r, v))).size() <= 1,
        Values.filter(v => pc.contains((n, r, v))).size() <= 1,
        (voted(pv, n, r) or voted(pc, n, r)) implies r <= round.get(n),
        voted(pc, n, r) implies voted(pv, n, r),
        Ids.forall(v => pc.contains((n, r, v)) implies polka(r, v)),
      }),
    }),
  }
  val uniquePolkas = Rounds.forall(r => Ids.forall(v => Ids.forall(u =>
    (polka(r, v) and polka(r, u)) implies v == u)))
  val agreement = Rounds.forall(r => Rounds.forall(s => Ids.forall(v => Ids.forall(u =>
    (decision(r, v) and decision(s, u)) implies v == u))))
  val lockBarrier = Rounds.forall(r => Rounds.forall(s => Ids.forall(v => Ids.forall(u =>
    (decision(r, v) and s >= r and polka(s, u)) implies v == u))))
  // Local/authentication + same-round candidate, distinct from agreement.
  val localInductive = typed and uniquePolkas
  val safety = localInductive and agreement and lockBarrier
  // Current lock is exactly the latest nonnil precommit; nil never erases it.
  val latestLock = Correct.forall(n => and {
    (lockRound.get(n) >= 0) implies pc.contains((n, lockRound.get(n), lockId.get(n))),
    Rounds.forall(r => Ids.forall(v =>
      pc.contains((n, r, v)) implies r <= lockRound.get(n))),
  })
  // A later conflicting PV after a PC requires some intervening conflicting
  // polka. It can be the unlocking justification or a changed lock's polka.
  val escapeHistory = Correct.forall(n => Rounds.forall(r => Rounds.forall(s =>
    Ids.forall(v => Ids.forall(u => and {
      (pc.contains((n, r, v)) and pv.contains((n, s, u)) and r < s and v != u)
        implies Rounds.exists(t => Ids.exists(w =>
          r <= t and t < s and w != v and polka(t, w))),
    })))))
  val fullInductive = safety and latestLock and escapeHistory

  val decidedOne = Rounds.exists(r => decision(r, 1))
  val decidedTwo = Rounds.exists(r => decision(r, 2))
  val laterDecision = Rounds.exists(r => r > 0 and decision(r, 1))
  val nilKeepsLock = Correct.exists(n => and {
    lockRound.get(n) >= 0,
    pc.contains((n, round.get(n), 0)),
    round.get(n) > lockRound.get(n),
  })
}

// Four participants, two arbitrary equivocators of weight 1 each; correct
// participants each have weight 3. 3*ByzWeight=6 < Total=8; quorum weight >=6.
module kernel {
  import safetyKernel(
    Weights = Map(0 -> 3, 1 -> 3, 2 -> 1, 3 -> 1),
    Byzantine = Set(2, 3), Rounds = Set(0, 1),
    BrokenLock = false, WeakQuorum = false
  ).*

  run decisionReachableTest = init
    .then(prevote(0, 1)).then(prevote(1, 1))
    .then(precommit(0, 1)).then(precommit(1, 1))
    .then(check(decidedOne and safety))
  run otherDecisionReachableTest = init
    .then(prevote(0, 2)).then(prevote(1, 2))
    .then(precommit(0, 2)).then(precommit(1, 2))
    .then(check(decidedTwo and safety))
  run laterDecisionReachableTest = init
    .then(enter(0, 1)).then(enter(1, 1))
    .then(prevote(0, 1)).then(prevote(1, 1))
    .then(precommit(0, 1)).then(precommit(1, 1))
    .then(check(laterDecision and safety))
  run nilRetainsLockTest = init
    .then(prevote(0, 1)).then(prevote(1, 1))
    .then(precommit(0, 1)).then(enter(0, 1))
    .then(prevote(0, 0)).then(precommit(0, 0))
    .then(check(nilKeepsLock and safety))
  run lockedConflictRejectedTest = init
    .then(prevote(0, 1)).then(prevote(1, 1))
    .then(precommit(0, 1)).then(enter(0, 1))
    .then(check(not(mayPrevote(0, 2)) and safety))
}

module uniformKernel {
  import safetyKernel(
    Weights = Map(0 -> 1, 1 -> 1, 2 -> 1, 3 -> 1),
    Byzantine = Set(3), Rounds = Set(0, 1),
    BrokenLock = false, WeakQuorum = false
  ).*
}

module brokenLockKernel {
  import safetyKernel(
    Weights = Map(0 -> 3, 1 -> 3, 2 -> 1, 3 -> 1),
    Byzantine = Set(2, 3), Rounds = Set(0, 1),
    BrokenLock = true, WeakQuorum = false
  ).*
  run brokenLockDetectedTest = init
    .then(prevote(0, 1)).then(prevote(1, 1))
    .then(precommit(0, 1)).then(precommit(1, 1))
    .then(enter(0, 1)).then(enter(1, 1))
    .then(prevote(0, 2)).then(prevote(1, 2))
    .then(precommit(0, 2)).then(precommit(1, 2))
    .then(check(not(agreement)))
}

// Three rounds exercise a genuine older-polka unlock, not current-round form B.
module justifiedKernel {
  import safetyKernel(
    Weights = Map(0 -> 1, 1 -> 1, 2 -> 1, 3 -> 1),
    Byzantine = Set(3), Rounds = Set(0, 1, 2),
    BrokenLock = false, WeakQuorum = false
  ).*
  run olderJustificationReachableTest = init
    .then(prevote(0, 1)).then(prevote(1, 1))
    .then(precommit(0, 1))
    .then(enter(1, 1)).then(enter(2, 1))
    .then(prevote(1, 2)).then(prevote(2, 2))
    .then(enter(0, 2))
    .then(check(polka(1, 2) and lockId.get(0) == 1 and mayPrevote(0, 2)))
    .then(prevote(0, 2))
    .then(check(pv.contains((0, 2, 2)) and safety))
  run currentPolkaIsNotOlderJustificationTest = init
    .then(prevote(0, 1)).then(prevote(1, 1))
    .then(precommit(0, 1))
    .then(enter(1, 1)).then(enter(2, 1))
    .then(prevote(1, 2)).then(prevote(2, 2))
    .then(enter(0, 1))
    .then(check(polka(1, 2) and not(mayPrevote(0, 2)) and safety))
}
