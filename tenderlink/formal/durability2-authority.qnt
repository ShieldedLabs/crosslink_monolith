// Conservative agreement-kernel bridge: irreversible semantic authorization,
// not cryptographic signature completion, is the PC/lock linearization event.
module durability2_authority {
  import durability(MAX_H = 1, MAX_R = 1, NV = 2, SKIP_WRITE_BEFORE_SIGN = false,
                    ALLOW_ROLLBACK = false, SPLIT_LOCK_WRITE = false).* from "./durability"

  var authority: Set[Sig] // ghost, not extra implementation storage
  def currentIntents(i: Image): Set[Sig] = KINDS.filter(k => i.intent.get(k) != -1)
    .map(k => { h: i.h, r: i.r, k: k, v: i.intent.get(k) })
  action initAuthority = all { init, authority' = Set() }
  action intentAuthority(k: int, v: int): bool = all { SetIntent(k, v), authority' = authority }
  action signAuthority(k: int): bool = all { Sign(k), authority' = authority }
  action crashAuthority = all { Crash, authority' = authority }
  action checkpointAuthority = all {
    Checkpoint, authority' = authority.union(currentIntents(vol)),
  }
  // Operational sequencing, NOT an assumption of no-equivocation or agreement.
  // Concrete vote()/core PC path calls materialize (and thus full checkpoint)
  // synchronously before another start()/INIT can clear its pending intents.
  val ReadyToRetire = currentIntents(vol).forall(s =>
    s.h == dur.h and s.r == dur.r and dur.intent.get(s.k) == s.v)
  action nextRoundAuthority = all { ReadyToRetire, NextRound, authority' = authority }
  action nextHeightAuthority = all { ReadyToRetire, NextHeight, authority' = authority }
  action stepAuthority = any {
    nondet k = KINDS.oneOf()
    nondet v = 0.to(NV).oneOf()
    all { SetIntent(k, v), authority' = authority },
    checkpointAuthority,
    nondet k = KINDS.oneOf()
    all { Sign(k), authority' = authority },
    nondet s = vol.own.union(Set({ h: -1, r: -1, k: -1, v: -1 })).oneOf()
    all { Publish(s), authority' = authority },
    nextRoundAuthority, nextHeightAuthority,
    all { Crash, authority' = authority },
  }

  pure def pcOrigin(i: Image): Sig = { h: i.h, r: i.lr, k: 1, v: i.lv }
  def coveredBy(i: Image): bool = authority.forall(s =>
    (s.k == 1 and s.v > 0 and s.h == i.h) implies
      (i.lr >= s.r and (i.lr == s.r implies i.lv == s.v)))
  val AuthorityNoEquivocation = authority.forall(a => authority.forall(b =>
    (a.h == b.h and a.r == b.r and a.k == b.k) implies a.v == b.v))
  val SignaturesAuthorized = signed.subseteq(authority)
  val DurableLockOrigin = dur.lr >= 0 implies authority.contains(pcOrigin(dur))
  val WorkingLockOrigin = vol.lr >= 0 implies
    (authority.contains(pcOrigin(vol)) or
      (vol.lr == vol.r and vol.intent.get(1) == vol.lv))
  val AuthoritySafety = Safety and AuthorityNoEquivocation and SignaturesAuthorized
    and DurableLockOrigin
  val AuthorityInductive = authority.in(SigDomain.powerset()) and Inductive
    and AuthorityNoEquivocation and SignaturesAuthorized and DurableLockOrigin
    and WorkingLockOrigin and currentIntents(dur).subseteq(authority)
    and authority.forall(s => authorizedBy(dur, s) and authorizedBy(vol, s))
    and coveredBy(dur) and coveredBy(vol)

  run lockBeforeSignatureTest =
    initAuthority.then(intentAuthority(1, 1)).then(checkpointAuthority)
      .expect(signed == Set() and authority == Set({ h: 0, r: 0, k: 1, v: 1 })
        and dur.lr == 0 and DurableLockOrigin and AuthorityInductive)
  run signatureSubsetTest =
    initAuthority.then(intentAuthority(1, 2)).then(checkpointAuthority)
      .then(signAuthority(1)).then(crashAuthority).then(signAuthority(1))
      .expect(signed == authority and AuthorityInductive)
      .then(nextRoundAuthority).then(intentAuthority(1, 1)).then(checkpointAuthority)
      .then(signAuthority(1)).then(checkpointAuthority)
      .expect(authority.size() == 2 and AuthorityInductive)
  run preparedCrashStuttersTest =
    initAuthority.then(intentAuthority(1, 1)).then(crashAuthority)
      .expect(authority == Set() and dur.lr == -1 and AuthorityInductive)
  run pendingIntentMustFenceTest =
    initAuthority.then(intentAuthority(1, 1)).then(nextRoundAuthority).fail()
  run boundedRetirementKeepsAuthorityTest =
    initAuthority.then(intentAuthority(1, 1)).then(checkpointAuthority)
      .then(nextRoundAuthority).then(checkpointAuthority).then(crashAuthority)
      .expect(dur.intent == NOINT and authority.size() == 1 and DurableLockOrigin)
      .then(nextHeightAuthority).then(checkpointAuthority).then(crashAuthority)
      .expect(dur.lr == -1 and signed == Set() and authority.size() == 1)
      .then(intentAuthority(1, 2)).then(checkpointAuthority)
      .expect(authority.size() == 2 and signed == Set() and AuthorityInductive)

  // Toy negative control, deliberately NOT part of stepAuthority. Removing the
  // concrete sequencing fence loses authorization history when the bounded
  // current intent is cleared; broad signature Safety alone does not catch it.
  action unfencedRound = all { NextRound, authority' = authority }
  run unfencedLockOriginCounterexampleTest =
    initAuthority.then(intentAuthority(1, 1)).then(unfencedRound)
      .then(checkpointAuthority)
      .expect(dur.lr == 0 and signed == Set() and authority == Set()
        and Safety and not(DurableLockOrigin))
}
