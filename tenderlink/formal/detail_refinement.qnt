// Finite inductive obligations for ORIGINAL engine::fullStep.
// No desired next-state condition is an action guard. See DETAIL_REFINEMENT.md.
module detailRefinement {
  import engine(WEIGHTS = Map(0 -> 3, 1 -> 3, 2 -> 1, 3 -> 1), FAULTY = Set(2, 3),
    MAX_ROUND = 1, VALUES = Set(1, 2), VALID = Set(1, 2)) as d from "./engine"

  pure val members = Set(0, 1, 2, 3)
  pure val correct = Set(0, 1)
  pure val rounds = Set(0, 1)
  pure val values = Set(0, 1, 2)
  pure val rowValues = Set(-1, 0, 1, 2)
  pure val roundOrAbsent = Set(-1, 0, 1)
  pure val voteUniverse = members.fold(Set(), (vs, p) => rounds.fold(vs, (rs, r) =>
    rs.union(d::byzantineVotes(p, r))))
  pure val headerUniverse = rounds.fold(Set(), (hs, r) => Set(1, 2).fold(hs, (vs, v) =>
    vs.union(d::byzantineHeaders(r, v))))
  pure val slotUniverse = headerUniverse.union(Set(d::noHeader))

  pure def hasVote(ss: Set[d::Vote], p: int, r: int, k: int): bool =
    ss.exists(v => v.signer == p and v.round == r and v.kind == k)
  pure def cert(ss: Set[d::Vote], r: int, k: int, v: int): bool =
    d::quorum(d::tupleSigners(ss, r, k, v))

  // Every retained leaf has an explicit finite domain. No full-state enumeration.
  pure def typedAt(ns: int -> d::Node, ss: Set[d::Vote], hs: Set[d::Header]): bool = and {
    ns.keys() == correct, ss.subseteq(voteUniverse), hs.subseteq(headerUniverse),
    d::allFaultyVotes.subseteq(ss), d::allFaultyHeaders.subseteq(hs),
    correct.forall(p => {
      val n = ns.get(p)
      and {
        rounds.contains(n.round), Set(0, 1, 2, 3).contains(n.phase),
        roundOrAbsent.contains(n.lockRound), values.contains(n.lockValue),
        roundOrAbsent.contains(n.validRound), values.contains(n.validValue),
        slotUniverse.contains(n.slot), slotUniverse.contains(n.pending),
        Set(0, 1, 2).contains(n.status), Set(0, 1, 2).contains(n.pendingStatus),
        values.contains(n.decision), rowValues.contains(n.ownPV), rowValues.contains(n.ownPC),
        n.pv.keys() == members, n.pc.keys() == members,
        members.forall(q => rowValues.contains(n.pv.get(q)) and rowValues.contains(n.pc.get(q))),
        n.entry.subseteq(voteUniverse),
      }
    }),
  }

  // Structural/causal facts only. No agreement, certificate agreement, unique
  // polkas, lock barrier, or "the next action refines" premise occurs here.
  pure def structuralAt(ns: int -> d::Node, ss: Set[d::Vote], hs: Set[d::Header]): bool = and {
    correct.forall(p => rounds.forall(r => Set(1, 2).forall(k =>
      ss.filter(v => v.signer == p and v.round == r and v.kind == k).map(v => v.value).size() <= 1))),
    correct.forall(p => {
      val n = ns.get(p)
      and {
        ss.filter(v => v.signer == p).forall(v => v.round <= n.round),
        values.forall(v => and {
          ss.contains(d::vote(p, n.round, 1, v)) == (n.ownPV == v),
          ss.contains(d::vote(p, n.round, 2, v)) == (n.ownPC == v),
        }),
        (n.ownPC != -1) implies n.ownPV != -1,
        (n.phase == 0) implies (n.ownPV == -1 and n.ownPC == -1),
        (n.phase == 1) implies (n.ownPV != -1 and n.ownPC == -1),
        (n.phase == 2) implies (n.ownPV != -1 and n.ownPC != -1),
        (n.validRound == n.round) implies Set(2, 3).contains(n.phase),
        d::rowVotes(n, 1).union(d::rowVotes(n, 2)).subseteq(ss),
        n.lockRound <= n.validRound, n.validRound <= n.round,
        (n.lockRound == -1) == (n.lockValue == 0),
        (n.validRound == -1) == (n.validValue == 0),
        (n.validRound != -1) implies cert(ss, n.validRound, 1, n.validValue),
        (n.lockRound != -1) implies cert(ss, n.lockRound, 1, n.lockValue),
        (n.ownPC > 0) implies (n.lockRound == n.round and n.lockValue == n.ownPC),
        n.hasSlot implies (n.slot.round == n.round and hs.contains(n.slot)),
        n.justified implies (n.hasSlot and n.slot.vr >= 0 and cert(ss, n.slot.vr, 1, n.slot.value)),
        n.hasPending implies (hs.contains(n.pending) and cert(ss, n.pending.round, 2, n.pending.value)),
        (n.phase == 3) == (n.decision != 0),
        (n.decision != 0) implies (n.hasPending and n.pendingStatus == 1 and n.decision == n.pending.value),
      }
    }),
  }
  pure def invAt(ns: int -> d::Node, ss: Set[d::Vote], hs: Set[d::Header]): bool =
    typedAt(ns, ss, hs) and structuralAt(ns, ss, hs)
  val inv = invAt(d::nodes, d::signed, d::headers)

