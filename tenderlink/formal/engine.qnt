// Tenderlink retained-evidence safety model. See README.md for the abstraction boundary.
// The network has no FIFO, timeliness, eventual-delivery, or fairness axiom.
module engine {
  const WEIGHTS: int -> int
  const FAULTY: Set[int]
  const MAX_ROUND: int
  const VALUES: Set[int]
  const VALID: Set[int]

  pure val members = WEIGHTS.keys()
  pure val correct = members.exclude(FAULTY)
  pure val rounds = 0.to(MAX_ROUND)
  pure val nil = 0
  pure val absent = -1
  pure val propose = 0
  pure val prevote = 1
  pure val precommit = 2
  pure val decided = 3
  pure def weight(ss: Set[int]): int = ss.fold(0, (w, p) => w + WEIGHTS.get(p))
  pure val total = weight(members)
  pure def quorum(ss: Set[int]): bool = 3 * weight(ss) > 2 * total
  pure def witness(ss: Set[int]): bool = 3 * weight(ss) > total
  pure def leader(r: int): int = r % members.size()
  pure val parameterAssumptions = members.size() > 0 and members == 0.to(members.size() - 1) and
    members.forall(p => WEIGHTS.get(p) > 0) and FAULTY.subseteq(members) and
    3 * weight(FAULTY) < total and MAX_ROUND >= 0 and VALID.subseteq(VALUES) and
    VALUES.forall(v => v > 0)

  type Vote = { signer: int, round: int, kind: int, value: int }
  // Height/config are fixed parameters of this model; semantic signature identity
  // includes every field here. Bodies are collision-free symbolic IDs.
  type Header = { round: int, value: int, vr: int, salt: int }
  pure def toSet(xs: List[Vote]): Set[Vote] = xs.foldl(Set(), (ss, v) => ss.union(Set(v)))
  pure def toList(ss: Set[Vote]): List[Vote] = ss.fold(List(), (xs, v) => xs.append(v))
  type Node = {
    round: int, phase: int, lockRound: int, lockValue: int,
    validRound: int, validValue: int,
    slot: Header, hasSlot: bool, justified: bool, status: int,
    pending: Header, hasPending: bool, pendingStatus: int,
    decision: int, ownPV: int, ownPC: int,
    pv: int -> int, pc: int -> int, entry: Set[Vote]
  }
  // Only 'nodes' is retained implementation state. These two monotone ghost
  // sets stand for all signed records that an adversarial network might replay.
  var nodes: int -> Node
  var signed: Set[Vote]
  var headers: Set[Header]

  pure def vote(p: int, r: int, k: int, v: int): Vote = { signer: p, round: r, kind: k, value: v }
  pure def header(r: int, v: int, vr: int): Header = { round: r, value: v, vr: vr, salt: 0 }
  pure val noHeader = header(0, nil, absent)
  pure val emptyRow = members.mapBy(_ => absent)
  pure val initialNode: Node = {
    round: 0, phase: propose, lockRound: absent, lockValue: nil,
    validRound: absent, validValue: nil, slot: noHeader, hasSlot: false,
    justified: false, status: 0, pending: noHeader, hasPending: false,
    pendingStatus: 0, decision: nil, ownPV: absent, ownPC: absent,
    pv: emptyRow, pc: emptyRow, entry: Set()
  }
  pure def verdictOK(v: int, status: int): bool =
    status == 0 or (status == 1 and VALID.contains(v)) or (status == 2 and not(VALID.contains(v)))
  pure def tupleSigners(vs: Set[Vote], r: int, k: int, v: int): Set[int] =
    vs.filter(x => x.round == r and x.kind == k and x.value == v).map(x => x.signer)
  def certificate(r: int, k: int, v: int): bool = quorum(tupleSigners(signed, r, k, v))
  pure def rowSigners(row: int -> int, v: int): Set[int] =
    members.filter(p => row.get(p) == v)
  pure def rowQuorum(row: int -> int, v: int): bool = quorum(rowSigners(row, v))
  pure def rowOccupied(row: int -> int): Set[int] = members.filter(p => row.get(p) != absent)
  pure def rowVotes(n: Node, k: int): Set[Vote] = {
    val row = if (k == prevote) n.pv else n.pc
    rowOccupied(row).map(p => vote(p, n.round, k, row.get(p)))
  }

