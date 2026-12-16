// Physical retained roles and callback lifetimes, NOT a consensus/quorum model.
// Cryptographic IDs/digests are injective symbolic records. See RETENTION.md.
module retention {
  const MAX_H: int
  const MAX_R: int
  const MAX_GEN: int
  const MAX_BIRTH: int
  const CHECK_GENERATION: bool
  const CHECK_HEIGHT: bool
  const FENCE_CALLBACK: bool
  const PROTECT_INTENT: bool

  pure val slots = Set(0, 1, 2)
  pure val regions = Set(0, 1, 2, 3)
  pure val roles = Set(0, 1, 2) // SLOT, VC, PEND; cert roles ENTRY, VC, PEND
  pure val values = Set(1, 2, 3)
  pure val valid = Set(1, 2)
  pure val unknown = 0
  pure val yes = 1
  pure val no = 2
  type Header = { h: int, r: int, v: int, salt: int }
  // birth is a GHOST lifetime identity, not a stored counter in the Rust core.
  type Body = { hdr: Header, gen: int, birth: int, status: int }
  type Ref = { i: int, hdr: Header, gen: int, birth: int }
  // A symbolic digest binds the entire cert record, not merely its kind.
  type Cert = { h: int, r: int, v: int, kind: int, salt: int }
  type CRef = { i: int, digest: Cert }
  type Image = {
    h: int, r: int, nextGen: int,
    bodies: int -> Body, certs: int -> Cert,
    refs: int -> Ref, crefs: int -> CRef,
    intent: Ref, lr: int, lv: int, vr: int,
    decided: int, pc: int,
  }
  type Tag = { h: int, hdr: Header, gen: int, birth: int }
  type Output = { h: int, r: int, v: int, kind: int }
  pure def header(h: int, r: int, v: int, salt: int): Header = { h: h, r: r, v: v, salt: salt }
  pure val emptyHeader = header(-1, -1, 0, 0)
  pure val emptyRef: Ref = { i: -1, hdr: emptyHeader, gen: 0, birth: 0 }
  pure val emptyCert: Cert = { h: -1, r: -1, v: 0, kind: -1, salt: 0 }
  pure val emptyCRef: CRef = { i: -1, digest: emptyCert }
  pure val emptyBody: Body = { hdr: emptyHeader, gen: 0, birth: 0, status: unknown }
  pure def fresh(h: int): Image = {
    h: h, r: 0, nextGen: 1,
    bodies: slots.mapBy(_ => emptyBody), certs: regions.mapBy(_ => emptyCert),
    refs: roles.mapBy(_ => emptyRef), crefs: roles.mapBy(_ => emptyCRef),
    intent: emptyRef, lr: -1, lv: 0, vr: -1, decided: 0, pc: 0,
  }
  pure def present(s: Ref): bool = s.i >= 0
  pure def cpresent(s: CRef): bool = s.i >= 0
  pure def used(x: Image, i: int): bool =
    roles.exists(k => x.refs.get(k).i == i) or
    (PROTECT_INTENT and x.intent.i == i)
  pure def freeBodies(x: Image): Set[int] = slots.filter(i => not(used(x, i)))
  pure def freeRegions(x: Image): Set[int] = regions.filter(i => not(roles.exists(k => x.crefs.get(k).i == i)))
  pure def refAt(x: Image, i: int): Ref = {
    i: i, hdr: x.bodies.get(i).hdr, gen: x.bodies.get(i).gen, birth: x.bodies.get(i).birth,
  }
  pure def cert(h: int, r: int, v: int, kind: int, salt: int): Cert = { h: h, r: r, v: v, kind: kind, salt: salt }
  pure def verdict(v: int, status: int): bool = status == unknown or
    (status == yes and valid.contains(v)) or (status == no and not(valid.contains(v)))
  // Models resolve_id: only fresh Valid propagates by collision-free body ID.
  pure def resolve(x: Image, v: int, status: int): Image = {
    val is = roles.filter(k => present(x.refs.get(k)) and x.refs.get(k).hdr.v == v)
      .map(k => x.refs.get(k).i)
    if (status != yes) x else { ...x, bodies: slots.mapBy(i =>
      if (is.contains(i)) { ...x.bodies.get(i), status: yes } else x.bodies.get(i)) }
  }
  pure def attach(x: Image, role: int, i: int): Image = { ...x, refs: x.refs.set(role, refAt(x, i)) }
  pure def allocate(x: Image, i: int, hd: Header, status: int, b: int): Image = {
    ...x, nextGen: x.nextGen + 1,
    bodies: x.bodies.set(i, { hdr: hd, gen: x.nextGen, birth: b, status: status }),
  }
  pure def retainedExact(x: Image, hd: Header): Set[int] =
    slots.filter(i => used(x, i) and x.bodies.get(i).hdr == hd)
  pure def tagOf(x: Image, s: Ref): Tag = { h: x.h, hdr: s.hdr, gen: x.bodies.get(s.i).gen, birth: s.birth }
  pure def matches(x: Image, s: Ref, t: Tag): bool = present(s) and
    (not(CHECK_HEIGHT) or x.h == t.h) and s.hdr == t.hdr and
    (not(CHECK_GENERATION) or x.bodies.get(s.i).gen == t.gen)
  // Actual header identity binds height. In the height-control variant we remove
  // that binding too, to represent an otherwise context-free opaque ID.
  pure def callbackMatches(x: Image, s: Ref, t: Tag): bool =
    if (CHECK_HEIGHT) matches(x, s, t)
    else present(s) and s.hdr.r == t.hdr.r and s.hdr.v == t.hdr.v and s.hdr.salt == t.hdr.salt and
      (not(CHECK_GENERATION) or x.bodies.get(s.i).gen == t.gen)

