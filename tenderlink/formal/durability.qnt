// -*- mode: Bluespec; -*-
// Tenderlink durable signing-authority abstraction (finite, abstract).
//
// This is NOT a model of AtomicBlockStore bytes, codecs, RocksDB, STP, gossip
// or Tendermint quorums. It models one honest signer whose state is split into
// a volatile working image and one durable image that is replaced atomically
// and whole (old-or-new). A crash discards the volatile image and restores the
// durable one. Ghost variables record every signature ever produced and every
// publication. See DURABILITY.md for the correspondence and its limits.
//
// Encoding: heights 0..MAX_H, rounds 0..MAX_R, kinds 0 = generic signed vote
// (stands for ENTER/PREVOTE), 1 = PRECOMMIT; values 1..NV, 0 = nil, -1 = no
// intent / no lock.
module durability {
  const MAX_H: int
  const MAX_R: int
  const NV: int
  // Negative-control switches (toy bugs). All false = the tenderlink discipline.
  const SKIP_WRITE_BEFORE_SIGN: bool   // sign from the volatile intent only
  const ALLOW_ROLLBACK: bool           // crash may restore an older image
  const SPLIT_LOCK_WRITE: bool         // precommit intent and lock not atomic

  type Sig = { h: int, r: int, k: int, v: int }
  type Image = {
    h: int, r: int,
    intent: int -> int,   // bounded: only the current (h, r); kind -> value/-1
    lr: int, lv: int,     // precommit lock (round, value), -1 = none
    own: Set[Sig],        // own signed records of the current (h, r)
  }

  pure val KINDS = Set(0, 1)
  pure val NOINT = Map(0 -> -1, 1 -> -1)
  pure def lexLe(h1: int, r1: int, h2: int, r2: int): bool =
    h1 < h2 or (h1 == h2 and r1 <= r2)

  var vol: Image          // volatile working image
  var dur: Image          // last atomically committed complete image
  var prev: Image         // previous committed image (only for ALLOW_ROLLBACK)
  var signed: Set[Sig]    // ghost: every signature ever produced
  var published: Set[Sig] // ghost: every emitted signature

  pure val Fresh: Image = { h: 0, r: 0, intent: NOINT, lr: -1, lv: -1, own: Set() }

  action init = all {
    vol' = Fresh, dur' = Fresh, prev' = Fresh,
    signed' = Set(), published' = Set(),
  }

  // Choose an intent (volatile only). An existing intent is never changed.
  // A nonnil precommit must respect the lock: same value, or a relock at a
  // strictly higher round (abstracting Tendermint's polka-justified relock).
  // In the correct model the lock is set in the same image as the intent.
  action SetIntent(k: int, v: int): bool = all {
    vol.intent.get(k) == -1,
    k == 1 and v > 0 implies (vol.lr == -1 or vol.lv == v or vol.lr < vol.r),
    val withIntent = vol.with("intent", vol.intent.set(k, v))
    vol' = if (k == 1 and v > 0 and not(SPLIT_LOCK_WRITE))
             withIntent.with("lr", vol.r).with("lv", v)
           else withIntent,
    dur' = dur, prev' = prev, signed' = signed, published' = published,
  }

  // Toy bug only: the lock is written in a separate later update.
  action LateLock(v: int): bool = all {
    SPLIT_LOCK_WRITE, v > 0, vol.intent.get(1) == v, vol.lr != vol.r,
    vol' = vol.with("lr", vol.r).with("lv", v),
    dur' = dur, prev' = prev, signed' = signed, published' = published,
  }

  // Atomic whole-image replacement (old-or-new).
  action Checkpoint = all {
    dur != vol,
    dur' = vol, prev' = if (ALLOW_ROLLBACK) dur else Fresh,
    vol' = vol, signed' = signed, published' = published,
  }

  // Sign the current intent. Tenderlink materialize(): checkpoint precedes try_sign,
  // modelled as the precondition that the durable image already holds the
  // same (h, r) and intent (and therefore the lock written with it).
  action Sign(k: int): bool = all {
    val v = vol.intent.get(k)
    val s = { h: vol.h, r: vol.r, k: k, v: v }
    all {
      v != -1,
      SKIP_WRITE_BEFORE_SIGN or
        (dur.h == vol.h and dur.r == vol.r and dur.intent.get(k) == v
         and dur.lr == vol.lr and dur.lv == vol.lv),
      vol' = vol.with("own", vol.own.union(Set(s))),
      signed' = signed.union(Set(s)),
      dur' = dur, prev' = prev, published' = published,
    }
  }

  // Emit an own record (publication barrier abstracted: emission requires the
  // record to be in the committed image).
  action Publish(s: Sig): bool = all {
    vol.own.contains(s),
    SKIP_WRITE_BEFORE_SIGN or dur.own.contains(s),
    published' = published.union(Set(s)),
    vol' = vol, dur' = dur, prev' = prev, signed' = signed,
  }

