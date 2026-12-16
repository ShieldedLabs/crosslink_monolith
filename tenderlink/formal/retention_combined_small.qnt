// Smaller named scalar-leaf instance: h=0, rounds0/1,3generations/3births.
// All original step guards retained; MAX_H=0 disables only higher-height INIT.
// Unlike retention_combined.qnt, no image map chooses a record-valued codomain.
// Each leaf is chosen independently; no list of reachable examples is used.
module retention_combined_small {
  import retention(MAX_H = 0, MAX_R = 1, MAX_GEN = 3, MAX_BIRTH = 3,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).* from "./retention"
  export retention.*
  pure val imageKeys = Set(0, 1)
  pure val hdrDomain = tuples((-1).to(0), (-1).to(1), 0.to(3), Set(0, 1))
    .map(t => header(t._1, t._2, t._3, t._4))
  pure val certDomain = tuples((-1).to(0), (-1).to(1), 0.to(3), (-1).to(2), Set(0, 1))
    .map(t => cert(t._1, t._2, t._3, t._4, t._5))
  pure val tagDomain = tuples(Set(0), 0.to(1), values, Set(0, 1), 1.to(3), 1.to(3))
    .map(t => { h: t._1, hdr: header(t._1, t._2, t._3, t._4), gen: t._5, birth: t._6 })
  pure val outputDomain = tuples(Set(0), 0.to(1), values, Set(0, 1))
    .map(t => { h: t._1, r: t._2, v: t._3, kind: t._4 })