  var vol: Image
  var dur: Image
  var birth: int // ghost clock, never restored by crash
  var tags: Set[Tag] // adversarially delayed/duplicated callback queue, ghost
  var outputs: Set[Output] // ghost publication history
  var callbackOK: bool

  action init = all {
    vol' = fresh(0), dur' = fresh(0), birth' = 0,
    tags' = Set(), outputs' = Set(), callbackOK' = true,
  }
  action change(x: Image): bool = all {
    vol' = x, dur' = dur, birth' = birth, tags' = tags, outputs' = outputs, callbackOK' = callbackOK,
  }
  action stutter = change(vol)
  action checkpoint = all {
    vol' = vol, dur' = vol, birth' = birth, tags' = tags, outputs' = outputs, callbackOK' = callbackOK,
  }
  action crash = all {
    vol' = dur, dur' = dur, birth' = birth, tags' = tags, outputs' = outputs, callbackOK' = callbackOK,
  }
  // Trusted INIT retires all old roles, and may reset generation at a NEW height.
  action nextHeight = all { vol.h < MAX_H, not(present(vol.intent)), change(fresh(vol.h + 1)) }
  // Nondeterministic greater round abstracts verified ENTRY; preserves VC/PEND/lock.
  action nextRound(ci: int, salt: int): bool = all {
    vol.r < MAX_R, not(present(vol.intent)), freeRegions(vol).contains(ci),
    val c = cert(vol.h, vol.r, 0, 2, salt)
    change({ ...vol, r: vol.r + 1, pc: 0,
      refs: vol.refs.set(0, emptyRef), certs: vol.certs.set(ci, c),
      crefs: vol.crefs.set(0, { i: ci, digest: c }) }),
  }
  // SLOT replacement guard is deliberately weakened: arbitrary disposal. This
  // overapproximates supported replacement, but cannot dispose VC/PEND.
  action dropSlot = all { not(present(vol.intent)), change({ ...vol, refs: vol.refs.set(0, emptyRef) }) }
  action installSlot(hd: Header, status: int, i: int): bool = all {
    hd.h == vol.h, hd.r == vol.r, verdict(hd.v, status), not(present(vol.refs.get(0))),
    not(present(vol.intent)), vol.nextGen <= MAX_GEN, birth < MAX_BIRTH,
    freeBodies(vol).contains(i), retainedExact(vol, hd).size() == 0,
    vol' = attach(allocate(vol, i, hd, status, birth + 1), 0, i),
    birth' = birth + 1, dur' = dur, tags' = tags, outputs' = outputs, callbackOK' = callbackOK,
  }
  action aliasSlot(hd: Header, status: int, i: int): bool = all {
    hd.h == vol.h, hd.r == vol.r, verdict(hd.v, status), not(present(vol.refs.get(0))),
    not(present(vol.intent)), retainedExact(vol, hd).contains(i),
    change(attach(resolve(vol, hd.v, status), 0, i)),
  }
  // A fresh evaluated same-ID copy can resolve existing references without
  // replacing their exact header or generation; Invalid cannot propagate.
  action freshCopy(v: int, status: int): bool = all { verdict(v, status), change(resolve(vol, v, status)) }
  // Full verified DEC may have any old round. Cert authenticity/uniqueness is an
  // external kernel premise. Invalid-value certificates may be retained too.
  action pinExisting(role: int, ci: int, salt: int): bool = {
    val s = vol.refs.get(0)
    val kind = if (role == 1) 0 else 1
    val c = cert(vol.h, s.hdr.r, s.hdr.v, kind, salt)
    all {
      Set(1, 2).contains(role), present(s), not(present(vol.intent)), freeRegions(vol).contains(ci),
      role == 1 implies (vol.bodies.get(s.i).status == yes and vol.vr != vol.r),
      role == 2 implies not(present(vol.refs.get(2))),
      change({ ...vol, refs: vol.refs.set(role, s), certs: vol.certs.set(ci, c),
        crefs: vol.crefs.set(role, { i: ci, digest: c }),
        vr: if (role == 1) vol.r else vol.vr }),
    }
  }
  action pinOld(hd: Header, status: int, i: int, ci: int, salt: int): bool = {
    val c = cert(vol.h, hd.r, hd.v, 1, salt)
    all {
      hd.h == vol.h, hd.r <= MAX_R, verdict(hd.v, status), not(present(vol.refs.get(2))),
      not(present(vol.intent)), vol.nextGen <= MAX_GEN, birth < MAX_BIRTH,
      freeBodies(vol).contains(i), freeRegions(vol).contains(ci), retainedExact(vol, hd).size() == 0,
      val x = attach(allocate(vol, i, hd, status, birth + 1), 2, i)
      vol' = { ...x, certs: x.certs.set(ci, c), crefs: x.crefs.set(2, { i: ci, digest: c }) },
      birth' = birth + 1, dur' = dur, tags' = tags, outputs' = outputs, callbackOK' = callbackOK,
    }
  }
  // Local candidate staging. Only one API operation/recovery continuation runs
  // until completion. Intent reserves unreferenced body bytes before signing.
  action stageProposal(v: int, i: int): bool = all {
    valid.contains(v), not(present(vol.intent)), freeBodies(vol).contains(i),
    birth < MAX_BIRTH, vol.nextGen <= MAX_GEN,
    val hd = header(vol.h, vol.r, if (present(vol.refs.get(1))) vol.refs.get(1).hdr.v else v, 0)
    val b: Body = { hdr: hd, gen: 0, birth: birth + 1, status: yes }
    val x = { ...vol, bodies: vol.bodies.set(i, b) }
    vol' = { ...x, intent: refAt(x, i) }, birth' = birth + 1,
    dur' = dur, tags' = tags, outputs' = outputs, callbackOK' = callbackOK,
  }
  action completeProposal = {
    val s = vol.intent
    all {
      present(s), vol.nextGen <= MAX_GEN,
      val x = { ...vol, bodies: vol.bodies.set(s.i, { ...vol.bodies.get(s.i), gen: vol.nextGen }), nextGen: vol.nextGen + 1 }
      change({ ...attach(x, 0, s.i), intent: emptyRef }),
    }
  }
  action exportTag(role: int): bool = {
    val s = vol.refs.get(role)
    all {
      Set(0, 2).contains(role), present(s), not(present(vol.intent)),
      not(FENCE_CALLBACK) or vol == dur,
      vol' = vol, dur' = dur, birth' = birth, outputs' = outputs,
      tags' = tags.union(Set(tagOf(vol, s))), callbackOK' = callbackOK,
    }
  }
  action callback(t: Tag, status: int, role: int): bool = {
    val s = vol.refs.get(role)
    val b = vol.bodies.get(s.i)
    all {
      tags.contains(t), Set(0, 2).contains(role), callbackMatches(vol, s, t),
      not(present(vol.intent)), verdict(t.hdr.v, status),
      val b = vol.bodies.get(s.i)
      // #521: an answer is yes or no; only yes latches, a no may become yes.
      status != unknown, b.status != yes or status == yes,
      vol' = resolve({ ...vol, bodies: vol.bodies.set(s.i, { ...b, status: status }) }, s.hdr.v, status),
      callbackOK' = (callbackOK and (vol.h == t.h and s.birth == t.birth and s.hdr == t.hdr)),
      dur' = dur, birth' = birth, tags' = tags, outputs' = outputs,
    }
  }
  // Lock publication and authority use data read through physical references.
  // Quorum existence is an input premise (pinExisting), not checked here.
  action lockPC = {
    val s = vol.refs.get(0)
    val vc = vol.refs.get(1)
    all {
      present(s), present(vc), s == vc, vol.vr == vol.r, vol.pc == 0,
      vol.bodies.get(s.i).status == yes, not(present(vol.intent)),
      change({ ...vol, lr: vol.r, lv: vol.bodies.get(s.i).hdr.v, pc: vol.bodies.get(s.i).hdr.v }),
    }
  }
  action publishPC = all {
    vol == dur, vol.pc > 0,
    vol' = vol, dur' = dur, birth' = birth, tags' = tags, callbackOK' = callbackOK,
    outputs' = outputs.union(Set({ h: vol.h, r: vol.r, v: vol.pc, kind: 0 })),
  }
  action decide = {
    val s = vol.refs.get(2)
    all {
      present(s), vol.bodies.get(s.i).status == yes, not(present(vol.intent)),
      change({ ...vol, decided: vol.bodies.get(s.i).hdr.v }),
    }
  }
  action publishDecision = all {
    vol == dur, vol.decided > 0,
    vol' = vol, dur' = dur, birth' = birth, tags' = tags, callbackOK' = callbackOK,
    outputs' = outputs.union(Set({ h: vol.h, r: vol.r, v: vol.decided, kind: 1 })),
  }
  action step = any {
    { nondet i = slots.oneOf(); nondet ci = regions.oneOf(); nondet v = values.oneOf();
      nondet status = Set(unknown, yes, no).oneOf(); nondet salt = Set(0, 1).oneOf();
      nondet r = 0.to(MAX_R).oneOf(); nondet role = Set(1, 2).oneOf();
      val hd = header(vol.h, vol.r, v, salt)
      any { installSlot(hd, status, i), aliasSlot(hd, status, i), freshCopy(v, status),
        pinExisting(role, ci, salt), pinOld(header(vol.h, r, v, salt), status, i, ci, salt),
        nextRound(ci, salt), stageProposal(v, i) }
    },
    { nondet role = Set(0, 2).oneOf(); exportTag(role) },
    { nondet t = tags.oneOf(); nondet status = Set(unknown, yes, no).oneOf();
      nondet role = Set(0, 2).oneOf(); callback(t, status, role) },
    dropSlot, completeProposal, lockPC, decide, publishPC, publishDecision,
    checkpoint, crash, nextHeight, stutter,
  }