  pure def byzantineVotes(p: int, r: int): Set[Vote] = VALUES.union(Set(nil)).fold(
    Set(vote(p, r, 0, nil)),
    (vs, v) => vs.union(Set(vote(p, r, prevote, v), vote(p, r, precommit, v))))
  pure def byzantineHeaders(r: int, v: int): Set[Header] = (-1).to(r - 1).fold(Set(),
    (hs, vr) => hs.union(Set(header(r, v, vr), { ...header(r, v, vr), salt: 1 })))
  pure val allFaultyVotes = FAULTY.fold(Set(), (vs, p) =>
    rounds.fold(vs, (rs, r) => rs.union(byzantineVotes(p, r))))
  pure val allFaultyHeaders = rounds.filter(r => FAULTY.contains(leader(r))).fold(Set(),
    (hs, r) => VALUES.fold(hs, (vs, v) => vs.union(byzantineHeaders(r, v))))
  action init = all {
    assert(parameterAssumptions),
    // Byzantine semantic signatures may be produced at any time. Making all of
    // them available initially is an overapproximation, not a trusted quorum.
    signed' = allFaultyVotes.union(correct.map(p => vote(p, 0, 0, nil))),
    headers' = allFaultyHeaders,
    nodes' = correct.mapBy(_ => initialNode),
  }

  // StartRound drops only round-local evidence. Lock, VC, pending DEC survive.
  pure def enter(n: Node, r: int, entry: Set[Vote]): Node = {
    ...n, round: r, phase: propose, hasSlot: false, justified: false,
    slot: noHeader, status: 0, ownPV: absent, ownPC: absent,
    pv: emptyRow, pc: emptyRow, entry: entry
  }
  pure def better(a: Vote, b: Vote): bool =
    a.round > b.round or (a.round == b.round and
      (a.kind > b.kind or (a.kind == b.kind and a.value < b.value)))
  // Dedup per signer, excluding self, across ONE frame. Semantic duplicates
  // collapse, but different votes from the same Byzantine signer remain inputs.
  pure def selected(p: int, n: Node, packet: List[Vote]): Set[Vote] = {
    val future = packet.toSet().filter(v => v.signer != p and v.round > n.round)
    future.filter(v => not(future.exists(w => w.signer == v.signer and better(w, v))))
  }
  pure def jumpRound(p: int, n: Node, packet: List[Vote]): int = {
    val choices = selected(p, n, packet)
    rounds.filter(r => r > n.round and witness(choices.filter(v => v.round >= r).map(v => v.signer)))
      .fold(n.round, (a, b) => if (a > b) a else b)
  }
  pure def mergeVote(p: int, n: Node, v: Vote, packet: List[Vote]): Node = {
    val own = if (v.kind == prevote) n.ownPV else n.ownPC
    val row = if (v.kind == prevote) n.pv else n.pc
    val old = row.get(v.signer)
    val supported = quorum(tupleSigners(packet.toSet(), v.round, v.kind, v.value))
    if (v.round != n.round or v.kind == 0 or (v.signer == p and own != absent)) n
    else if (old != absent and old != v.value and not(supported)) n
    else if (v.kind == prevote) { ...n, pv: n.pv.set(v.signer, v.value) }
    else { ...n, pc: n.pc.set(v.signer, v.value) }
  }
  pure def mergePacket(p: int, n: Node, packet: List[Vote]): Node = {
    val r = jumpRound(p, n, packet)
    val afterJump = if (r > n.round)
      enter(n, r, selected(p, n, packet).filter(v => v.round >= r)) else n
    packet.foldl(afterJump, (state, v) => mergeVote(p, state, v, packet))
  }
  pure def supportedValue(n: Node, v: int): bool = rowQuorum(n.pv, v) or rowQuorum(n.pc, v)
  pure def mergeHeader(n: Node, h: Header, present: bool, formA: bool, status: int): Node = {
    val replace = not(n.hasSlot) or n.slot == h or
      (supportedValue(n, h.value) and not(supportedValue(n, n.slot.value)))
    val accept = present and h.round == n.round and replace
    val exact = n.hasSlot and n.slot == h
    val oldStatus = if (exact) n.status else 0
    val resolved = if (status == 1 or oldStatus == 0) status else oldStatus
    if (accept) { ...n, slot: h, hasSlot: true, status: resolved,
      justified: (exact and n.justified) or formA }
    else n
  }