  // Monotone retirement of the current (h, r) in the volatile image.
  action NextRound = all {
    vol.r < MAX_R,
    vol' = vol.with("r", vol.r + 1).with("intent", NOINT).with("own", Set()),
    dur' = dur, prev' = prev, signed' = signed, published' = published,
  }

  action NextHeight = all {
    vol.h < MAX_H,
    vol' = { h: vol.h + 1, r: 0, intent: NOINT, lr: -1, lv: -1, own: Set() },
    dur' = dur, prev' = prev, signed' = signed, published' = published,
  }

  // Crash: volatile state is lost; recovery loads the last complete image.
  action Crash = all {
    vol' = dur,
    dur' = dur, prev' = prev, signed' = signed, published' = published,
  }

  // Toy bug only: recovery loads a stale complete image.
  action CrashRollback = all {
    ALLOW_ROLLBACK,
    vol' = prev, dur' = prev, prev' = prev,
    signed' = signed, published' = published,
  }

  action step = any {
    nondet k = KINDS.oneOf()
    nondet v = 0.to(NV).oneOf()
    SetIntent(k, v),
    nondet v = 1.to(NV).oneOf()
    LateLock(v),
    Checkpoint,
    nondet k = KINDS.oneOf()
    Sign(k),
    nondet s = vol.own.union(Set({ h: -1, r: -1, k: -1, v: -1 })).oneOf()
    Publish(s),
    NextRound, NextHeight, Crash, CrashRollback,
  }

  // ---------------- Safety properties ----------------

  // No two distinct signatures for the same (height, round, kind).
  val NoEquivocation =
    signed.forall(a => signed.forall(b =>
      (a.h == b.h and a.r == b.r and a.k == b.k) implies a.v == b.v))

  // Durable authorization: every signature ever made is either retired by the
  // durable image (strictly older (h, r)) or is exactly its current intent.
  pure def authorizedBy(img: Image, s: Sig): bool =
    (lexLe(s.h, s.r, img.h, img.r) and not(s.h == img.h and s.r == img.r))
    or (s.h == img.h and s.r == img.r and img.intent.get(s.k) == s.v)
  val SignedDurablyAuthorized = signed.forall(s => authorizedBy(dur, s))
  val PublishedSigned = published.subseteq(signed)
  val PublishedDurablyAuthorized = published.forall(s => authorizedBy(dur, s))

  // Locks: every nonnil precommit signed at the durable height is covered by a
  // durable lock at that or a later round, with the same value at that round.
  val LockPreserved = signed.forall(s =>
    (s.k == 1 and s.v > 0 and s.h == dur.h) implies
      (dur.lr >= s.r and (dur.lr == s.r implies dur.lv == s.v)))

  // Retired keys cannot be revived: the working (h, r) is never below any
  // signature made, so a later Sign (which uses vol.h, vol.r) cannot reuse a
  // retired (h, r) slot; and the durable (h, r) is never below a signature.
  val NoRevival = signed.forall(s =>
    lexLe(s.h, s.r, vol.h, vol.r) and lexLe(s.h, s.r, dur.h, dur.r))

  // Durable (h, r) never runs ahead of the working one except right after
  // a crash restoring exactly it (always <=).
  val DurableNotAhead = lexLe(dur.h, dur.r, vol.h, vol.r)

  val Safety = NoEquivocation and SignedDurablyAuthorized and PublishedSigned
    and PublishedDurablyAuthorized and LockPreserved and NoRevival
    and DurableNotAhead