  // Store the projected pre-state only for checking, never to restrict fullStep.
  var beforeKernel: KernelImage
  action capture = all { beforeKernel' = project(d::nodes, d::signed) }
  action init = all {
    d::init,
    beforeKernel' = project(correct.mapBy(_ => d::initialNode),
      d::allFaultyVotes.union(correct.map(p => d::vote(p, 0, 0, 0)))),
  }
  action step = all { capture, d::fullStep }
  action structuredStep = all { capture, d::step }
  action frameStep = all { capture, d::arbitraryFrame }
  action idle = all { capture, d::stutter }

  // All map/leaf choices are independent. For every invAt-state its columns
  // give choices here that reconstruct precisely that state (see completeness
  // argument in the report). Filtering is in the induction INITIALIZER only.
  action arbitraryInit = {
    nondet rs = correct.setOfMaps(rounds).oneOf()
    nondet phases = correct.setOfMaps(Set(0, 1, 2, 3)).oneOf()
    nondet lrs = correct.setOfMaps(roundOrAbsent).oneOf()
    nondet lvs = correct.setOfMaps(values).oneOf()
    nondet vrs = correct.setOfMaps(roundOrAbsent).oneOf()
    nondet vvs = correct.setOfMaps(values).oneOf()
    nondet slots = correct.setOfMaps(slotUniverse).oneOf()
    nondet hasSlots = correct.setOfMaps(Set(false, true)).oneOf()
    nondet justifieds = correct.setOfMaps(Set(false, true)).oneOf()
    nondet statuses = correct.setOfMaps(Set(0, 1, 2)).oneOf()
    nondet pendings = correct.setOfMaps(slotUniverse).oneOf()
    nondet hasPendings = correct.setOfMaps(Set(false, true)).oneOf()
    nondet pendingStatuses = correct.setOfMaps(Set(0, 1, 2)).oneOf()
    nondet decisions = correct.setOfMaps(values).oneOf()
    nondet ownPVs = correct.setOfMaps(rowValues).oneOf()
    nondet ownPCs = correct.setOfMaps(rowValues).oneOf()
    nondet pvs = tuples(correct, members).setOfMaps(rowValues).oneOf()
    nondet pcs = tuples(correct, members).setOfMaps(rowValues).oneOf()
    nondet entries = tuples(correct, voteUniverse).powerset().oneOf()
    nondet ss = voteUniverse.powerset().oneOf()
    nondet hs = headerUniverse.powerset().oneOf()
    val ns = correct.mapBy(p => {
      round: rs.get(p), phase: phases.get(p), lockRound: lrs.get(p), lockValue: lvs.get(p),
      validRound: vrs.get(p), validValue: vvs.get(p),
      slot: slots.get(p), hasSlot: hasSlots.get(p), justified: justifieds.get(p), status: statuses.get(p),
      pending: pendings.get(p), hasPending: hasPendings.get(p), pendingStatus: pendingStatuses.get(p),
      decision: decisions.get(p), ownPV: ownPVs.get(p), ownPC: ownPCs.get(p),
      pv: members.mapBy(q => pvs.get((p, q))), pc: members.mapBy(q => pcs.get((p, q))),
      entry: entries.filter(x => x._1 == p).map(x => x._2),
    })
    all {
      invAt(ns, ss, hs),
      d::nodes' = ns, d::signed' = ss, d::headers' = hs,
      beforeKernel' = project(ns, ss),
    }
  }