  // The input is the accepted part of a fully checked bounded frame. Cryptography
  // and whole-group validation are an interface assumption; malformed material
  // cannot invent a signed record. Rust group-validation tests cover this boundary.
  action receive(p: int, packet: List[Vote], h: Header, present: bool, formA: bool, status: int): bool = {
    val n = nodes.get(p)
    val merged = mergePacket(p, n, packet)
    val bodyResolved = if (present and status == 1 and merged.hasPending and merged.pending.value == h.value)
      { ...merged, pendingStatus: 1 } else merged
    val updated = mergeHeader(bodyResolved, h, present, formA, status)
    all {
      n.phase != decided,
      packet.length() <= members.size() + 1,
      packet.toSet().forall(v => signed.contains(v)),
      not(present) or (headers.contains(h) and verdictOK(h.value, status)),
      not(formA) or (present and h.vr >= 0 and
        quorum(tupleSigners(packet.toSet(), h.vr, prevote, h.value))),
      nodes' = nodes.set(p, updated),
      signed' = if (updated.round > n.round) signed.union(Set(vote(p, updated.round, 0, nil))) else signed,
      headers' = headers,
    }
  }
  action receiveVotes(p: int, vs: List[Vote]): bool = receive(p, vs, noHeader, false, false, 0)
  action deliverCertificate(p, r, k, v) = {
    val vs = signed.filter(x => x.round == r and x.kind == k and x.value == v)
    all { quorum(vs.map(x => x.signer)), receiveVotes(p, vs.toList()) }
  }
  action deliverHeader(p: int, h: Header, formA: bool, status: int): bool = {
    val vs = if (formA) signed.filter(x => x.round == h.vr and x.kind == prevote and x.value == h.value) else Set()
    receive(p, vs.toList(), h, true, formA, status)
  }