  // Inductive strengthening, independent of the transition guards. Ghosts are
  // not executable history: they constrain the arbitrary induction pre-state.
  // A current own set has at most one record per kind. Enumerate that compact
  // image domain, not the powerset of every historical signature for each image.
  pure val SigDomain = tuples(0.to(MAX_H), 0.to(MAX_R), KINDS, 0.to(NV))
    .map(t => { h: t._1, r: t._2, k: t._3, v: t._4 })
  pure val ImageDomain = tuples(0.to(MAX_H), 0.to(MAX_R), (-1).to(NV),
    (-1).to(NV), (-1).to(MAX_R), (-1).to(NV), Set(false, true), Set(false, true))
    .map(t => {
      h: t._1, r: t._2, intent: Map(0 -> t._3, 1 -> t._4), lr: t._5, lv: t._6,
      own: (if (t._7) Set({ h: t._1, r: t._2, k: 0, v: t._3 }) else Set())
        .union(if (t._8) Set({ h: t._1, r: t._2, k: 1, v: t._4 }) else Set()),
    })
  pure def sigTyped(s: Sig): bool =
    s.h.in(0.to(MAX_H)) and s.r.in(0.to(MAX_R)) and s.k.in(KINDS) and s.v.in(0.to(NV))
  pure def imageTyped(i: Image): bool =
    i.h.in(0.to(MAX_H)) and i.r.in(0.to(MAX_R)) and
    i.intent.keys() == KINDS and
    KINDS.forall(k => i.intent.get(k).in((-1).to(NV))) and
    ((i.lr == -1 and i.lv == -1) or
      (i.lr >= 0 and i.lr <= i.r and i.lv.in(1.to(NV)))) and
    i.own.forall(s => sigTyped(s))
  val TypeOK = vol.in(ImageDomain) and dur.in(ImageDomain) and
    prev.in(Set(Fresh)) and signed.in(SigDomain.powerset()) and published.in(SigDomain.powerset()) and
    imageTyped(vol) and imageTyped(dur)
  val VolExtendsDur =
    // whatever the volatile image holds for the durable (h, r) is consistent
    (vol.h == dur.h and vol.r == dur.r) implies
      KINDS.forall(k => dur.intent.get(k) != -1 implies vol.intent.get(k) == dur.intent.get(k))
  def ownMatches(i: Image): bool =
    i.own.subseteq(signed) and i.own.forall(s =>
      s.h == i.h and s.r == i.r and i.intent.get(s.k) == s.v)
  val OwnMatchesIntent = ownMatches(vol) and ownMatches(dur)
  pure def intentLocks(i: Image): bool = i.intent.get(1) > 0 implies
    (i.lr == i.r and i.lv == i.intent.get(1))
  def locksCover(i: Image): bool = signed.forall(s =>
    (s.k == 1 and s.v > 0 and s.h == i.h) implies
      (i.lr >= s.r and (i.lr == s.r implies i.lv == s.v)))
  val WorkingAuthority = signed.forall(s => authorizedBy(vol, s)) and locksCover(vol)
  val Inductive = TypeOK and Safety and VolExtendsDur and OwnMatchesIntent
    and intentLocks(vol) and intentLocks(dur) and WorkingAuthority

  // Observations for deterministic reachability tests.
  val ObsResignAfterCrash = signed.exists(s => s.h == 1 and s.r == 1 and s.k == 1 and s.v > 0)
}

// The tenderlink discipline.
module durability_ok {
  import durability(MAX_H = 1, MAX_R = 1, NV = 2, SKIP_WRITE_BEFORE_SIGN = false,
                    ALLOW_ROLLBACK = false, SPLIT_LOCK_WRITE = false).*

  // Positive reachability: intent, checkpoint, sign, crash before own record is
  // committed, re-sign identically, checkpoint, publish, retire, next height.
  run resignAfterCrashTest =
    init
      .then(SetIntent(1, 2)).expect(vol.lr == 0 and vol.lv == 2)
      .then(Checkpoint)
      .then(Sign(1)).expect(signed == Set({ h: 0, r: 0, k: 1, v: 2 }))
      .then(Crash).expect(vol.own == Set() and vol.intent.get(1) == 2)
      .then(Sign(1)).expect(signed.size() == 1)
      .then(Checkpoint)
      .then(Publish({ h: 0, r: 0, k: 1, v: 2 }))
      .expect(published == Set({ h: 0, r: 0, k: 1, v: 2 }) and Safety)
      .then(NextRound).then(Crash).expect(vol.r == 0 and Safety)
      .then(NextRound).then(Checkpoint).then(SetIntent(1, 1))
      .expect(vol.lr == 1 and vol.lv == 1)
      .then(Checkpoint).then(Sign(1))
      .then(NextHeight).then(Checkpoint)
      .expect(dur.h == 1 and dur.lr == -1 and Safety)

  // Sign is disabled before the intent is durable; a crash then forgets the
  // un-signed intent and a different choice is legal (nothing was signed).
  run noSignBeforeCheckpointTest =
    init
      .then(SetIntent(0, 1))
      .then(Sign(0)).fail()
  run forgetUnsignedIntentTest =
    init
      .then(SetIntent(0, 1)).then(Crash).then(SetIntent(0, 2))
      .then(Checkpoint).then(Sign(0))
      .expect(signed == Set({ h: 0, r: 0, k: 0, v: 2 }) and Safety)
  // Rollback and the late lock are disabled in the correct model.
  run noRollbackTest = init.then(CrashRollback).fail()
  run noLateLockTest = init.then(SetIntent(1, 1)).then(LateLock(1)).fail()
  // After retirement is durable, the old round cannot be signed again.
  run noRevivalTest =
    init.then(NextRound).then(Checkpoint).then(Crash)
      .expect(vol.r == 1 and dur.r == 1)