  type KernelImage = {
    pv: Set[(int, int, int)], pc: Set[(int, int, int)],
    round: int -> int, lockRound: int -> int, lockId: int -> int
  }
  pure def project(ns: int -> d::Node, ss: Set[d::Vote]): KernelImage = {
    pv: ss.filter(v => v.kind == 1).map(v => (v.signer, v.round, v.value)),
    pc: ss.filter(v => v.kind == 2).map(v => (v.signer, v.round, v.value)),
    round: correct.mapBy(p => ns.get(p).round),
    lockRound: correct.mapBy(p => ns.get(p).lockRound),
    lockId: correct.mapBy(p => ns.get(p).lockValue),
  }
  pure def kernelPolka(a: KernelImage, r: int, v: int): bool =
    d::quorum(members.filter(p => a.pv.contains((p, r, v))))
  pure def kernelVoted(vs: Set[(int, int, int)], p: int, r: int): bool =
    values.exists(v => vs.contains((p, r, v)))
  // Relational form of kernel.qnt:57-92, with the SAME finite constants.
  // Equality to each complete updated image includes every frame condition.
  pure def kernelNext(a: KernelImage, b: KernelImage): bool = or {
    b == a,
    correct.exists(p => rounds.exists(r =>
      r > a.round.get(p) and b == { ...a, round: a.round.set(p, r) })),
    correct.exists(p => values.exists(v => {
      val r = a.round.get(p)
      and {
        not(kernelVoted(a.pv, p, r)),
        v == 0 or a.lockRound.get(p) == -1 or a.lockId.get(p) == v or
          rounds.exists(vr => vr < r and a.lockRound.get(p) <= vr and kernelPolka(a, vr, v)),
        b == { ...a, pv: a.pv.union(Set((p, r, v))) },
      }
    })),
    correct.exists(p => values.exists(v => {
      val r = a.round.get(p)
      and {
        kernelVoted(a.pv, p, r), not(kernelVoted(a.pc, p, r)),
        v == 0 or kernelPolka(a, r, v),
        b == { ...a, pc: a.pc.union(Set((p, r, v))),
          lockRound: if (v == 0) a.lockRound else a.lockRound.set(p, r),
          lockId: if (v == 0) a.lockId else a.lockId.set(p, v) },
      }
    })),
  }
  val projection = kernelNext(beforeKernel, project(d::nodes, d::signed))
  val decisions = correct.forall(p => {
    val n = d::nodes.get(p)
    n.decision != 0 implies (n.hasPending and n.pendingStatus == 1 and
      n.decision == n.pending.value and cert(d::signed, n.pending.round, 2, n.decision))
  })
  val proof = inv and projection and decisions
  val initialProjection = project(d::nodes, d::signed) == {
    pv: tuples(Set(2, 3), rounds, values), pc: tuples(Set(2, 3), rounds, values),
    round: correct.mapBy(_ => 0), lockRound: correct.mapBy(_ => -1), lockId: correct.mapBy(_ => 0),
  }
  val baseProof = proof and initialProjection
  // Boolean equality preserves the predicate but requests one SMT obligation.
  val proofAtom = proof == true
  val baseProofAtom = baseProof == true

  action check(ok: bool): bool = all { capture, assert(ok), d::stutter }
  action publish(p, v) = all { capture, d::publish(p, v) }
  action deliverHeader(p, h, formA, status) = all { capture, d::deliverHeader(p, h, formA, status) }
  action pv(p, timeout) = all { capture, d::castPV(p, timeout) }
  action polka(p) = all { capture, d::polka(p) }
  action nilPC(p) = all { capture, d::nilPC(p) }
  action certificate(p, r, k, v) = all { capture, d::deliverCertificate(p, r, k, v) }
  action nextRound(p) = all { capture, d::timeoutRound(p) }
  action receiveDecision(p, h, status) = all { capture, d::receiveDecision(p, h, status) }
  action validatePending(p, status) = all { capture, d::validatePending(p, status) }
  action decide(p) = all { capture, d::decide(p) }
  action recover(p) = all { capture, d::recover(p) }

  run quorumReady = init.then(publish(0, 1)).then(check(proof))
    .then(deliverHeader(1, d::header(0, 1, -1), false, 1)).then(check(proof))
    .then(pv(0, false)).then(check(proof)).then(pv(1, false)).then(check(proof))
  run decisionReady = quorumReady
    .then(certificate(0, 0, 1, 1)).then(polka(0)).then(check(proof))
    .then(certificate(1, 0, 1, 1)).then(polka(1)).then(check(proof))
  run oldDecisionAfterRecoveryTest = decisionReady
    .then(certificate(0, 0, 2, 1)).then(nextRound(0)).then(check(proof))
    .then(recover(0)).then(check(proof))
    .then(receiveDecision(0, d::header(0, 1, -1), 0)).then(check(proof))
    .then(validatePending(0, 1)).then(decide(0)).then(check(proof))
    .then(check(d::nodes.get(0).round == 1 and d::nodes.get(0).decision == 1))
  run nilRetainsLockTest = decisionReady
    .then(certificate(0, 0, 2, 1)).then(nextRound(0)).then(check(proof))
    .then(pv(0, true)).then(check(proof)).then(nilPC(0)).then(check(proof))
    .then(check(d::nodes.get(0).lockRound == 0 and d::nodes.get(0).lockValue == 1))
  run lateVCWithoutLockTest = quorumReady.then(nilPC(0)).then(check(proof))
    .then(certificate(0, 0, 1, 1)).then(polka(0)).then(check(proof))
    .then(check(d::nodes.get(0).validRound == 0 and d::nodes.get(0).lockRound == -1))
  run otherValueDecisionTest = init.then(publish(0, 2))
    .then(deliverHeader(1, d::header(0, 2, -1), false, 1))
    .then(pv(0, false)).then(check(proof)).then(pv(1, false)).then(check(proof))
    .then(certificate(0, 0, 1, 2)).then(polka(0)).then(check(proof))
    .then(certificate(1, 0, 1, 2)).then(polka(1)).then(check(proof))
    .then(receiveDecision(1, d::header(0, 2, -1), 1)).then(decide(1)).then(check(proof))
    .then(check(d::nodes.get(1).decision == 2))
}
