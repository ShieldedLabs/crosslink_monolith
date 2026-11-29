// Smaller named scalar-leaf instance: h=0, rounds0/1,3generations/3births.
// All original step guards retained; MAX_H=0 disables only higher-height INIT.
// Unlike retention_combined.qnt, no image map chooses a record-valued codomain.
// Each leaf is chosen independently; no list of reachable examples is used.
module retention_combined_direct_small {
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

  // Exact field-factorization of the correlated tag/output Cartesian domains.
  pure def typedTag(t: Tag): bool = all {
    t.h.in(0.to(0)), t.hdr.h == t.h,
    t.hdr.r.in(0.to(1)), t.hdr.v.in(values), t.hdr.salt.in(Set(0, 1)),
    t.gen.in(1.to(3)), t.birth.in(1.to(3)),
  }
  pure def typedOutput(o: Output): bool = all {
    o.h.in(0.to(0)), o.r.in(0.to(1)), o.v.in(values), o.kind.in(Set(0, 1)),
  }
  pure def weakInvAt(x: Image, y: Image, clock: int, ts: Set[Tag], os: Set[Output], ok: bool): bool = all {
    typedImage(x), typedImage(y), clock.in(0.to(3)),
    ts.forall(t => typedTag(t)), os.forall(o => typedOutput(o)), ok,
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

  pure def semanticInvAt(x: Image, y: Image, clock: int, ts: Set[Tag], os: Set[Output], ok: bool): bool = all {
    ok, wf(x, clock), wf(y, clock),
    ts.forall(t => t.birth <= clock and tagImage(x, t) and tagImage(y, t)),
    os.forall(o => valid.contains(o.v)),
    os.forall(a => os.forall(b =>
      a.h != b.h or a.kind != b.kind or (a.kind == 0 and a.r != b.r) or a.v == b.v)),
    imageStrength(x, clock, os), imageStrength(y, clock, os),
    x.h >= y.h, x.h == y.h implies x.r >= y.r,
  }
  action arbitraryInit = {
    nondet ih_0 = Set(0).oneOf()
    nondet ih_1 = Set(0).oneOf()
    nondet ir_0 = 0.to(1).oneOf()
    nondet ir_1 = 0.to(1).oneOf()
    nondet ng_0 = 1.to(4).oneOf()
    nondet ng_1 = 1.to(4).oneOf()
    nondet bh_h_0_0 = (-1).to(0).oneOf()
    nondet bh_h_0_1 = (-1).to(0).oneOf()
    nondet bh_h_0_2 = (-1).to(0).oneOf()
    nondet bh_h_1_0 = (-1).to(0).oneOf()
    nondet bh_h_1_1 = (-1).to(0).oneOf()
    nondet bh_h_1_2 = (-1).to(0).oneOf()
    nondet bh_r_0_0 = (-1).to(1).oneOf()
    nondet bh_r_0_1 = (-1).to(1).oneOf()
    nondet bh_r_0_2 = (-1).to(1).oneOf()
    nondet bh_r_1_0 = (-1).to(1).oneOf()
    nondet bh_r_1_1 = (-1).to(1).oneOf()
    nondet bh_r_1_2 = (-1).to(1).oneOf()
    nondet bh_v_0_0 = 0.to(3).oneOf()
    nondet bh_v_0_1 = 0.to(3).oneOf()
    nondet bh_v_0_2 = 0.to(3).oneOf()
    nondet bh_v_1_0 = 0.to(3).oneOf()
    nondet bh_v_1_1 = 0.to(3).oneOf()
    nondet bh_v_1_2 = 0.to(3).oneOf()
    nondet bh_salt_0_0 = Set(0, 1).oneOf()
    nondet bh_salt_0_1 = Set(0, 1).oneOf()
    nondet bh_salt_0_2 = Set(0, 1).oneOf()
    nondet bh_salt_1_0 = Set(0, 1).oneOf()
    nondet bh_salt_1_1 = Set(0, 1).oneOf()
    nondet bh_salt_1_2 = Set(0, 1).oneOf()
    nondet bg_0_0 = 0.to(3).oneOf()
    nondet bg_0_1 = 0.to(3).oneOf()
    nondet bg_0_2 = 0.to(3).oneOf()
    nondet bg_1_0 = 0.to(3).oneOf()
    nondet bg_1_1 = 0.to(3).oneOf()
    nondet bg_1_2 = 0.to(3).oneOf()
    nondet bb_0_0 = 0.to(3).oneOf()
    nondet bb_0_1 = 0.to(3).oneOf()
    nondet bb_0_2 = 0.to(3).oneOf()
    nondet bb_1_0 = 0.to(3).oneOf()
    nondet bb_1_1 = 0.to(3).oneOf()
    nondet bb_1_2 = 0.to(3).oneOf()
    nondet bs_0_0 = 0.to(2).oneOf()
    nondet bs_0_1 = 0.to(2).oneOf()
    nondet bs_0_2 = 0.to(2).oneOf()
    nondet bs_1_0 = 0.to(2).oneOf()
    nondet bs_1_1 = 0.to(2).oneOf()
    nondet bs_1_2 = 0.to(2).oneOf()
    nondet cs_h_0_0 = (-1).to(0).oneOf()
    nondet cs_h_0_1 = (-1).to(0).oneOf()
    nondet cs_h_0_2 = (-1).to(0).oneOf()
    nondet cs_h_0_3 = (-1).to(0).oneOf()
    nondet cs_h_1_0 = (-1).to(0).oneOf()
    nondet cs_h_1_1 = (-1).to(0).oneOf()
    nondet cs_h_1_2 = (-1).to(0).oneOf()
    nondet cs_h_1_3 = (-1).to(0).oneOf()
    nondet cs_r_0_0 = (-1).to(1).oneOf()
    nondet cs_r_0_1 = (-1).to(1).oneOf()
    nondet cs_r_0_2 = (-1).to(1).oneOf()
    nondet cs_r_0_3 = (-1).to(1).oneOf()
    nondet cs_r_1_0 = (-1).to(1).oneOf()
    nondet cs_r_1_1 = (-1).to(1).oneOf()
    nondet cs_r_1_2 = (-1).to(1).oneOf()
    nondet cs_r_1_3 = (-1).to(1).oneOf()
    nondet cs_v_0_0 = 0.to(3).oneOf()
    nondet cs_v_0_1 = 0.to(3).oneOf()
    nondet cs_v_0_2 = 0.to(3).oneOf()
    nondet cs_v_0_3 = 0.to(3).oneOf()
    nondet cs_v_1_0 = 0.to(3).oneOf()
    nondet cs_v_1_1 = 0.to(3).oneOf()
    nondet cs_v_1_2 = 0.to(3).oneOf()
    nondet cs_v_1_3 = 0.to(3).oneOf()
    nondet cs_kind_0_0 = (-1).to(2).oneOf()
    nondet cs_kind_0_1 = (-1).to(2).oneOf()
    nondet cs_kind_0_2 = (-1).to(2).oneOf()
    nondet cs_kind_0_3 = (-1).to(2).oneOf()
    nondet cs_kind_1_0 = (-1).to(2).oneOf()
    nondet cs_kind_1_1 = (-1).to(2).oneOf()
    nondet cs_kind_1_2 = (-1).to(2).oneOf()
    nondet cs_kind_1_3 = (-1).to(2).oneOf()
    nondet cs_salt_0_0 = Set(0, 1).oneOf()
    nondet cs_salt_0_1 = Set(0, 1).oneOf()
    nondet cs_salt_0_2 = Set(0, 1).oneOf()
    nondet cs_salt_0_3 = Set(0, 1).oneOf()
    nondet cs_salt_1_0 = Set(0, 1).oneOf()
    nondet cs_salt_1_1 = Set(0, 1).oneOf()
    nondet cs_salt_1_2 = Set(0, 1).oneOf()
    nondet cs_salt_1_3 = Set(0, 1).oneOf()
    nondet ri_0_0 = (-1).to(2).oneOf()
    nondet ri_0_1 = (-1).to(2).oneOf()
    nondet ri_0_2 = (-1).to(2).oneOf()
    nondet ri_1_0 = (-1).to(2).oneOf()
    nondet ri_1_1 = (-1).to(2).oneOf()
    nondet ri_1_2 = (-1).to(2).oneOf()
    nondet rh_h_0_0 = (-1).to(0).oneOf()
    nondet rh_h_0_1 = (-1).to(0).oneOf()
    nondet rh_h_0_2 = (-1).to(0).oneOf()
    nondet rh_h_1_0 = (-1).to(0).oneOf()
    nondet rh_h_1_1 = (-1).to(0).oneOf()
    nondet rh_h_1_2 = (-1).to(0).oneOf()
    nondet rh_r_0_0 = (-1).to(1).oneOf()
    nondet rh_r_0_1 = (-1).to(1).oneOf()
    nondet rh_r_0_2 = (-1).to(1).oneOf()
    nondet rh_r_1_0 = (-1).to(1).oneOf()
    nondet rh_r_1_1 = (-1).to(1).oneOf()
    nondet rh_r_1_2 = (-1).to(1).oneOf()
    nondet rh_v_0_0 = 0.to(3).oneOf()
    nondet rh_v_0_1 = 0.to(3).oneOf()
    nondet rh_v_0_2 = 0.to(3).oneOf()
    nondet rh_v_1_0 = 0.to(3).oneOf()
    nondet rh_v_1_1 = 0.to(3).oneOf()
    nondet rh_v_1_2 = 0.to(3).oneOf()
    nondet rh_salt_0_0 = Set(0, 1).oneOf()
    nondet rh_salt_0_1 = Set(0, 1).oneOf()
    nondet rh_salt_0_2 = Set(0, 1).oneOf()
    nondet rh_salt_1_0 = Set(0, 1).oneOf()
    nondet rh_salt_1_1 = Set(0, 1).oneOf()
    nondet rh_salt_1_2 = Set(0, 1).oneOf()
    nondet rg_0_0 = 0.to(3).oneOf()
    nondet rg_0_1 = 0.to(3).oneOf()
    nondet rg_0_2 = 0.to(3).oneOf()
    nondet rg_1_0 = 0.to(3).oneOf()
    nondet rg_1_1 = 0.to(3).oneOf()
    nondet rg_1_2 = 0.to(3).oneOf()
    nondet rb_0_0 = 0.to(3).oneOf()
    nondet rb_0_1 = 0.to(3).oneOf()
    nondet rb_0_2 = 0.to(3).oneOf()
    nondet rb_1_0 = 0.to(3).oneOf()
    nondet rb_1_1 = 0.to(3).oneOf()
    nondet rb_1_2 = 0.to(3).oneOf()
    nondet ci_0_0 = (-1).to(3).oneOf()
    nondet ci_0_1 = (-1).to(3).oneOf()
    nondet ci_0_2 = (-1).to(3).oneOf()
    nondet ci_1_0 = (-1).to(3).oneOf()
    nondet ci_1_1 = (-1).to(3).oneOf()
    nondet ci_1_2 = (-1).to(3).oneOf()
    nondet cd_h_0_0 = (-1).to(0).oneOf()
    nondet cd_h_0_1 = (-1).to(0).oneOf()
    nondet cd_h_0_2 = (-1).to(0).oneOf()
    nondet cd_h_1_0 = (-1).to(0).oneOf()
    nondet cd_h_1_1 = (-1).to(0).oneOf()
    nondet cd_h_1_2 = (-1).to(0).oneOf()
    nondet cd_r_0_0 = (-1).to(1).oneOf()
    nondet cd_r_0_1 = (-1).to(1).oneOf()
    nondet cd_r_0_2 = (-1).to(1).oneOf()
    nondet cd_r_1_0 = (-1).to(1).oneOf()
    nondet cd_r_1_1 = (-1).to(1).oneOf()
    nondet cd_r_1_2 = (-1).to(1).oneOf()
    nondet cd_v_0_0 = 0.to(3).oneOf()
    nondet cd_v_0_1 = 0.to(3).oneOf()
    nondet cd_v_0_2 = 0.to(3).oneOf()
    nondet cd_v_1_0 = 0.to(3).oneOf()
    nondet cd_v_1_1 = 0.to(3).oneOf()
    nondet cd_v_1_2 = 0.to(3).oneOf()
    nondet cd_kind_0_0 = (-1).to(2).oneOf()
    nondet cd_kind_0_1 = (-1).to(2).oneOf()
    nondet cd_kind_0_2 = (-1).to(2).oneOf()
    nondet cd_kind_1_0 = (-1).to(2).oneOf()
    nondet cd_kind_1_1 = (-1).to(2).oneOf()
    nondet cd_kind_1_2 = (-1).to(2).oneOf()
    nondet cd_salt_0_0 = Set(0, 1).oneOf()
    nondet cd_salt_0_1 = Set(0, 1).oneOf()
    nondet cd_salt_0_2 = Set(0, 1).oneOf()
    nondet cd_salt_1_0 = Set(0, 1).oneOf()
    nondet cd_salt_1_1 = Set(0, 1).oneOf()
    nondet cd_salt_1_2 = Set(0, 1).oneOf()
    nondet ii_0 = (-1).to(2).oneOf()
    nondet ii_1 = (-1).to(2).oneOf()
    nondet ihd_h_0 = (-1).to(0).oneOf()
    nondet ihd_h_1 = (-1).to(0).oneOf()
    nondet ihd_r_0 = (-1).to(1).oneOf()
    nondet ihd_r_1 = (-1).to(1).oneOf()
    nondet ihd_v_0 = 0.to(3).oneOf()
    nondet ihd_v_1 = 0.to(3).oneOf()
    nondet ihd_salt_0 = Set(0, 1).oneOf()
    nondet ihd_salt_1 = Set(0, 1).oneOf()
    nondet ig_0 = 0.to(3).oneOf()
    nondet ig_1 = 0.to(3).oneOf()
    nondet ib_0 = 0.to(3).oneOf()
    nondet ib_1 = 0.to(3).oneOf()
    nondet lr_0 = (-1).to(1).oneOf()
    nondet lr_1 = (-1).to(1).oneOf()
    nondet lv_0 = 0.to(3).oneOf()
    nondet lv_1 = 0.to(3).oneOf()
    nondet vr_0 = (-1).to(1).oneOf()
    nondet vr_1 = (-1).to(1).oneOf()
    nondet dv_0 = 0.to(3).oneOf()
    nondet dv_1 = 0.to(3).oneOf()
    nondet pcv_0 = 0.to(3).oneOf()
    nondet pcv_1 = 0.to(3).oneOf()
    nondet clock = 0.to(3).oneOf()
    nondet ts = tagDomain.powerset().oneOf()
    nondet os = outputDomain.powerset().oneOf()
    nondet ok = Set(false, true).oneOf()
    val x0 = {
      h: ih_0, r: ir_0, nextGen: ng_0,
      bodies: Map(0 -> { hdr: header(bh_h_0_0, bh_r_0_0, bh_v_0_0, bh_salt_0_0), gen: bg_0_0,
        birth: bb_0_0, status: bs_0_0 }, 1 -> { hdr: header(bh_h_0_1, bh_r_0_1, bh_v_0_1, bh_salt_0_1), gen: bg_0_1,
        birth: bb_0_1, status: bs_0_1 }, 2 -> { hdr: header(bh_h_0_2, bh_r_0_2, bh_v_0_2, bh_salt_0_2), gen: bg_0_2,
        birth: bb_0_2, status: bs_0_2 }),
      certs: Map(0 -> cert(cs_h_0_0, cs_r_0_0, cs_v_0_0, cs_kind_0_0, cs_salt_0_0), 1 -> cert(cs_h_0_1, cs_r_0_1, cs_v_0_1, cs_kind_0_1, cs_salt_0_1), 2 -> cert(cs_h_0_2, cs_r_0_2, cs_v_0_2, cs_kind_0_2, cs_salt_0_2), 3 -> cert(cs_h_0_3, cs_r_0_3, cs_v_0_3, cs_kind_0_3, cs_salt_0_3)),
      refs: Map(0 -> { i: ri_0_0, hdr: header(rh_h_0_0, rh_r_0_0, rh_v_0_0, rh_salt_0_0),
        gen: rg_0_0, birth: rb_0_0 }, 1 -> { i: ri_0_1, hdr: header(rh_h_0_1, rh_r_0_1, rh_v_0_1, rh_salt_0_1),
        gen: rg_0_1, birth: rb_0_1 }, 2 -> { i: ri_0_2, hdr: header(rh_h_0_2, rh_r_0_2, rh_v_0_2, rh_salt_0_2),
        gen: rg_0_2, birth: rb_0_2 }),
      crefs: Map(0 -> { i: ci_0_0, digest: cert(cd_h_0_0, cd_r_0_0, cd_v_0_0, cd_kind_0_0, cd_salt_0_0) }, 1 -> { i: ci_0_1, digest: cert(cd_h_0_1, cd_r_0_1, cd_v_0_1, cd_kind_0_1, cd_salt_0_1) }, 2 -> { i: ci_0_2, digest: cert(cd_h_0_2, cd_r_0_2, cd_v_0_2, cd_kind_0_2, cd_salt_0_2) }),
      intent: { i: ii_0, hdr: header(ihd_h_0, ihd_r_0, ihd_v_0, ihd_salt_0), gen: ig_0, birth: ib_0 },
      lr: lr_0, lv: lv_0, vr: vr_0, decided: dv_0, pc: pcv_0,
    }
    val x1 = {
      h: ih_1, r: ir_1, nextGen: ng_1,
      bodies: Map(0 -> { hdr: header(bh_h_1_0, bh_r_1_0, bh_v_1_0, bh_salt_1_0), gen: bg_1_0,
        birth: bb_1_0, status: bs_1_0 }, 1 -> { hdr: header(bh_h_1_1, bh_r_1_1, bh_v_1_1, bh_salt_1_1), gen: bg_1_1,
        birth: bb_1_1, status: bs_1_1 }, 2 -> { hdr: header(bh_h_1_2, bh_r_1_2, bh_v_1_2, bh_salt_1_2), gen: bg_1_2,
        birth: bb_1_2, status: bs_1_2 }),
      certs: Map(0 -> cert(cs_h_1_0, cs_r_1_0, cs_v_1_0, cs_kind_1_0, cs_salt_1_0), 1 -> cert(cs_h_1_1, cs_r_1_1, cs_v_1_1, cs_kind_1_1, cs_salt_1_1), 2 -> cert(cs_h_1_2, cs_r_1_2, cs_v_1_2, cs_kind_1_2, cs_salt_1_2), 3 -> cert(cs_h_1_3, cs_r_1_3, cs_v_1_3, cs_kind_1_3, cs_salt_1_3)),
      refs: Map(0 -> { i: ri_1_0, hdr: header(rh_h_1_0, rh_r_1_0, rh_v_1_0, rh_salt_1_0),
        gen: rg_1_0, birth: rb_1_0 }, 1 -> { i: ri_1_1, hdr: header(rh_h_1_1, rh_r_1_1, rh_v_1_1, rh_salt_1_1),
        gen: rg_1_1, birth: rb_1_1 }, 2 -> { i: ri_1_2, hdr: header(rh_h_1_2, rh_r_1_2, rh_v_1_2, rh_salt_1_2),
        gen: rg_1_2, birth: rb_1_2 }),
      crefs: Map(0 -> { i: ci_1_0, digest: cert(cd_h_1_0, cd_r_1_0, cd_v_1_0, cd_kind_1_0, cd_salt_1_0) }, 1 -> { i: ci_1_1, digest: cert(cd_h_1_1, cd_r_1_1, cd_v_1_1, cd_kind_1_1, cd_salt_1_1) }, 2 -> { i: ci_1_2, digest: cert(cd_h_1_2, cd_r_1_2, cd_v_1_2, cd_kind_1_2, cd_salt_1_2) }),
      intent: { i: ii_1, hdr: header(ihd_h_1, ihd_r_1, ihd_v_1, ihd_salt_1), gen: ig_1, birth: ib_1 },
      lr: lr_1, lv: lv_1, vr: vr_1, decided: dv_1, pc: pcv_1,
    }
    all {
      semanticInvAt(x0, x1, clock, ts, os, ok),
      vol' = x0, dur' = x1, birth' = clock,
      tags' = ts, outputs' = os, callbackOK' = ok,
    }
  }
}
module retention_combined_direct_small_monitor {
  import retention_combined_direct_small(MAX_H = 0, MAX_R = 1, MAX_GEN = 3, MAX_BIRTH = 3,
    CHECK_GENERATION = true, CHECK_HEIGHT = true, FENCE_CALLBACK = true, PROTECT_INTENT = true).*
  var didStep: bool
  action monitorInit = all { arbitraryInit, didStep' = false }
  action monitorRealInit = all { init, didStep' = false }
  action monitorStep = all { step, didStep' = true }
  action monitorStutter = all { stutter, didStep' = didStep }
  val monitorProof = (not(didStep) or proofAtom) == true
}