  def wellFormed(x: Image): bool = all {
    0 <= x.h and x.h <= MAX_H, 0 <= x.r and x.r <= MAX_R,
    1 <= x.nextGen and x.nextGen <= MAX_GEN + 1,
    roles.forall(k => {
      val s = x.refs.get(k)
      not(present(s)) or all {
        slots.contains(s.i), s.hdr.h == x.h, s.gen > 0, s.gen < x.nextGen,
        s.birth > 0 and s.birth <= birth,
        x.bodies.get(s.i).hdr == s.hdr, x.bodies.get(s.i).gen == s.gen,
        x.bodies.get(s.i).birth == s.birth, verdict(s.hdr.v, x.bodies.get(s.i).status),
      }
    }),
    roles.forall(k => {
      val c = x.crefs.get(k)
      not(cpresent(c)) or (regions.contains(c.i) and x.certs.get(c.i) == c.digest and c.digest.h == x.h)
    }),
    not(present(x.refs.get(0))) or x.refs.get(0).hdr.r == x.r,
    Set(1, 2).forall(k => {
      val s = x.refs.get(k)
      val c = x.crefs.get(k)
      (present(s) == cpresent(c)) and (not(present(s)) or
        (c.digest.v == s.hdr.v and c.digest.r == s.hdr.r and c.digest.kind == k - 1))
    }),
    present(x.refs.get(1)) implies (x.vr == x.refs.get(1).hdr.r and x.bodies.get(x.refs.get(1).i).status == yes),
    (x.vr == -1) == not(present(x.refs.get(1))),
    x.lr <= x.vr and x.vr <= x.r,
    (x.lr == -1) == (x.lv == 0), x.lv == 0 or valid.contains(x.lv),
    x.pc == 0 or (x.lr == x.r and x.pc == x.lv),
    x.decided == 0 or (present(x.refs.get(2)) and x.decided == x.refs.get(2).hdr.v and valid.contains(x.decided)),
    not(present(x.intent)) or all {
      slots.contains(x.intent.i), x.intent.hdr.h == x.h, x.intent.hdr.r == x.r,
      x.bodies.get(x.intent.i).hdr == x.intent.hdr, x.bodies.get(x.intent.i).birth == x.intent.birth,
      x.bodies.get(x.intent.i).status == yes, x.intent.gen == 0,
      roles.forall(k => x.refs.get(k).i != x.intent.i),
    },
    freeRegions(x).size() >= 1,
    // Distinct acquisitions cannot share a generation, even for equal headers.
    roles.forall(a => roles.forall(b => {
      val s = x.refs.get(a)
      val t = x.refs.get(b)
      not(present(s) and present(t) and s.gen == t.gen) or (s.i == t.i and s.birth == t.birth)
    })),
  }
  // Strengthening required across crashes: no published tag can be newer than
  // either image, and a matching retained generation names the same acquisition.
  pure def tagImage(x: Image, t: Tag): bool = all {
    x.h >= t.h,
    x.h == t.h implies all {
      x.nextGen > t.gen,
      roles.forall(k => {
        val s = x.refs.get(k)
        not(present(s) and s.gen == t.gen) or (s.birth == t.birth and s.hdr == t.hdr)
      }),
    },
  }
  val referenceSafety = wellFormed(vol) and wellFormed(dur)
  val noCallbackABA = callbackOK
  val validOutputs = outputs.forall(o => valid.contains(o.v))
  // One correct local authority cannot publish two nonnil PCs in one (h,r),
  // or two decisions at one height. Cross-node agreement is a kernel obligation.
  val localNonEquivocation = outputs.forall(a => outputs.forall(b =>
    a.h != b.h or a.kind != b.kind or (a.kind == 0 and a.r != b.r) or a.v == b.v))
  val safety = referenceSafety and noCallbackABA and validOutputs and localNonEquivocation
  val inductive = safety and birth >= 0 and birth <= MAX_BIRTH and
    tags.forall(t => t.birth > 0 and t.birth <= birth and t.gen > 0 and t.gen <= MAX_GEN and
      tagImage(vol, t) and tagImage(dur, t))
}

module retention_ok {
  import retention(MAX_H = 1, MAX_R = 1, MAX_GEN = 4, MAX_BIRTH = 6,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).*
}
module retention_no_generation {
  import retention(MAX_H = 1, MAX_R = 1, MAX_GEN = 4, MAX_BIRTH = 6,
    CHECK_GENERATION = false, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).*
}
module retention_no_fence {
  import retention(MAX_H = 1, MAX_R = 1, MAX_GEN = 4, MAX_BIRTH = 6,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = false, PROTECT_INTENT = true).*
}