  // Both competing nonnil values really reach the signer; later rounds may
  // relock, but nil PC retains the earlier nonnil lock across checkpoint/crash.
  run competingRelockTest =
    init.then(SetIntent(1, 1)).then(Checkpoint).then(Sign(1))
      .then(NextRound).then(SetIntent(1, 2)).then(Checkpoint).then(Sign(1))
      .then(Checkpoint).then(Crash)
      .expect(signed.contains({ h: 0, r: 0, k: 1, v: 1 }) and
        signed.contains({ h: 0, r: 1, k: 1, v: 2 }) and
        dur.lr == 1 and dur.lv == 2 and Inductive)
  run nilPreservesLockTest =
    init.then(SetIntent(1, 2)).then(Checkpoint).then(Sign(1))
      .then(NextRound).then(SetIntent(1, 0)).then(Checkpoint).then(Sign(1))
      .then(Checkpoint).then(Crash)
      .expect(dur.lr == 0 and dur.lv == 2 and Inductive)
  // A committed intent survives even before any signature; an alternative
  // semantic choice at that key is disabled after recovery.
  run committedChoiceCannotChangeTest =
    init.then(SetIntent(0, 1)).then(Checkpoint).then(Crash)
      .then(SetIntent(0, 2)).fail()
  run publishBeforeOwnCheckpointTest =
    init.then(SetIntent(0, 1)).then(Checkpoint).then(Sign(0))
      .then(Publish({ h: 0, r: 0, k: 0, v: 1 })).fail()
  // The hostile environment retains old output, but Publish only accepts an
  // own record of the current image, never that retired record.
  run retiredRoundReplayTest =
    init.then(SetIntent(0, 1)).then(Checkpoint).then(Sign(0)).then(Checkpoint)
      .then(Publish({ h: 0, r: 0, k: 0, v: 1 }))
      .then(NextRound).then(Checkpoint).then(Crash)
      .then(SetIntent(0, 2)).then(Checkpoint).then(Sign(0))
      .expect(published.contains({ h: 0, r: 0, k: 0, v: 1 }) and Inductive)
      .then(Publish({ h: 0, r: 0, k: 0, v: 1 })).fail()
  run retiredHeightReplayTest =
    init.then(SetIntent(1, 1)).then(Checkpoint).then(Sign(1)).then(Checkpoint)
      .then(Publish({ h: 0, r: 0, k: 1, v: 1 }))
      .then(NextHeight).then(Checkpoint).then(Crash)
      .then(SetIntent(1, 2)).then(Checkpoint).then(Sign(1))
      .expect(dur.h == 1 and signed.size() == 2 and Inductive)
      .then(Publish({ h: 0, r: 0, k: 1, v: 1 })).fail()
}

// Negative control 1: signing from a volatile intent is detected.
module durability_nowbs {
  import durability(MAX_H = 1, MAX_R = 1, NV = 2, SKIP_WRITE_BEFORE_SIGN = true,
                    ALLOW_ROLLBACK = false, SPLIT_LOCK_WRITE = false).*
  run equivocationTest =
    init
      .then(SetIntent(0, 1)).then(Sign(0)).then(Crash)
      .then(SetIntent(0, 2)).then(Sign(0))
      .expect(not(NoEquivocation) and not(SignedDurablyAuthorized))
}

// Negative control 2: recovery from a stale image is detected.
module durability_rollback {
  import durability(MAX_H = 1, MAX_R = 1, NV = 2, SKIP_WRITE_BEFORE_SIGN = false,
                    ALLOW_ROLLBACK = true, SPLIT_LOCK_WRITE = false).*
  run rollbackTest =
    init
      .then(SetIntent(0, 1)).then(Checkpoint).then(Sign(0))
      .then(CrashRollback).expect(not(SignedDurablyAuthorized))
      .then(SetIntent(0, 2)).then(Checkpoint).then(Sign(0))
      .expect(not(NoEquivocation))
}

// Negative control 3: precommit intent and lock in separate commits is detected.
module durability_splitlock {
  import durability(MAX_H = 1, MAX_R = 1, NV = 2, SKIP_WRITE_BEFORE_SIGN = false,
                    ALLOW_ROLLBACK = false, SPLIT_LOCK_WRITE = true).*
  run lockLossTest =
    init
      .then(SetIntent(1, 1)).then(Checkpoint).then(Sign(1))
      .expect(not(LockPreserved))
}

// Smaller exhaustive-check instance: one nonnil value plus nil (still two
// distinct choices per slot, so equivocation remains expressible).
module durability_ok_nv1 {
  import durability(MAX_H = 1, MAX_R = 1, NV = 1, SKIP_WRITE_BEFORE_SIGN = false,
                    ALLOW_ROLLBACK = false, SPLIT_LOCK_WRITE = false).*
}