  action publish(p, v) = {
    val n = nodes.get(p)
    val h = if (n.validRound == absent) header(n.round, v, absent)
      else header(n.round, n.validValue, n.validRound)
    all {
      n.phase == propose, leader(n.round) == p, n.ownPV == absent,
      VALID.contains(h.value), not(headers.exists(x => x.round == n.round)),
      n.validRound == absent or certificate(n.validRound, prevote, h.value),
      headers' = headers.union(Set(h)), signed' = signed,
      nodes' = nodes.set(p, { ...n, slot: h, hasSlot: true, status: 1, justified: h.vr >= 0 }),
    }
  }
  pure def permits(n: Node): bool =
    n.lockRound == absent or n.lockValue == n.slot.value or
      (n.slot.vr >= 0 and n.justified and n.lockRound <= n.slot.vr)
  action castPV(p: int, timeout: bool): bool = {
    val n = nodes.get(p)
    val ready = n.hasSlot and (n.status == 2 or
      (n.status == 1 and (n.slot.vr == absent or n.justified)))
    val v = if (not(timeout) and n.status == 1 and permits(n)) n.slot.value else nil
    all {
      n.phase == propose, n.ownPV == absent, timeout or ready,
      nodes' = nodes.set(p, { ...n, phase: prevote, ownPV: v, pv: n.pv.set(p, v) }),
      signed' = signed.union(Set(vote(p, n.round, prevote, v))), headers' = headers,
    }
  }
  action polka(p) = {
    val n = nodes.get(p)
    val locks = n.phase == prevote
    all {
      Set(prevote, precommit).contains(n.phase), n.hasSlot, n.status == 1,
      rowQuorum(n.pv, n.slot.value), n.validRound != n.round,
      nodes' = nodes.set(p, { ...n, validRound: n.round, validValue: n.slot.value,
        lockRound: if (locks) n.round else n.lockRound,
        lockValue: if (locks) n.slot.value else n.lockValue,
        phase: precommit, ownPC: if (locks) n.slot.value else n.ownPC,
        pc: if (locks) n.pc.set(p, n.slot.value) else n.pc }),
      signed' = if (locks) signed.union(Set(vote(p, n.round, precommit, n.slot.value))) else signed,
      headers' = headers,
    }
  }
  // Timer durations/activation are deliberately weakened: any expiry can vote
  // nil. This only adds behavior; it cannot authorize a nonnil vote or unlock.
  action nilPC(p) = {
    val n = nodes.get(p)
    all {
      n.phase == prevote, n.ownPC == absent,
      nodes' = nodes.set(p, { ...n, phase: precommit, ownPC: nil, pc: n.pc.set(p, nil) }),
      signed' = signed.union(Set(vote(p, n.round, precommit, nil))), headers' = headers,
    }
  }
  action timeoutRound(p) = {
    val n = nodes.get(p)
    all {
      n.phase != decided, n.round < MAX_ROUND, quorum(rowOccupied(n.pc)),
      nodes' = nodes.set(p, enter(n, n.round + 1, rowVotes(n, precommit))),
      signed' = signed.union(Set(vote(p, n.round + 1, 0, nil))), headers' = headers,
    }
  }
  action pinRow(p) = {
    val n = nodes.get(p)
    all {
      n.phase != decided, not(n.hasPending), n.hasSlot, rowQuorum(n.pc, n.slot.value),
      nodes' = nodes.set(p, { ...n, pending: n.slot, hasPending: true, pendingStatus: n.status }),
      signed' = signed, headers' = headers,
    }
  }
  // A delayed DEC certificate is usable at ANY round, not only the current one.
  action receiveDecision(p: int, h: Header, status: int): bool = {
    val n = nodes.get(p)
    val updated = if (n.hasPending)
      { ...n, pendingStatus: if (status == 1 and n.pending.value == h.value) 1 else n.pendingStatus }
      else { ...n, pending: h, hasPending: true, pendingStatus: status }
    all {
      n.phase != decided, headers.contains(h), certificate(h.round, precommit, h.value),
      verdictOK(h.value, status), nodes' = nodes.set(p, updated), signed' = signed, headers' = headers,
    }
  }
  action validate(p, status) = {
    val n = nodes.get(p)
    all {
      n.phase != decided, n.hasSlot, n.status == 0, verdictOK(n.slot.value, status),
      nodes' = nodes.set(p, { ...n, status: status,
        pendingStatus: if (status == 1 and n.hasPending and n.pending.value == n.slot.value) 1 else n.pendingStatus }),
      signed' = signed, headers' = headers,
    }
  }
  action validatePending(p, status) = {
    val n = nodes.get(p)
    all {
      n.phase != decided, n.hasPending, n.pendingStatus == 0,
      verdictOK(n.pending.value, status),
      nodes' = nodes.set(p, { ...n, pendingStatus: status,
        status: if (status == 1 and n.hasSlot and n.slot.value == n.pending.value) 1 else n.status }),
      signed' = signed, headers' = headers,
    }
  }
  action decide(p) = {
    val n = nodes.get(p)
    all {
      n.phase != decided, n.hasPending, n.pendingStatus == 1,
      nodes' = nodes.set(p, { ...n, phase: decided, decision: n.pending.value }),
      signed' = signed, headers' = headers,
    }
  }
  // Crash after completed durable transitions. Write-boundary crashes are a
  // separate model, not asserted atomic by this model's result.
  action recover(p) = {
    val n = nodes.get(p)
    all {
      nodes' = nodes.set(p, { ...n, pv: emptyRow.set(p, n.ownPV), pc: emptyRow.set(p, n.ownPC) }),
      signed' = signed, headers' = headers,
    }
  }
  action stutter = all { nodes' = nodes, signed' = signed, headers' = headers }

  // Structured driver favors useful evidence instead of almost exclusively
  // disabled random choices. fullStep additionally allows ANY accepted-record
  // sequence of length <=N+1 for the supplied N<=4 instances, with optional
  // proposal and form-A authorization. Random runs are never exhaustive.
  action step = {
    nondet p = correct.oneOf()
    nondet r = rounds.oneOf()
    nondet k = Set(prevote, precommit).oneOf()
    nondet v = VALUES.union(Set(nil)).oneOf()
    nondet status = Set(0, 1, 2).oneOf()
    any {
      publish(p, v), castPV(p, false), castPV(p, true), polka(p), nilPC(p),
      timeoutRound(p), pinRow(p), decide(p), recover(p), validate(p, status), validatePending(p, status),
      deliverCertificate(p, r, k, v),
      { nondet x = signed.oneOf(); receiveVotes(p, List(x)) },
      { nondet q = correct.oneOf(); receiveVotes(p, rowVotes(nodes.get(q), k).toList()) },
      { nondet h = headers.oneOf(); nondet formA = Set(false, true).oneOf(); deliverHeader(p, h, formA, status) },
      { nondet h = headers.oneOf(); receiveDecision(p, h, status) },
      stutter,
    }
  }

  action arbitraryFrame = {
    // This is receive's existing guard, moved before packet enumeration.
    // It removes no transition and avoids huge disabled Cartesian products
    // once every correct participant has decided (especially heavy4).
    nondet p = correct.filter(p => nodes.get(p).phase != decided).oneOf()
    nondet a = signed.oneOf()
    nondet b = signed.oneOf()
    nondet c = signed.oneOf()
    nondet d = signed.oneOf()
    nondet e = signed.oneOf()
    nondet len = 0.to(members.size() + 1).oneOf()
    nondet h = headers.union(Set(noHeader)).oneOf()
    nondet present = Set(false, true).oneOf()
    nondet formA = Set(false, true).oneOf()
    nondet status = Set(0, 1, 2).oneOf()
    all {
      assert(members.size() <= 4),
      receive(p, List(a, b, c, d, e).slice(0, len), h, present, formA, status),
    }
  }
  action fullStep = any { step, arbitraryFrame }

  val signOnce = correct.forall(p => rounds.forall(r => Set(prevote, precommit).forall(k =>
    signed.filter(v => v.signer == p and v.round == r and v.kind == k).map(v => v.value).size() <= 1)))
  val authenticRows = correct.forall(p => {
    val n = nodes.get(p)
    rowVotes(n, prevote).union(rowVotes(n, precommit)).subseteq(signed)
  })
  val roleConsistency = correct.forall(p => {
    val n = nodes.get(p)
    all {
      n.lockRound <= n.validRound, n.validRound <= n.round,
      (n.lockRound == absent) == (n.lockValue == nil),
      (n.validRound == absent) == (n.validValue == nil),
      not(n.hasSlot) or (n.slot.round == n.round and headers.contains(n.slot)),
      not(n.justified) or (n.hasSlot and n.slot.vr >= 0 and certificate(n.slot.vr, prevote, n.slot.value)),
      n.validRound == absent or (VALID.contains(n.validValue) and certificate(n.validRound, prevote, n.validValue)),
      not(n.hasPending) or (headers.contains(n.pending) and certificate(n.pending.round, precommit, n.pending.value)),
      n.decision == nil or (n.hasPending and n.decision == n.pending.value and VALID.contains(n.decision)),
      n.lockRound == absent or (VALID.contains(n.lockValue) and certificate(n.lockRound, prevote, n.lockValue)),
      n.ownPV == absent or signed.contains(vote(p, n.round, prevote, n.ownPV)),
      n.ownPC == absent or signed.contains(vote(p, n.round, precommit, n.ownPC)),
      n.ownPC <= nil or (n.lockRound == n.round and n.lockValue == n.ownPC),
      n.entry.size() <= members.size(), n.entry.subseteq(signed),
      n.entry.size() == n.entry.map(v => v.signer).size(),
      (n.round == 0 and n.entry.size() == 0) or
        (n.entry.forall(v => v.round == n.round - 1 and v.kind == precommit) and quorum(n.entry.map(v => v.signer))) or
        (n.entry.forall(v => v.round >= n.round and v.signer != p) and witness(n.entry.map(v => v.signer))),
    }
  })
  val agreement = correct.forall(p => correct.forall(q =>
    nodes.get(p).decision == nil or nodes.get(q).decision == nil or nodes.get(p).decision == nodes.get(q).decision))
  val polkaUniqueness = rounds.forall(r => VALUES.filter(v => certificate(r, prevote, v)).size() <= 1)
  val certificateAgreement = VALUES.filter(v => rounds.exists(r => certificate(r, precommit, v))).size() <= 1
  val validity = correct.forall(p => nodes.get(p).decision == nil or VALID.contains(nodes.get(p).decision))
  val safety = signOnce and authenticRows and roleConsistency and agreement and polkaUniqueness and certificateAgreement and validity
  val someDecision = correct.exists(p => nodes.get(p).decision != nil)
  val allDecided = correct.forall(p => nodes.get(p).decision != nil)
  val laterRound = correct.exists(p => nodes.get(p).round > 0)
  val lateVC = correct.exists(p => { val n = nodes.get(p); n.validRound == n.round and n.ownPC == nil })
}