  // Exact Cartesian-membership factorization: records have only these fields.
  pure def typedHeader(hd: Header): bool = all {
    hd.h.in((-1).to(0)), hd.r.in((-1).to(1)), hd.v.in(0.to(3)), hd.salt.in(Set(0, 1)),
  }
  pure def typedCert(c: Cert): bool = all {
    c.h.in((-1).to(0)), c.r.in((-1).to(1)), c.v.in(0.to(3)),
    c.kind.in((-1).to(2)), c.salt.in(Set(0, 1)),
  }
  pure def typedImage(x: Image): bool = all {
    x.h.in(Set(0)), x.r.in(0.to(1)), x.nextGen.in(1.to(4)),
    x.bodies.keys() == slots, x.certs.keys() == regions,
    regions.forall(i => typedCert(x.certs.get(i))),
    x.refs.keys() == roles, x.crefs.keys() == roles,
    slots.forall(i => all { typedHeader(x.bodies.get(i).hdr),
      x.bodies.get(i).gen.in(0.to(3)), x.bodies.get(i).birth.in(0.to(3)),
      x.bodies.get(i).status.in(0.to(2)) }),
    roles.forall(k => all { typedRef(x.refs.get(k)),
      x.crefs.get(k).i.in((-1).to(3)), typedCert(x.crefs.get(k).digest) }),
    typedRef(x.intent), x.lr.in((-1).to(1)), x.lv.in(0.to(3)), x.vr.in((-1).to(1)),
    x.decided.in(0.to(3)), x.pc.in(0.to(3)),
  }
  pure def typedRef(s: Ref): bool = all {
    s.i.in((-1).to(2)), typedHeader(s.hdr), s.gen.in(0.to(3)), s.birth.in(0.to(3)),
  }
  pure def wf(x: Image, clock: int): bool = all {
    0 <= x.h and x.h <= MAX_H, 0 <= x.r and x.r <= MAX_R,
    1 <= x.nextGen and x.nextGen <= MAX_GEN + 1,
    roles.forall(k => {
      val s = x.refs.get(k)
      not(present(s)) or all {
        slots.contains(s.i), s.hdr.h == x.h, s.gen > 0, s.gen < x.nextGen,
        s.birth > 0 and s.birth <= clock,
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

  pure def weakInvAt(x: Image, y: Image, clock: int, ts: Set[Tag], os: Set[Output], ok: bool): bool = all {
    typedImage(x), typedImage(y), clock.in(0.to(3)),
    ts.subseteq(tagDomain), os.subseteq(outputDomain), ok,
    wf(x, clock), wf(y, clock),
    ts.forall(t => t.birth <= clock and tagImage(x, t) and tagImage(y, t)),
    os.forall(o => valid.contains(o.v)),
    os.forall(a => os.forall(b =>
      a.h != b.h or a.kind != b.kind or (a.kind == 0 and a.r != b.r) or a.v == b.v)),
  }
  // These are state invariants, never added to the operational step guards.
  pure def imageStrength(x: Image, clock: int, os: Set[Output]): bool = all {
    roles.forall(k => not(present(x.refs.get(k))) or
      (x.refs.get(k).hdr.r.in(0.to(1)) and x.refs.get(k).hdr.v.in(values))),
    not(present(x.intent)) or all {
      x.intent.birth > 0, x.intent.birth <= clock,
      x.bodies.get(x.intent.i).gen == 0, x.intent.hdr.v.in(valid),
    },
    os.forall(o => all {
      x.h >= o.h,
      x.h == o.h implies all {
        o.kind == 1 implies x.decided == o.v,
        o.kind == 0 implies (x.r >= o.r and (x.r == o.r implies x.pc == o.v)),
      },
    }),
  }
  pure def invAt(x: Image, y: Image, clock: int, ts: Set[Tag], os: Set[Output], ok: bool): bool = all {
    weakInvAt(x, y, clock, ts, os, ok),
    imageStrength(x, clock, os), imageStrength(y, clock, os),
    x.h >= y.h, x.h == y.h implies x.r >= y.r,
  }
  val weakProof = weakInvAt(vol, dur, birth, tags, outputs, callbackOK)
  val proof = invAt(vol, dur, birth, tags, outputs, callbackOK)
  // Boolean equality is equivalent, but keeps VCGen from splitting the outer AND.
  val proofAtom = proof == true
  val projectionAtom = (proof implies safety) == true

  // A compact symbolic Cartesian generator. Map columns are independent,
  // including garbage in unreferenced body/certificate positions.
  action arbitraryInit = {
    nondet ih = imageKeys.setOfMaps(Set(0)).oneOf()
    nondet ir = imageKeys.setOfMaps(0.to(1)).oneOf()
    nondet ng = imageKeys.setOfMaps(1.to(4)).oneOf()
    nondet bh_h = tuples(imageKeys, slots).setOfMaps((-1).to(0)).oneOf()
    nondet bh_r = tuples(imageKeys, slots).setOfMaps((-1).to(1)).oneOf()
    nondet bh_v = tuples(imageKeys, slots).setOfMaps(0.to(3)).oneOf()
    nondet bh_salt = tuples(imageKeys, slots).setOfMaps(Set(0, 1)).oneOf()
    nondet bg = tuples(imageKeys, slots).setOfMaps(0.to(3)).oneOf()
    nondet bb = tuples(imageKeys, slots).setOfMaps(0.to(3)).oneOf()
    nondet bs = tuples(imageKeys, slots).setOfMaps(0.to(2)).oneOf()
    nondet cs_h = tuples(imageKeys, regions).setOfMaps((-1).to(0)).oneOf()
    nondet cs_r = tuples(imageKeys, regions).setOfMaps((-1).to(1)).oneOf()
    nondet cs_v = tuples(imageKeys, regions).setOfMaps(0.to(3)).oneOf()
    nondet cs_kind = tuples(imageKeys, regions).setOfMaps((-1).to(2)).oneOf()
    nondet cs_salt = tuples(imageKeys, regions).setOfMaps(Set(0, 1)).oneOf()
    nondet ri = tuples(imageKeys, roles).setOfMaps((-1).to(2)).oneOf()
    nondet rh_h = tuples(imageKeys, roles).setOfMaps((-1).to(0)).oneOf()
    nondet rh_r = tuples(imageKeys, roles).setOfMaps((-1).to(1)).oneOf()
    nondet rh_v = tuples(imageKeys, roles).setOfMaps(0.to(3)).oneOf()
    nondet rh_salt = tuples(imageKeys, roles).setOfMaps(Set(0, 1)).oneOf()
    nondet rg = tuples(imageKeys, roles).setOfMaps(0.to(3)).oneOf()
    nondet rb = tuples(imageKeys, roles).setOfMaps(0.to(3)).oneOf()
    nondet ci = tuples(imageKeys, roles).setOfMaps((-1).to(3)).oneOf()
    nondet cd_h = tuples(imageKeys, roles).setOfMaps((-1).to(0)).oneOf()
    nondet cd_r = tuples(imageKeys, roles).setOfMaps((-1).to(1)).oneOf()
    nondet cd_v = tuples(imageKeys, roles).setOfMaps(0.to(3)).oneOf()
    nondet cd_kind = tuples(imageKeys, roles).setOfMaps((-1).to(2)).oneOf()
    nondet cd_salt = tuples(imageKeys, roles).setOfMaps(Set(0, 1)).oneOf()
    nondet ii = imageKeys.setOfMaps((-1).to(2)).oneOf()
    nondet ihd_h = imageKeys.setOfMaps((-1).to(0)).oneOf()
    nondet ihd_r = imageKeys.setOfMaps((-1).to(1)).oneOf()
    nondet ihd_v = imageKeys.setOfMaps(0.to(3)).oneOf()
    nondet ihd_salt = imageKeys.setOfMaps(Set(0, 1)).oneOf()
    nondet ig = imageKeys.setOfMaps(0.to(3)).oneOf()
    nondet ib = imageKeys.setOfMaps(0.to(3)).oneOf()
    nondet lr = imageKeys.setOfMaps((-1).to(1)).oneOf()
    nondet lv = imageKeys.setOfMaps(0.to(3)).oneOf()
    nondet vr = imageKeys.setOfMaps((-1).to(1)).oneOf()
    nondet dv = imageKeys.setOfMaps(0.to(3)).oneOf()
    nondet pcv = imageKeys.setOfMaps(0.to(3)).oneOf()
    nondet clock = 0.to(3).oneOf()
    nondet ts = tagDomain.powerset().oneOf()
    nondet os = outputDomain.powerset().oneOf()
    nondet ok = Set(false, true).oneOf()
    val imgs = imageKeys.mapBy(j => {
      h: ih.get(j), r: ir.get(j), nextGen: ng.get(j),
      bodies: slots.mapBy(i => { hdr: header(bh_h.get((j, i)), bh_r.get((j, i)), bh_v.get((j, i)), bh_salt.get((j, i))), gen: bg.get((j, i)),
        birth: bb.get((j, i)), status: bs.get((j, i)) }),
      certs: regions.mapBy(i => cert(cs_h.get((j, i)), cs_r.get((j, i)), cs_v.get((j, i)), cs_kind.get((j, i)), cs_salt.get((j, i)))),
      refs: roles.mapBy(k => { i: ri.get((j, k)), hdr: header(rh_h.get((j, k)), rh_r.get((j, k)), rh_v.get((j, k)), rh_salt.get((j, k))),
        gen: rg.get((j, k)), birth: rb.get((j, k)) }),
      crefs: roles.mapBy(k => { i: ci.get((j, k)), digest: cert(cd_h.get((j, k)), cd_r.get((j, k)), cd_v.get((j, k)), cd_kind.get((j, k)), cd_salt.get((j, k))) }),
      intent: { i: ii.get(j), hdr: header(ihd_h.get(j), ihd_r.get(j), ihd_v.get(j), ihd_salt.get(j)), gen: ig.get(j), birth: ib.get(j) },
      lr: lr.get(j), lv: lv.get(j), vr: vr.get(j), decided: dv.get(j), pc: pcv.get(j),
    })
    all {
      invAt(imgs.get(0), imgs.get(1), clock, ts, os, ok),
      vol' = imgs.get(0), dur' = imgs.get(1), birth' = clock,
      tags' = ts, outputs' = os, callbackOK' = ok,
    }
  }
}

// Rebind re-exported parameters at the outer verification boundary as well.
module retention_combined_small_ok {
  import retention_combined_small(MAX_H = 0, MAX_R = 1, MAX_GEN = 3, MAX_BIRTH = 3,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).*
}