module equal4 {
  import engine(WEIGHTS = Map(0 -> 1, 1 -> 1, 2 -> 1, 3 -> 1), FAULTY = Set(3),
    MAX_ROUND = 3, VALUES = Set(1, 2, 3), VALID = Set(1, 2)).*
}
module weighted4 {
  import engine(WEIGHTS = Map(0 -> 2, 1 -> 2, 2 -> 2, 3 -> 1), FAULTY = Set(3),
    MAX_ROUND = 3, VALUES = Set(1, 2, 3), VALID = Set(1, 2)).*
}
module heavy4 {
  import engine(WEIGHTS = Map(0 -> 7, 1 -> 1, 2 -> 1, 3 -> 1), FAULTY = Set(1, 2, 3),
    MAX_ROUND = 2, VALUES = Set(1, 2, 3), VALID = Set(1, 2)).*
}
// TW divisible by three exercises EXACT 1/3 and 2/3 threshold boundaries;
// Byzantine proposer at round zero makes conflicting proposals immediately live.
module boundary4 {
  import engine(WEIGHTS = Map(0 -> 2, 1 -> 3, 2 -> 2, 3 -> 2), FAULTY = Set(0),
    MAX_ROUND = 3, VALUES = Set(1, 2, 3), VALID = Set(1, 2)).*
}
module alone {
  import engine(WEIGHTS = Map(0 -> 1), FAULTY = Set(),
    MAX_ROUND = 1, VALUES = Set(1, 2), VALID = Set(1, 2)).*
}
